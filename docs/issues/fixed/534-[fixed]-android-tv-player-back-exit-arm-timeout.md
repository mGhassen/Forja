# 534 — Android TV player: “Press Back again to exit” must time out

**Status:** fixed  
**Priority:** P2  
**Severity:** Medium  
**Area:** Android TV · player Back · `PlayerBackExitGate`  
**Reported:** 2026-12-17 (leanback Exo — hint stayed forever)

## Status at a glance

| | |
|--|--|
| **Progress** | **Complete** · **2 / 2** fix · **0 / 1** acceptance |

**Legend:** ✅ done · 🔄 in progress · ⬜ not started

---

## Symptom

On Android TV while playing (Exo), Back shows **Press Back again to exit** and the hint stays on screen indefinitely until a second Back. Expectation: timed window (like shell double-Back quit), then clear and re-arm on a later Back.

## Root cause

`_escapeExitArmed` was a sticky bool. `PlayerBackExitGate.consumeChromeOrExit` armed with no expiry. Shell quit already uses a 2s `confirmWindow` (`ShellTvAppExit`).

## Root fix

`PlayerBackExitGate.exitArmWindow` (2s) + `scheduleExitArmExpiry` / `cancelExitArmExpiry`. All player surfaces clear the hint and armed flag when the window elapses; a later Back re-arms instead of leaving.

## Fix tasks

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I534-T01 | Gate: 2s arm expiry + cancel on hide/leave/surface end | ✅ |
| 2 | I534-T02 | Wire Exo / MediaKit / IPTV / Live Sports / Trailer / Desktop Escape arm | ✅ |

## Acceptance

| # | ID | Description | Status |
|--:|----|-------------|--------|
| 1 | I534-A01 | Leanback Exo: Back → hint → wait >2s → hint gone; next Back re-arms; Back within 2s leaves | ⬜ |

## Links

- [Issue 505](505-[fixed]-android-tv-player-back-exit-hint.md) — restored arm hint
- [Issue 119](../119-[open]-android-tv-double-back-exit.md) — shell quit 2s window
- Changelog `2.0.x-[draft]` — TV group
