# 535 — Android TV details crash: unbounded trailer prefetch

**Status:** fixed  
**Priority:** P1  
**Severity:** High  
**Area:** Android TV · media details · YouTube trailer resolve  
**Reported:** 2026-12-17 (physical Android TV — open Korean *Hope* details; OK on Mac)

## Status at a glance

| | |
|--|--|
| **Progress** | **3 / 3** fix · **0 / 2** acceptance |

**Legend:** ✅ done · 🔄 in progress · ⬜ not started

---

## Symptom

Open media details for a title with many YouTube trailers/teasers (e.g. *Hope* / 호프, TMDB `1058424` — 16 videos). On Android TV the process dies shortly after open. Same title is fine on Mac desktop.

## Root cause

Details paint did not await trailer resolve, but mount still started a resolve fan-out:

1. Pack `tmdbParseTrailers` keeps every YouTube Trailer/Teaser/Featurette/Clip/BTS — no cap.
2. Host `MediaDetailsTrailersSection` called `YoutubeStreamService.prefetch(..., limit: trailers.length)`.
3. Each id ran `Isolate.run` + full `youtube_explode` extraction in parallel.

That couples details process survival to trailer warm. Device kill signature (LMK / `signal 9`) was not captured in logcat here — code path is verified; hardware confirmation is acceptance.

Opens already pass `forceRefresh: true`, so mount prefetch did not even warm a usable cache for play.

## Fix tasks

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I535-T01 | Stop trailers-section mount prefetch (resolve on tap only) | ✅ |
| 2 | I535-T02 | Serialize youtube stream resolves (`maxConcurrentResolves = 1`); keep prefetch API capped at 1 | ✅ |
| 3 | I535-T03 | Unit test for prefetch id cap helper | ✅ |

## Acceptance

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I535-A01 | Android TV: open *Hope* (호프) details; stay alive 30s while D-pad on Play | ⬜ |
| 2 | I535-A02 | Selecting a trailer still opens and plays (resolve on demand) | ⬜ |

## Links

- Related image-cache ANR kill: [465](465-[fixed]-android-tv-details-image-cache-anr.md)
- Feature: [tmdb-details](../../features/movies-tv/tmdb-details.md)
