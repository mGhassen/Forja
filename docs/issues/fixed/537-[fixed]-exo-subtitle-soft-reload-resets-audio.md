# 537 — Exo subtitle soft-reload resets audio track

**Status:** fixed  
**Priority:** P1  
**Severity:** Medium  
**Area:** Android · ExoPlayer · audio / subtitles  
**Reported:** 2026-12-18 (manual: change audio, then pick online subtitle)

## Status at a glance

| | |
|--|--|
| **Progress** | **Complete · 2 / 2** fix · **0 / 1** acceptance |

**Legend:** ✅ done · 🔄 in progress · ⬜ not started

---

## Symptom

On Exo (Android / ATV), picking a **new** sideloaded subtitle (Wyzie / provider / file) soft-reloads the MediaItem. A previously chosen audio track resets to Media3’s default. Embedded text switches and already-attached sideloads do not reload and keep audio.

## Root cause

`ExoPlayerHost.setSubtitles` calls `setMediaItem` + `prepare` to remount MergingMediaPeriod with `SubtitleConfiguration`s. That clears `TrackSelectionOverride`s. Dart only re-selects the text track after READY; audio was a one-shot `selectTrack` with no restore. Track ids (`type:group:index`) are also unstable across the remount.

## Fix tasks

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I537-T01 | Capture selected audio fingerprint before `setSubtitles` soft-reload | ✅ |
| 2 | I537-T02 | Restore matching audio override on STATE_READY before `tracksChanged` | ✅ |

---

## Acceptance

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I537-A01 | App: pick non-default audio, then a new online subtitle — audio stays on the picked language | ⬜ |

---

## Links

- [458](458-[fixed]-exo-online-subtitle-pick-no-op-and-menu-twins.md) — sideload select / soft-reload
- [132](../132-[open]-android-tv-exo-auto-subtitle-merging-crash.md) — READY gate around soft-reload
