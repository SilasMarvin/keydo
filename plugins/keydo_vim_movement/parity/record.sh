#!/usr/bin/env bash
# Rebuild results.json from specs.json by replaying each spec in headless nvim.
set -euo pipefail
cd "$(dirname "$0")"
nvim --clean --headless -l probe.lua specs.json 2>/dev/null \
    | python3 -c 'import json, sys; json.dump(json.load(sys.stdin), sys.stdout, indent=1, sort_keys=True)' \
    > results.json
