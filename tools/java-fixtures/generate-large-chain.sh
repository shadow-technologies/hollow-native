#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <output-dir>" >&2
  exit 2
fi

exec "$(dirname "${BASH_SOURCE[0]}")/run.sh" GenerateLargeChain "$@"
