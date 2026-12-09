#!/bin/bash
# Compile every module and refuse private addresses or home paths in the code. Run before every push.
set -euo pipefail
cd "$(dirname "$0")"
python3 -m compileall -q nowplaying
python3 -c 'import json; json.load(open("plasmoid/metadata.json"))'
if git grep -nE '192\.168\.|10\.[0-9]+\.[0-9]+\.[0-9]+|/home/[a-z]' -- nowplaying plasmoid bin; then
    echo "check: private address or home path in the code" >&2; exit 1
fi
echo "check: ok"
