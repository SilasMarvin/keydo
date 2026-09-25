#!/usr/bin/env bash
# Rebuild results.json from specs.json by replaying each spec in Helix.
# Builds from recorder/ so its .cargo/config.toml (tokio_unstable, no grammar build) applies.
set -euo pipefail
cd "$(dirname "$0")"
(cd recorder && cargo build --quiet)
HELIX_LOG_LEVEL=off recorder/target/debug/helix_recorder .
