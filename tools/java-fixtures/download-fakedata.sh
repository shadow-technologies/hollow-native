#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "usage: $0 <output-dir> [--max-objects N]" >&2
  exit 2
fi

OUT_DIR="$1"
shift

python3 - "$OUT_DIR" "$@" <<'PY'
import argparse
import pathlib
import shutil
import sys
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

parser = argparse.ArgumentParser(
    prog="download-fakedata.sh",
    description="Download public Hollow fake data blobs from S3.",
)
parser.add_argument("output_dir")
parser.add_argument("--max-objects", type=int, default=None)
args = parser.parse_args(sys.argv[1:])

base_url = "https://hollow-oss-public.s3.amazonaws.com"
prefix = "fakedata/"
ns = {"s3": "http://s3.amazonaws.com/doc/2006-03-01/"}


def list_objects():
    continuation = None
    objects = []
    while True:
        query = {
            "list-type": "2",
            "prefix": prefix,
        }
        if continuation:
            query["continuation-token"] = continuation
        url = f"{base_url}/?{urllib.parse.urlencode(query)}"
        with urllib.request.urlopen(url, timeout=30) as response:
            root = ET.fromstring(response.read())
        for entry in root.findall("s3:Contents", ns):
            key = entry.find("s3:Key", ns).text
            if key == prefix:
                continue
            size = int(entry.find("s3:Size", ns).text)
            objects.append((key, size))
        truncated = root.find("s3:IsTruncated", ns)
        if truncated is None or truncated.text != "true":
            break
        continuation = root.find("s3:NextContinuationToken", ns).text
    return objects


def download_object(key: str, size: int, destination: pathlib.Path):
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.exists() and destination.stat().st_size == size:
        return
    object_url = f"{base_url}/{urllib.parse.quote(key, safe='/')}"
    with urllib.request.urlopen(object_url, timeout=120) as response, destination.open("wb") as out:
        shutil.copyfileobj(response, out)


output_dir = pathlib.Path(args.output_dir)
output_dir.mkdir(parents=True, exist_ok=True)
objects = list_objects()
if args.max_objects is not None:
    objects = objects[: args.max_objects]

for index, (key, size) in enumerate(objects, start=1):
    relative = key[len(prefix) :]
    target = output_dir / relative
    print(f"[{index}/{len(objects)}] downloading {relative}", file=sys.stderr)
    download_object(key, size, target)

print(f"downloaded {len(objects)} objects into {output_dir}", file=sys.stderr)
PY
