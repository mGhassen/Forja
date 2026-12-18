# 540 — Continue Watching resumes wrong season (same episode number)

**Status:** fixed  
**Priority:** P1  
**Severity:** High  
**Area:** playback · Continue Watching (hubs)  
**Reported:** 2026-12-18 (manual — S03E04 CW tap played S01E04)

## Status at a glance

| | |
|--|--|
| **Progress** | **Complete · 3 / 3** fix · **0 / 2** acceptance (manual) |

**Legend:** ✅ done · 🔄 in progress · ⬜ not started

---

## Symptom

Continue Watching card for a multi-season show (e.g. S03E04) starts the same episode number in **season 1** (S01E04).

## Root cause

Hub `_ContinueMount._resume` passed `episodeNumber` into `catalogPlayContextFromMeta` but omitted `season`. `play_resolve.dart` defaults missing season to **1**. Home-merged rows use `resumePlaybackFromHistory` (season intact); Anime / Asian Drama / pack CW hits the broken path. Season is persisted on `WatchHistory.record`.

## Fix tasks

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I540-T01 | Pass `entry['season']` into `catalogPlayContextFromMeta` on hub CW resume | ✅ |
| 2 | I540-T02 | Pack CW open-details: pass `initialSeason` / `initialEpisode` | ✅ |
| 3 | I540-T03 | Surface season on CW subtitle + home continue map `season` | ✅ |

## Acceptance

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I540-A01 | Tap CW on S03E04 → play opens S03E04 (not S01E04) | ⬜ |
| 2 | I540-A02 | CW card subtitle shows S3E4 when season is stored | ⬜ |

## Links

- [536](536-[fixed]-continue-watching-up-next-failed-to-load.md) — up-next resume load
- [459](../459-[open]-android-tv-series-journey-search-space-episode-ok-next-season.md) — next-ep season journey
