#!/usr/bin/env bash
# Orchestrate VOD provider audit: extract → green → local mpv.
# Does NOT run LLM investigate (use audit-vod-investigate.sh by choice).
#
#   ./scripts/audit-vod.sh --through=3 --jobs=16
#   ./scripts/audit-vod.sh --through=1 --plugin=vidsrc
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=lib/macos_rust_sdk.sh
source "$ROOT/scripts/lib/macos_rust_sdk.sh"

THROUGH=3
JOBS=16
RUN_ID="run-$(date +%s)"
OUT_DIR=""
EXTRA=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --through=*) THROUGH="${1#*=}"; shift ;;
    --through) THROUGH="$2"; shift 2 ;;
    --jobs=*) JOBS="${1#*=}"; shift ;;
    --jobs) JOBS="$2"; shift 2 ;;
    --run-id=*) RUN_ID="${1#*=}"; shift ;;
    --out-dir=*) OUT_DIR="${1#*=}"; shift ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    *) EXTRA+=("$1"); shift ;;
  esac
done

if [[ -z "$OUT_DIR" ]]; then
  OUT_DIR="$ROOT/target/audit/$RUN_ID"
fi
mkdir -p "$OUT_DIR"

echo "audit-vod through=$THROUGH out=$OUT_DIR jobs=$JOBS"

"$ROOT/scripts/audit-engine-plugins.sh" \
  --out-dir="$OUT_DIR" \
  --run-id="$RUN_ID" \
  --jobs="$JOBS" \
  "${EXTRA[@]+"${EXTRA[@]}"}"

if [[ "$THROUGH" -ge 2 ]]; then
  "$ROOT/scripts/audit-engine-streams.sh" \
    --from="$OUT_DIR" \
    --out-dir="$OUT_DIR" \
    --jobs="$JOBS"
fi

if [[ "$THROUGH" -ge 3 ]]; then
  "$ROOT/scripts/audit-engine-play.sh" \
    --from="$OUT_DIR" \
    --out-dir="$OUT_DIR" \
    --jobs=6
fi

echo "done: $OUT_DIR/report.md"
echo "      $OUT_DIR/data_report.json"
