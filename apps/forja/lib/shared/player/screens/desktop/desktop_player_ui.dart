part of 'desktop_player_screen.dart';

mixin _DesktopPlayerUi
    on
        ConsumerState<DesktopPlayerScreen>,
        WidgetsBindingObserver,
        WindowListener {
  _DesktopPlayerScreenState get _s => this as _DesktopPlayerScreenState;

  bool get _statusBlocksControlsHide {
    if (_s._isLoadingNextEp || _s._checkingSourceIndices.isNotEmpty) {
      return true;
    }
    return _s._statusController.entries.any(isStatusRouletteEntry);
  }

  void _armEscapeExit() {
    if (!mounted) return;
    setState(() => _s._escapeExitArmed = true);
    PlayerBackExitGate.scheduleExitArmExpiry(() {
      if (!mounted || _s._disposed || !_s._escapeExitArmed) return;
      setState(() => _s._escapeExitArmed = false);
    });
  }

  void _revealChrome({bool armHideTimer = true}) {
    PlayerBackExitGate.cancelExitArmExpiry();
    _s._escapeExitArmed = false;
    _s._escapeHandledAt = null;
    if (!_s._showControls) {
      setState(() => _s._showControls = true);
    }
    if (armHideTimer) {
      _syncChromeHideTimer();
    } else {
      _s._hideTimer?.cancel();
    }
  }

  /// Hide chrome and block hover re-show briefly (MouseRegion rebuild
  /// otherwise re-fires [onHover] and leaves chrome stuck visible).
  /// Auto-hide must not leave Escape armed — first Escape after idle hide
  /// only arms; second exits.
  void _hideChromeIntentional({bool armEscape = false}) {
    _s._hideTimer?.cancel();
    _s._suppressChromeRevealUntil = DateTime.now().add(
      const Duration(milliseconds: 450),
    );
    _s._lastHoverPos = null;
    if (!armEscape) {
      PlayerBackExitGate.cancelExitArmExpiry();
      _s._escapeExitArmed = false;
    }
    if (!_s._showControls) return;
    setState(() => _s._showControls = false);
  }

  /// Single Escape ladder for HW / DismissIntent / Shortcuts. Same-pulse
  /// re-entry is a no-op so one key cannot arm then leave.
  void _handleEscapeKey() {
    debugPrint(
      '[DesktopPlayer] Escape down armed=${_s._escapeExitArmed} '
      'chrome=${_s._showControls} fs=${_s._isFullscreen}',
    );
    if (InAppMiniPlayerController.instance.isActive) {
      unawaited(InAppMiniPlayerController.instance.close());
      return;
    }
    final handledAt = _s._escapeHandledAt;
    if (handledAt != null &&
        DateTime.now().difference(handledAt) <
            const Duration(milliseconds: 80)) {
      debugPrint(
        '[DesktopPlayer] Escape ignored (same pulse, armed=${_s._escapeExitArmed})',
      );
      return;
    }
    _s._escapeHandledAt = DateTime.now();
    PlayerBackExitGate.notePlayerEscapeHandled();

    if (dismissAnyPlayerChromeOverlay()) {
      debugPrint(
        '[DesktopPlayer] Escape → dismiss overlay (stay) armed=${_s._escapeExitArmed}',
      );
      return;
    }
    // Overlay → hide chrome → leave fullscreen → arm → leave player.
    unawaited(_escapeLeaveFullscreenOrContinue());
  }

  Future<void> _escapeLeaveFullscreenOrContinue() async {
    final osFull =
        DesktopWindowGeometry.isDesktop && await windowManager.isFullScreen();
    final inFullscreen = osFull || _s._isFullscreen;
    debugPrint(
      '[DesktopPlayer] Escape ladder armed=${_s._escapeExitArmed} '
      'chrome=${_s._showControls} fs=${_s._isFullscreen} osFull=$osFull',
    );
    // Fullscreen: chrome first, then leave OS fullscreen — never the player.
    if (_s._showControls) {
      debugPrint(
        '[DesktopPlayer] Escape → hide chrome (no arm) '
        'fs=$inFullscreen wasArmed=${_s._escapeExitArmed}',
      );
      _hideChromeIntentional(armEscape: false);
      debugPrint(
        '[DesktopPlayer] Escape after hide armed=${_s._escapeExitArmed}',
      );
      return;
    }
    if (inFullscreen) {
      debugPrint(
        '[DesktopPlayer] Escape → exit fullscreen (stay) armed=${_s._escapeExitArmed}',
      );
      await DesktopWindowGeometry.exitFullscreen();
      if (!mounted || _s._disposed) return;
      PlayerBackExitGate.cancelExitArmExpiry();
      setState(() {
        _s._isFullscreen = false;
        _s._escapeExitArmed = false;
      });
      debugPrint(
        '[DesktopPlayer] Escape fullscreen done armed=${_s._escapeExitArmed}',
      );
      return;
    }
    // Mini on: demote immediately when chrome is already hidden. Skip the
    // arm step — hover re-show was clearing armed before confirm.
    final miniOn = await InAppMiniPlayerController.readSettingEnabled();
    if (!mounted || _s._disposed) return;
    if (miniOn) {
      debugPrint('[DesktopPlayer] Escape → in-app mini (no arm)');
      PlayerBackExitGate.cancelExitArmExpiry();
      _s._escapeExitArmed = false;
      await InAppMiniPlayerController.instance.enter();
      if (mounted && !_s._disposed) setState(() {});
      return;
    }
    if (!_s._escapeExitArmed) {
      debugPrint('[DesktopPlayer] Escape → arm only (armed=false → true)');
      _armEscapeExit();
      debugPrint(
        '[DesktopPlayer] Escape after arm armed=${_s._escapeExitArmed}',
      );
      return;
    }
    debugPrint('[DesktopPlayer] Escape → confirm (armed=true)');
    PlayerBackExitGate.cancelExitArmExpiry();
    _s._escapeExitArmed = false;
    await _exitPlayer();
  }

  Future<void> pauseForMini() async {
    if (_s._disposed) return;
    try {
      await _s._setPlaying(false);
    } catch (e) {
      debugPrint('[DesktopPlayer] pauseForMini: $e');
    }
  }

  Future<void> playFromMini() async {
    if (_s._disposed) return;
    try {
      await _s._setPlaying(true);
    } catch (e) {
      debugPrint('[DesktopPlayer] playFromMini: $e');
    }
  }

  void onEnteredMini() {
    if (!mounted || _s._disposed) return;
    PlayerBackExitGate.cancelExitArmExpiry();
    setState(() {
      _s._showControls = false;
      _s._escapeExitArmed = false;
    });
  }

  void onExpandedFromMini() {
    if (!mounted || _s._disposed) return;
    setState(() {
      _s._showControls = true;
    });
    _syncChromeHideTimer();
  }

  Future<void> closeFromMini() async {
    _s._bypassEscapeArm = true;
    await _exitPlayer();
  }

  Future<PipHandoffSnapshot?> captureForPip() async {
    if (_s._disposed || !_s._playerReady || _s._releasedForPip) return null;
    final url =
        _s._hlsMasterUrl ??
        _s._currentQualityUrl ??
        _s._currentUrl ??
        widget.mediaPath;
    if (url.isEmpty) return null;
    final src =
        _s._currentSources != null &&
            _s._currentFallbackSourceIndex < _s._currentSources!.length
        ? _s._currentSources![_s._currentFallbackSourceIndex]
        : null;
    final pid = src?.providerId ?? _s._currentProvider ?? widget.activeProvider;
    final headers = resolvePlaybackHttpHeaders(
      _s._hlsMasterHeaders ?? src?.headers ?? widget.headers,
      streamUrl: url,
      providerId: pid,
    );
    return PipHandoffSnapshot(
      url: url,
      headers: headers,
      providerId: pid,
      position: _s._positionNotifier.value,
      playing: _s._player.state.playing || _s._pausedByLifecycle,
      aspectWidth: 16,
      aspectHeight: 9,
      isLive: false,
    );
  }

  Future<void> releasePlayerForPip() async {
    if (_s._disposed || !_s._playerReady || _s._releasedForPip) return;
    _s._releasedForPip = true;
    _s._playerReady = false;
    await _s._positionSub?.cancel();
    await _s._durationSub?.cancel();
    await _s._bufferSub?.cancel();
    await _s._playingSub?.cancel();
    await _s._bufferingSub?.cancel();
    await _s._volumeSub?.cancel();
    await _s._errorSub?.cancel();
    await _s._completedSub?.cancel();
    await _s._tracksSub?.cancel();
    await _s._logSub?.cancel();
    _s._positionSub = null;
    _s._durationSub = null;
    _s._bufferSub = null;
    _s._playingSub = null;
    _s._bufferingSub = null;
    _s._volumeSub = null;
    _s._errorSub = null;
    _s._completedSub = null;
    _s._tracksSub = null;
    _s._logSub = null;
    MpvExclusiveSession.instance.untrackPlayer(_s._player);
    final disposeFuture = _s._teardownMediaKitPlayer(_s._player);
    MpvExclusiveSession.instance.trackVideoDispose(
      disposeFuture,
      markExoFitRemount: true,
    );
    await disposeFuture;
    if (mounted) setState(() {});
  }

  Future<void> restoreFromPip(PipHandoffSnapshot snapshot) async {
    if (_s._disposed || !mounted) return;
    _s._releasedForPip = false;
    _s._pausedByLifecycle = false;
    await MpvExclusiveSession.instance.prepareForVideoPlayer();
    if (_s._disposed || !mounted) return;
    _s._player = MpvExclusiveSession.instance.trackPlayer(
      Player(
        configuration: const PlayerConfiguration(
          logLevel: MPVLogLevel.warn,
          libass: true,
          libassAndroidFont: 'assets/fonts/Roboto-Regular.ttf',
          libassAndroidFontName: 'Roboto',
        ),
      ),
    );
    _s._controller = VideoController(
      _s._player,
      configuration: _s._hwDecMode.videoControllerConfiguration,
    );
    _s._playerReady = true;
    _s._playbackStopped = false;
    if (mounted) setState(() {});
    try {
      await openPlayerStream(
        _s._player,
        url: snapshot.url,
        headers: snapshot.headers.isEmpty ? null : snapshot.headers,
        providerId: snapshot.providerId,
        startAt: snapshot.position,
      );
      _wirePlayerSubscriptionsAfterPipRestore();
      if (snapshot.playing) {
        await _s._player.play();
      } else {
        await _s._player.pause();
      }
    } catch (e) {
      debugPrint('[DesktopPlayer] restoreFromPip failed: $e');
    }
    if (mounted) setState(() {});
  }

  void _wirePlayerSubscriptionsAfterPipRestore() {
    // Re-use the same listeners _initPlayback attaches after open.
    _s._positionSub = _s._player.stream.position.listen((p) {
      if (CastingService.instance.airPlayActive.value) return;
      _s._positionNotifier.value = p;
    });
    _s._durationSub = _s._player.stream.duration.listen((d) {
      _s._durationNotifier.value = d;
    });
    _s._playingSub = _s._player.stream.playing.listen((v) {
      if (CastingService.instance.airPlayActive.value) return;
      _s._isPlayingNotifier.value = v;
    });
    _s._bufferingSub = _s._player.stream.buffering.listen((v) {
      if (CastingService.instance.airPlayActive.value) {
        if (_s._isBufferingNotifier.value) {
          _s._isBufferingNotifier.value = false;
        }
        return;
      }
      _s._isBufferingNotifier.value = v;
    });
    _s._volumeSub = _s._player.stream.volume.listen((v) {
      _s._volumeNotifier.value = v;
    });
  }

  Future<void> closeFromPip() async {
    _s._releasedForPip = false;
    _s._bypassEscapeArm = true;
    await _exitPlayer();
  }

  Future<void> stopForNewPlay() async {
    if (_s._disposed) return;
    final existing = _s._stopForNewPlayCompleter;
    if (existing != null) return existing.future;
    final c = Completer<void>();
    _s._stopForNewPlayCompleter = c;
    _s._bypassEscapeArm = true;
    await _exitPlayer();
    if (!c.isCompleted) {
      await c.future.timeout(const Duration(seconds: 8), onTimeout: () {});
    }
  }

  @override
  void onWindowEnterFullScreen() {
    if (!mounted || _s._disposed) return;
    setState(() => _s._isFullscreen = true);
  }

  @override
  void onWindowLeaveFullScreen() {
    if (!mounted || _s._disposed) return;
    PlayerBackExitGate.cancelExitArmExpiry();
    setState(() {
      _s._isFullscreen = false;
      _s._escapeExitArmed = false;
    });
  }

  void _syncChromeHideTimer() {
    if (!_s._showControls) {
      _s._hideTimer?.cancel();
      return;
    }
    _startHideTimer();
  }

  void _onPlayerStatusForChromeHide() {
    _syncChromeHideTimer();
  }

  void _startHideTimer() {
    _s._hideTimer?.cancel();
    if (_s._holdChromeHideUntilPointer) return;
    if (_s._isInitPlaybackRunning ||
        !_s._playbackConfirmed ||
        _s._hasError ||
        !_s._isPlayingNotifier.value ||
        _statusBlocksControlsHide) {
      return;
    }
    _s._hideTimer = Timer(const Duration(seconds: 3), () {
      if (mounted &&
          !_s._disposed &&
          !_s._hasError &&
          _s._playbackConfirmed &&
          !_s._isInitPlaybackRunning &&
          !_s._holdChromeHideUntilPointer &&
          !_s._statusBlocksControlsHide) {
        _hideChromeIntentional();
      }
    });
  }

  /// Real pointer motion over the video — ignore zero-delta / suppressed hovers.
  void _onPointerHover(PointerHoverEvent event) {
    final until = _s._suppressChromeRevealUntil;
    if (until != null && DateTime.now().isBefore(until)) return;
    final pos = event.position;
    final last = _s._lastHoverPos;
    if (last != null && (last - pos).distanceSquared < 0.25) return;
    _s._lastHoverPos = pos;
    _s._holdChromeHideUntilPointer = false;
    _revealChrome();
  }

  void _onMouseMove() {
    // Tap / key / chrome button — always show.
    _s._suppressChromeRevealUntil = null;
    _s._holdChromeHideUntilPointer = false;
    _revealChrome();
  }

  Movie? get _displayMovie => _s._heroMovie ?? widget.movie;

  String get _displayTitle => _s._displayMovie?.title ?? widget.title;

  String? get _hubEpisodeLine {
    if (widget.episodes == null) return null;
    final n = widget.hubEpisodeNumber ?? widget.selectedEpisode;
    if (n == null) return null;
    final ep = n == n.truncateToDouble() ? n.toInt() : n;
    final season = widget.selectedSeason;
    if (season != null) return 'S$season E$ep';
    return 'Episode $ep';
  }

  String? get _pausedEpisodeOverview =>
      widget.episodeOverview ?? _s._episodeOverview;

  Future<void> _loadHeroMetadata() async {
    final movie = widget.movie;
    if (movie == null) return;
    final hubEpisodes = widget.episodes != null;
    // Hub episode lists own episode overview; still enrich thin title meta
    // (logo / synopsis / genres) when the pack did not ship them.
    if (hubEpisodes && !playerNeedsRichMetadata(movie)) return;
    final metadata = await loadPlayerHeroMetadata(
      movie: movie,
      season: hubEpisodes ? null : widget.selectedSeason,
      episode: hubEpisodes ? null : widget.selectedEpisode,
    );
    if (!mounted || metadata == null) return;
    setState(() {
      _s._heroMovie = metadata.movie;
      if (!hubEpisodes) {
        _s._episodeOverview = metadata.episodeOverview;
      }
    });
  }

  // ─────────────────────────────────────────────────────────────────────────
  //  FULLSCREEN
  // ─────────────────────────────────────────────────────────────────────────

  Future<void> _toggleFullscreen() async {
    final next = await DesktopWindowGeometry.toggleFullscreen();
    if (mounted) setState(() => _s._isFullscreen = next);
  }

  Future<void> _exitPlayer() async {
    // Escape + Back (or held Escape) can re-enter while stop awaits - second
    // pop throws Bad state: No element / !_debugLocked.
    if (_s._exitInProgress || _s._disposed) return;
    // First Back closes an open panel/menu; second exits (mobile parity).
    // Escape uses local [_handleEscapeKey] — force path skips overlay-only return.
    if (!_s._bypassEscapeArm && dismissAnyPlayerChromeOverlay()) return;
    _s._bypassEscapeArm = false;
    PlayerBackExitGate.cancelExitArmExpiry();
    _s._escapeExitArmed = false;
    _s._escapeHandledAt = null;
    _s._exitInProgress = true;
    // Capture before awaits - State may unmount during stop; dismiss must still run.
    final nav = Navigator.of(context, rootNavigator: true);
    final result = _s._positionNotifier.value;
    await DesktopWindowGeometry.leavePlayerChrome();
    if (mounted) setState(() => _s._isFullscreen = false);
    _s._cancelPendingStreamWork();
    await _s._saveWatchHistory();
    // Instant native mute/pause/ao=null - do not await hung media_kit stop
    // before popping (that left the UI stuck with audio still playing).
    await _s._stopPlaybackForExit();
    // Strip loading under the player first — pop-then-dismiss paints resolve UI.
    dismissActiveLoadingOverlayRoute(nav);
    if (nav.mounted && nav.canPop()) {
      nav.pop(result);
    }
  }

  /// Back icon / mouse Back / trackpad — leave immediately (no Escape arm).
  void _forceLeavePlayer() {
    _s._bypassEscapeArm = true;
    unawaited(_exitPlayer());
  }

  // ─────────────────────────────────────────────────────────────────────────
  //  KEYBOARD SHORTCUTS
  // ─────────────────────────────────────────────────────────────────────────

  bool _handleKeyEvent(KeyEvent event) {
    if (event is! KeyDownEvent) return false;

    // Allow leaving while the player shell is still initializing (black
    // spinner). Other shortcuts wait until controls are ready.
    if (!_s._playerReady) {
      if (event.logicalKey == LogicalKeyboardKey.escape) {
        _forceLeavePlayer();
        return true;
      }
      return false;
    }

    final key = event.logicalKey;

    // Space toggles playback only — do not reveal chrome (mouse / other keys do).
    if (key == LogicalKeyboardKey.space) {
      unawaited(_s._togglePlayPause());
      if (_s._showControls) _startHideTimer();
      return true;
    }

    // Escape: one local ladder. Never maybePop — Flutter DismissIntent and
    // Shortcuts also see Escape; maybePop let a twin arm then leave.
    if (key == LogicalKeyboardKey.escape) {
      _handleEscapeKey();
      return true;
    }

    _onMouseMove();

    if (key == LogicalKeyboardKey.arrowLeft) {
      final delta = HardwareKeyboard.instance.isShiftPressed
          ? const Duration(seconds: -30)
          : const Duration(seconds: -10);
      var newPos = _s._positionNotifier.value + delta;
      if (newPos < Duration.zero) newPos = Duration.zero;
      if (newPos > _s._durationNotifier.value) {
        newPos = _s._durationNotifier.value;
      }
      unawaited(_s._seekTo(newPos));
    } else if (key == LogicalKeyboardKey.arrowRight) {
      final delta = HardwareKeyboard.instance.isShiftPressed
          ? const Duration(seconds: 30)
          : const Duration(seconds: 10);
      var newPos = _s._positionNotifier.value + delta;
      if (newPos < Duration.zero) newPos = Duration.zero;
      if (newPos > _s._durationNotifier.value) {
        newPos = _s._durationNotifier.value;
      }
      unawaited(_s._seekTo(newPos));
    } else if (key == LogicalKeyboardKey.arrowUp && _s._volumeControlSelected) {
      _s._player.setVolume((_s._volumeNotifier.value + 5).clamp(0, 150));
    } else if (key == LogicalKeyboardKey.arrowDown &&
        _s._volumeControlSelected) {
      _s._player.setVolume((_s._volumeNotifier.value - 5).clamp(0, 150));
    } else if (key == LogicalKeyboardKey.keyM) {
      _s._player.setVolume(_s._volumeNotifier.value > 0 ? 0.0 : 100.0);
    } else if (key == LogicalKeyboardKey.keyF) {
      _toggleFullscreen();
    } else if (key == LogicalKeyboardKey.keyL) {
      _s._toggleLoop();
    } else {
      return false;
    }
    return true;
  }

  // ─────────────────────────────────────────────────────────────────────────
  //  ASPECT RATIO CYCLE
  // ─────────────────────────────────────────────────────────────────────────

  /// Short label shown on the pill button for the current fit mode.
  String get _videoFitLabel => switch (_s._videoFit) {
    BoxFit.contain => 'FIT',
    BoxFit.cover => 'CROP',
    BoxFit.fill => 'FILL',
    _ => 'FIT',
  };
}
