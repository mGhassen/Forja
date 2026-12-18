# 538 — Next episode resets audio / subtitle picks

**Status:** fixed  
**Priority:** P1  
**Severity:** Medium  
**Area:** player · series binge · tracks  
**Reported:** 2026-12-18 (user: provider series, next episode drops audio + subtitle)

## Status at a glance

| | |
|--|--|
| **Progress** | **4 / 4** fix · **0 / 2** acceptance (device QA) |

**Legend:** ✅ done · 🔄 in progress · ⬜ not started

---

## Symptom

Watching a series with a provider: pick an audio language and a subtitle. Next episode (chip / auto-next / episode list) forgets both — mux default audio and no (or wrong) subtitle until the user picks again.

## Root cause

Next episode replaces the player route (`AppRouter.openPlayer` + `pushAndRemoveUntil`), so per-route track state dies.

In-player **audio** picks called `setPlayerAutoAudio(false)` and never wrote `preferred_audio_lang`. The new session loaded with auto-audio off → `applyPreferredPlayerAudioTrack` forced the **first** mux track. Exo never reapplied preferred audio at all.

**Subtitles** already write `preferred_subtitle_lang` on pick and re-auto-select by language; audio was the binge break. Online subs re-scrape by preferred language (not the prior file URL).

## Fix tasks

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I538-T01 | On audio pick: persist preferred audio language; do not disable Auto audio | ✅ |
| 2 | I538-T02 | `applyPreferredPlayerAudioTrack`: when preferred lang is set, apply it even if auto-audio is pinned off | ✅ |
| 3 | I538-T03 | Exo: remember preferred audio on pick; apply on READY like subtitles | ✅ |
| 4 | I538-T04 | Unit coverage for preferred-lang apply when pinned | ✅ |

## Acceptance

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I538-A01 | MediaKit: pick audio + sub → Next Episode → same languages auto-selected when present | ⬜ |
| 2 | I538-A02 | Exo: same binge handoff for audio + subtitle language | ⬜ |

## Links

- Related: [537](537-[fixed]-exo-subtitle-soft-reload-resets-audio.md) (same-session Exo audio reset)
- Related: [459](../459-[open]-android-tv-series-journey-search-space-episode-ok-next-season.md) (wrong-show subtitles on next)
