#!/usr/bin/env bash
# Tier-1: parallel extract audit for Forja HTTP providers.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=lib/macos_rust_sdk.sh
source "$ROOT/scripts/lib/macos_rust_sdk.sh"
if [[ -f "$ROOT/.env" ]]; then
  set -a
  # shellcheck disable=SC1091
  source "$ROOT/.env"
  set +a
fi

DEFAULT_ASSETS="$(cd "$ROOT/../forja-packs/providers" 2>/dev/null && pwd || true)"
ARGS=("$@")
HAS_ASSETS=0
for a in "${ARGS[@]+"${ARGS[@]}"}"; do
  case "$a" in
    --assets|--assets=*) HAS_ASSETS=1 ;;
  esac
done
if [[ "$HAS_ASSETS" -eq 0 && -n "${DEFAULT_ASSETS}" && -f "${DEFAULT_ASSETS}/manifest.json" ]]; then
  ARGS=(--assets="$DEFAULT_ASSETS" "${ARGS[@]+"${ARGS[@]}"}")
fi

cd "$ROOT/crates"
exec cargo run -q -p engine --bin audit-engine-plugins -- "${ARGS[@]+"${ARGS[@]}"}"
