# 539 — VOD provider audit (extract → green → play) + optional investigate

**Status:** open  
**Priority:** P1  
**Severity:** High  
**Area:** `crates/engine` · provider packs · audit scripts  
**Reported:** 2026-12-18 (providers look dead; current audit is binary extract-only)

## Status at a glance

| | |
|--|--|
| **Progress** | **8 / 8** fix · **3 / 3** acceptance |

**Legend:** ✅ done · 🔄 in progress · ⬜ not started

---

## Symptom

Many Sources providers return nothing or dead URLs. The existing `audit-engine-plugins` run is sequential, often sends empty title/imdb/year, and only checks `n_streams > 0` — so title miss, host move, dead CDN, and real play failure all look the same.

## Root cause (hypothesis until verified in code)

- [`crates/engine/src/bin/audit_engine_plugins.rs`](../../crates/engine/src/bin/audit_engine_plugins.rs) — sequential loop, incomplete ctx, no URL probe, no local play.
- Crypto unknowns silently fall through to CBC/SHA256 in [`crypto_host.rs`](../../crates/engine/src/crypto_host.rs).

## Fix tasks

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I539-T01 | Parallel extract audit: full fixtures ctx, multi-title, skip arabic/shahid, write report.md + data_report.json | ✅ |
| 2 | I539-T02 | Streams green probe bin (Range/HLS) | ✅ |
| 3 | I539-T03 | Local mpv play bin | ✅ |
| 4 | I539-T04 | Baseline fingerprints (host/cdn drift) | ✅ |
| 5 | I539-T05 | `audit-vod.sh` orchestrator + fixtures pack file | ✅ |
| 6 | I539-T06 | Optional `audit-vod-investigate.sh` (by-choice LLM/host hunt) | ✅ |
| 7 | I539-T07 | Crypto hard-fail unknown mode/algo + KAT | ✅ |
| 8 | I539-T08 | Source `macos_rust_sdk` in audit scripts; absolute default assets | ✅ |

## Acceptance

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I539-A01 | `./scripts/audit-vod.sh --through=3` writes report.md + data_report.json with no LLM | ✅ |
| 2 | I539-A02 | Investigate script runs only when invoked with `--plugin=` / `--failed-only` | ✅ |
| 3 | I539-A03 | Subset `--plugin=` run completes extract → green → play for at least one known provider | ✅ |

## Links

- [037](037-[open]-webstreaming-all-providers-open-validate.md) — host open-validate / probe
- Related: stream providers feature docs
