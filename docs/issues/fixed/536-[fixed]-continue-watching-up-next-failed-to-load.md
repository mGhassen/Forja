# 536 — Continue Watching up-next tap: Failed to load video

**Status:** fixed  
**Priority:** P1  
**Severity:** High  
**Area:** Android TV · Home Continue Watching · playback resume

**Reported:** 2026-12-18 (user: ATV CW episode OK → toast)

## Status at a glance

| | |
|--|--|
| **Progress** | **Complete · 2/2** fix · **0 / 1** acceptance |

**Legend:** ✅ done · 🔄 in progress · ⬜ not started

---

## Symptom

On Android TV Home Continue Watching, OK on an episode card shows **Failed to load video**. Worked before; breaks after finishing an episode (up-next seed) or on Simkl-imported rows.

## Root cause

`resumePlaybackFromHistory` only opened details for `torrent` / `stream` / `amri` / `stremio_direct` / `trakt_import`. `WatchHistoryService.seedUpNext` writes `method: 'up_next'`; Simkl seeds `simkl_import`. Those hit the `default` branch → toast. Issue 454/476 added up-next seeding without updating the resume switch.

## Fix tasks

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I536-T01 | Treat `up_next` / `simkl_import` like other CW methods: open details with autoPlay | ✅ |
| 2 | I536-T02 | Soften history → Movie casts; unit-test `historyResumeAutoPlay` | ✅ |

## Acceptance

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I536-A01 | ATV: finish ep → CW shows next → OK opens details and starts play (no Failed to load toast) | ⬜ |

## Links

- [454-[fixed]-continue-watching-drops-finished-episode.md](454-[fixed]-continue-watching-drops-finished-episode.md)
- [476-[fixed]-continue-watching-drops-show-under-2-percent.md](476-[fixed]-continue-watching-drops-show-under-2-percent.md)
