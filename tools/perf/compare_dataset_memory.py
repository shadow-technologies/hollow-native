#!/usr/bin/env python3
import argparse
import json


def read_json(path: str) -> dict:
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def to_mib(value: int | float) -> str:
    if value is None or value < 0:
        return "n/a"
    return f"{value / (1024 * 1024):,.2f}"


def heap_ratio(go_heap: int | float, java_heap: int | float) -> str:
    if go_heap is None or java_heap is None or go_heap <= 0 or java_heap <= 0:
        return "n/a"
    return f"{go_heap / java_heap:,.2f}x"


def render(go: dict, java: dict) -> str:
    java_heap = java.get("loaded_heap_bytes")
    java_rss = java.get("loaded_rss_bytes")
    records = java.get("records")
    records_label = f"{records:,}" if isinstance(records, int) and records > 0 else "n"
    lines = [
        "## Dataset resident memory (post-load, post-GC)",
        "",
        f"> Values are post-GC heap/RSS after loading a fully populated {records_label}-record read state from snapshot bytes.",
        "",
        "| Scenario | Java loaded heap (MiB) | Java loaded RSS (MiB) | Go loaded heap (MiB) | Go loaded RSS (MiB) | Go / Java (heap) |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
        (
            "| Go read state (`ReadSnapshot`) "
            f"| {to_mib(java_heap)} | {to_mib(java_rss)} "
            f"| {to_mib(go.get('loaded_heap_bytes'))} "
            f"| {to_mib(go.get('loaded_rss_bytes'))} "
            f"| {heap_ratio(go.get('loaded_heap_bytes'), java_heap)} |"
        ),
    ]
    return "\n".join(lines) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description="Compare Java/Go dataset resident memory outputs.")
    parser.add_argument("--go", required=True, help="Go JSON output.")
    parser.add_argument("--java", required=True, help="Java JSON output.")
    parser.add_argument("--out", required=True, help="Markdown output path.")
    args = parser.parse_args()

    report = render(
        read_json(args.go),
        read_json(args.java),
    )
    with open(args.out, "w", encoding="utf-8") as handle:
        handle.write(report)


if __name__ == "__main__":
    main()
