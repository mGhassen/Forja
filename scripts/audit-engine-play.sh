#!/usr/bin/env bash
# Tier-3: local mpv play of green streams from a tier-2 audit run.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=lib/macos_rust_sdk.sh
source "$ROOT/scripts/lib/macos_rust_sdk.sh"
cd "$ROOT/crates"
exec cargo run -q -p engine --bin audit-engine-play -- "$@"
