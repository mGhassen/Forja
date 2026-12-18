package com.forjahq.app

import android.app.Activity
import android.content.Context
import android.graphics.Color
import android.graphics.Matrix
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.LayoutInflater
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.WindowManager
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.VideoSize
import androidx.media3.common.text.CueGroup
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.drm.DefaultDrmSessionManagerProvider
import androidx.media3.exoplayer.DefaultLivePlaybackSpeedControl
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.LivePlaybackSpeedControl
import androidx.media3.exoplayer.SeekParameters
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.source.LoadEventInfo
import androidx.media3.exoplayer.source.MediaLoadData
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.abs

/** Widevine / ClearKey license request from Dart (RFC-101). */
data class ExoDrmOptions(
    val scheme: String = "widevine",
    val licenseUrl: String = "",
    val licenseHeaders: Map<String, String> = emptyMap(),
)

/** Playback hints from Dart (IPTV live vs Home VOD). */
data class ExoOpenOptions(
    val live: Boolean = false,
    /** Explicit Settings opt-in only. 0 = full quality (never auto-cap). */
    val maxVideoHeight: Int = 0,
    /** Soft bitrate companion when [maxVideoHeight] is set. 0 = none. */
    val maxVideoBitrate: Int = 0,
    val drm: ExoDrmOptions? = null,
)

private const val TAG = "ForjaExo"

// Live IPTV: deeper buffers for underrun cushion. Quality caps are opt-in from
// Dart (Settings → IPTV live max quality); never applied automatically.
private const val LIVE_MIN_BUFFER_MS = 12_000
private const val LIVE_MAX_BUFFER_MS = 45_000
private const val LIVE_BUFFER_FOR_PLAYBACK_MS = 2_000
private const val LIVE_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS = 4_000
private const val LIVE_TARGET_OFFSET_MS = 8_000L
private const val LIVE_MIN_OFFSET_MS = 3_000L
private const val LIVE_MAX_OFFSET_MS = 25_000L
// Android TV (Xiaomi A11 etc.): sit further behind the edge + deeper LoadControl
// so CDN jitter does not clockwork-rebuffer.
// Live speed catch-up stays off on ATV — 0.97–1.03 drains the cushion and
// re-triggers STATE_BUFFERING (issue 233).
private const val LIVE_ATV_MIN_BUFFER_MS = 25_000
private const val LIVE_ATV_MAX_BUFFER_MS = 70_000
private const val LIVE_ATV_BUFFER_FOR_PLAYBACK_MS = 2_500
private const val LIVE_ATV_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS = 3_500
private const val LIVE_ATV_TARGET_OFFSET_MS = 18_000L
private const val LIVE_ATV_MIN_OFFSET_MS = 8_000L
private const val LIVE_ATV_MAX_OFFSET_MS = 40_000L
/** Live edge catch-up speed — phone HD/FHD only. ATV + 4K lock to 1.0. */
private const val LIVE_SPEED_MIN = 0.97f
private const val LIVE_SPEED_MAX = 1.03f
private const val LIVE_UHD_MIN_HEIGHT = 2160
private const val LIVE_UHD_MIN_WIDTH = 3840
/** After each rebuffer, sit further from the edge (default Media3 is 500ms). */
private const val LIVE_TARGET_OFFSET_INCREMENT_ON_REBUFFER_MS = 2_000L

/** IPTV continuity proxy / local progressive — not a real HLS live edge. */
private fun isLoopbackProgressiveLive(url: String): Boolean {
    val lower = url.lowercase()
    return lower.contains("127.0.0.1") || lower.contains("localhost")
}

// Home VOD. Media3 stock gives no back buffer at all, so every backward seek
// re-fetched from the CDN (issue 151). The byte allocator still caps the real
// depth, so the generous max only pays off on low-bitrate streams.
private const val VOD_MIN_BUFFER_MS = 30_000
private const val VOD_MAX_BUFFER_MS = 120_000
private const val VOD_BUFFER_FOR_PLAYBACK_MS = 2_500
private const val VOD_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS = 5_000
/** Small enough not to crowd 4K MediaCodec surfaces on a TV box. */
private const val VOD_BACK_BUFFER_MS = 15_000

private fun isTelevisionContext(context: Context): Boolean =
    PlatformUtils.isAndroidTv(context)

private fun isUhdVideo(width: Int, height: Int): Boolean =
    height >= LIVE_UHD_MIN_HEIGHT || width >= LIVE_UHD_MIN_WIDTH

class ExoPlayerHost(
    private val context: Context,
    private val viewId: Int,
    private val activityProvider: () -> Activity?,
    private val emitEvent: (Map<String, Any?>) -> Unit,
) {
    private val mainHandler = Handler(Looper.getMainLooper())
    private var playerView: PlayerView? = null
    private var player: ExoPlayer? = null
    /**
     * Flutter external texture (issue 479). Preferred over PlatformView
     * TextureView — same paint class as MediaKit mediacodec_embed / video_player.
     */
    private var surfaceProducer: TextureRegistry.SurfaceProducer? = null
    /** True while Exo has no Surface (producer cleanup or not yet available). */
    private var needsSurface = true
    private var progressRunnable: Runnable? = null
    private var videoAuto = true
    private var lastUrl: String? = null
    private var lastOptions: ExoOpenOptions = ExoOpenOptions()
    private var lastHeaders: Map<String, String> = emptyMap()
    /** Whether the current pipeline was built with the disk cache in front. */
    private var lastCached = false
    /** One display mode switch per media — [Format.frameRate] can re-fire. */
    private var frameRateApplied = false
    /** Last Dart resize mode — re-applied when Flutter remounts the PlatformView. */
    private var resizeMode: Int = AspectRatioFrameLayout.RESIZE_MODE_FIT
    /** Last subtitle appearance — re-applied when Flutter remounts the PlatformView. */
    private var subtitleStyle: SubtitleStyleParams? = null
    /**
     * Live playback-speed catch-up locked off for UHD. Null until first size
     * sample so HD keeps 0.97–1.03 (issue 138).
     */
    private var liveSpeedDisabledForUhd: Boolean? = null

    /** Media3 BandwidthMeter estimate (bps). Often the only rate on IPTV TS. */
    private var bandwidthEstimateBps: Int = 0
    /** EWMA from DATA_TYPE_MEDIA load completions (bps). */
    private var measuredMediaBitrateBps: Int = 0
    private var loadWindowBytes: Long = 0L
    private var loadWindowStartMs: Long = 0L
    private var droppedFramesAccum: Int = 0

    /**
     * Audio override to re-apply after [setSubtitles] soft-reloads the
     * MediaItem (issue 537). `setMediaItem` drops TrackSelectionOverrides;
     * Dart track ids (`type:group:index`) also shift when text groups appear.
     */
    private var pendingAudioRestore: AudioTrackFingerprint? = null

    private data class AudioTrackFingerprint(
        val language: String,
        val label: String,
        val formatId: String,
        val bitrate: Int,
        val channelCount: Int,
        val sampleMimeType: String,
        /** Index among audio tracks only — fallback when lang/id are empty. */
        val audioOrdinal: Int,
    )

    /**
     * Live edge catch-up. Returns 1.0 on Android TV (periodic rebuffer cycle)
     * and for UHD (audio warble — issue 138). Phone HD/FHD keep
     * DefaultLivePlaybackSpeedControl.
     */
    private val liveSpeedControl = object : LivePlaybackSpeedControl {
        private val inner = DefaultLivePlaybackSpeedControl.Builder()
            .setFallbackMinPlaybackSpeed(LIVE_SPEED_MIN)
            .setFallbackMaxPlaybackSpeed(LIVE_SPEED_MAX)
            .setTargetLiveOffsetIncrementOnRebufferMs(
                LIVE_TARGET_OFFSET_INCREMENT_ON_REBUFFER_MS,
            )
            .build()

        override fun setLiveConfiguration(liveConfiguration: MediaItem.LiveConfiguration) {
            inner.setLiveConfiguration(liveConfiguration)
        }

        override fun setTargetLiveOffsetOverrideUs(liveOffsetUs: Long) {
            inner.setTargetLiveOffsetOverrideUs(liveOffsetUs)
        }

        override fun notifyRebuffer() {
            inner.notifyRebuffer()
        }

        override fun getAdjustedPlaybackSpeed(
            liveOffsetUs: Long,
            bufferedDurationUs: Long,
        ): Float {
            if (isTelevisionContext(context) || liveSpeedDisabledForUhd == true) {
                return 1f
            }
            return inner.getAdjustedPlaybackSpeed(liveOffsetUs, bufferedDurationUs)
        }

        override fun getTargetLiveOffsetUs(): Long = inner.targetLiveOffsetUs
    }

    private data class SubtitleStyleParams(
        val sizeSp: Float,
        val textColorArgb: Int,
        val backgroundOpacity: Float,
        val bottomPaddingPx: Float,
        val bold: Boolean,
        val font: String,
    )

    private val listener = object : Player.Listener {
        override fun onPlaybackStateChanged(state: Int) {
            when (state) {
                // True rebuffer — not isLoading. Live IPTV stays isLoading while
                // happily playing (prefetch), which used to stick "Reconnecting…".
                Player.STATE_BUFFERING ->
                    emit(mapOf("type" to "buffering", "value" to true))
                Player.STATE_READY -> {
                    // Restore before Dart sees READY. Skip emitTracks when an
                    // override was applied — Media3 fires onTracksChanged with
                    // the real selection; an immediate emit would still show
                    // the default audio (issue 537).
                    val audioRestored = restorePendingAudioOverride()
                    emit(mapOf("type" to "ready"))
                    emit(mapOf("type" to "buffering", "value" to false))
                    if (!audioRestored) emitTracks()
                    player?.videoSize?.let { applyLiveSpeedForVideoSize(it) }
                    applyContentFrameRate()
                }
                Player.STATE_ENDED -> emit(mapOf("type" to "ended"))
            }
            emitProgress()
            syncKeepScreenOn()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            emit(mapOf("type" to "playing", "value" to isPlaying))
            if (isPlaying) {
                emit(mapOf("type" to "buffering", "value" to false))
            }
            // ATV Ambient/screensaver: FLAG_KEEP_SCREEN_ON while playWhenReady
            // (MediaKit Video re-holds wakelock on playing; Exo did not).
            syncKeepScreenOn()
        }

        override fun onTracksChanged(tracks: Tracks) {
            emitTracks()
            player?.videoSize?.let { applyLiveSpeedForVideoSize(it) }
        }

        override fun onVideoSizeChanged(videoSize: VideoSize) {
            applyLiveSpeedForVideoSize(videoSize)
            applyContentFrameRate()
            refreshContentFrameLayout()
            emitVideoSize(videoSize)
        }

        override fun onPlaybackParametersChanged(playbackParameters: PlaybackParameters) {
            // Clamp if live catch-up still nudges while UHD-locked.
            if (liveSpeedDisabledForUhd == true &&
                abs(playbackParameters.speed - 1f) > 0.001f
            ) {
                player?.setPlaybackSpeed(1f)
            }
        }

        override fun onRenderedFirstFrame() {
            // Physical ATV SurfaceView bind health — Dart falls back to
            // TextureView when READY/playing never emits this (audio-only).
            emit(mapOf("type" to "renderedFirstFrame"))
            refreshContentFrameLayout()
        }

        override fun onCues(cueGroup: CueGroup) {
            // Flutter paints cues above the PlatformView — native SubtitleView
            // inside VirtualDisplay often never refreshes on OEM ATV (issue 230).
            // Some PlayerView builds bring it back after setPlayer; a visible
            // native view would paint every cue a second time under Flutter's.
            playerView?.subtitleView?.let { native ->
                if (native.visibility != View.GONE) {
                    Log.w(TAG, "native SubtitleView was visible — hiding (cues are Flutter-painted)")
                    native.visibility = View.GONE
                }
            }
            val texts = ArrayList<String>(cueGroup.cues.size)
            for (cue in cueGroup.cues) {
                val raw = cue.text?.toString()?.trim().orEmpty()
                if (raw.isNotEmpty()) texts.add(raw)
            }
            emit(mapOf("type" to "cues", "texts" to texts))
        }

        override fun onPlayerError(error: PlaybackException) {
            // Include cause (e.g. AAC ASC ArrayIndexOutOfBounds) so Dart can
            // treat extractor deaths as hard-open fails and swap engines.
            val detail = buildString {
                append(error.message ?: error.toString())
                var c = error.cause
                var depth = 0
                while (c != null && depth < 4) {
                    append(": ")
                    append(c.javaClass.simpleName)
                    val cm = c.message
                    if (!cm.isNullOrBlank()) {
                        append(": ")
                        append(cm)
                    }
                    c = c.cause
                    depth++
                }
            }
            emit(
                mapOf(
                    "type" to "error",
                    "message" to detail,
                ),
            )
        }
    }

    /**
     * Frame-health + stream-stats telemetry. Decoder logs stay in
     * `logcat -s ForjaExo` (issue 108). Bitrate/drop counters feed Dart stats.
     */
    private val frameHealthListener = object : AnalyticsListener {
        override fun onVideoDecoderInitialized(
            eventTime: AnalyticsListener.EventTime,
            decoderName: String,
            initializedTimestampMs: Long,
            initializationDurationMs: Long,
        ) {
            Log.i("ForjaExo", "video decoder=$decoderName")
        }

        override fun onVideoInputFormatChanged(
            eventTime: AnalyticsListener.EventTime,
            format: androidx.media3.common.Format,
            decoderReuseEvaluation: androidx.media3.exoplayer.DecoderReuseEvaluation?,
        ) {
            Log.i(
                "ForjaExo",
                "video format=${format.sampleMimeType} " +
                    "${format.width}x${format.height} fps=${format.frameRate}",
            )
        }

        override fun onDroppedVideoFrames(
            eventTime: AnalyticsListener.EventTime,
            droppedFrames: Int,
            elapsedMs: Long,
        ) {
            droppedFramesAccum += droppedFrames.coerceAtLeast(0)
            Log.w("ForjaExo", "dropped $droppedFrames frames in ${elapsedMs}ms")
        }

        override fun onBandwidthEstimate(
            eventTime: AnalyticsListener.EventTime,
            totalLoadTimeMs: Int,
            totalBytesLoaded: Long,
            bitrateEstimate: Long,
        ) {
            if (bitrateEstimate > 0) {
                bandwidthEstimateBps = bitrateEstimate.toInt().coerceAtLeast(0)
            }
        }

        override fun onLoadCompleted(
            eventTime: AnalyticsListener.EventTime,
            loadEventInfo: LoadEventInfo,
            mediaLoadData: MediaLoadData,
        ) {
            if (mediaLoadData.dataType != C.DATA_TYPE_MEDIA) return
            val bytes = loadEventInfo.bytesLoaded
            if (bytes <= 0L) return
            val now = SystemClock.elapsedRealtime()
            if (loadWindowStartMs == 0L) loadWindowStartMs = now
            loadWindowBytes += bytes
            val elapsed = now - loadWindowStartMs
            if (elapsed >= 2_000L && loadWindowBytes > 0L) {
                measuredMediaBitrateBps =
                    ((loadWindowBytes * 8L * 1000L) / elapsed).toInt().coerceAtLeast(0)
                // Slide the window so a long live session stays responsive.
                if (elapsed >= 5_000L) {
                    loadWindowBytes /= 2
                    loadWindowStartMs = now - (elapsed / 2)
                }
            }
        }
    }

    private fun resetPlaybackStats() {
        bandwidthEstimateBps = 0
        measuredMediaBitrateBps = 0
        loadWindowBytes = 0L
        loadWindowStartMs = 0L
        droppedFramesAccum = 0
    }

    /**
     * Bind MediaCodec to a Flutter [TextureRegistry.SurfaceProducer] Surface
     * (issue 479). Replaces PlatformView TextureView for Exo video paint.
     */
    fun attachSurfaceProducer(producer: TextureRegistry.SurfaceProducer) {
        if (surfaceProducer === producer) return
        releaseSurfaceProducer(clearPlayerSurface = true)
        surfaceProducer = producer
        needsSurface = true
        producer.setCallback(
            object : TextureRegistry.SurfaceProducer.Callback {
                override fun onSurfaceAvailable() {
                    bindVideoSurface()
                }

                override fun onSurfaceCleanup() {
                    player?.setVideoSurface(null)
                    needsSurface = true
                }
            },
        )
        bindVideoSurface()
        player?.videoSize?.let { emitVideoSize(it) }
    }

    private fun bindVideoSurface() {
        val producer = surfaceProducer ?: return
        val surface: Surface? = producer.surface
        if (surface == null) {
            needsSurface = true
            return
        }
        val exo = player
        if (exo == null) {
            // create() runs before open() — surface is ready; bind on prepare.
            needsSurface = true
            return
        }
        exo.setVideoSurface(surface)
        needsSurface = false
        Log.i(TAG, "bound SurfaceProducer id=${producer.id()}")
    }

    private fun releaseSurfaceProducer(clearPlayerSurface: Boolean) {
        if (clearPlayerSurface) {
            try {
                player?.setVideoSurface(null)
            } catch (_: Exception) {
            }
        }
        val producer = surfaceProducer ?: return
        surfaceProducer = null
        needsSurface = true
        try {
            producer.release()
        } catch (_: Exception) {
        }
    }

    private fun emitVideoSize(videoSize: VideoSize) {
        if (videoSize.width <= 0 || videoSize.height <= 0) return
        emit(
            mapOf(
                "type" to "videoSize",
                "width" to videoSize.width,
                "height" to videoSize.height,
                "pixelRatio" to videoSize.pixelWidthHeightRatio.toDouble(),
            ),
        )
    }

    fun attachView(view: PlayerView) {
        // SurfaceProducer path owns the video Surface — do not also bind PlayerView.
        if (surfaceProducer != null) {
            Log.i(TAG, "attachView ignored — SurfaceProducer active")
            return
        }
        if (playerView === view) return
        // Remount: swap surface without releasing the ExoPlayer host.
        playerView?.player = null
        playerView = view
        view.useController = false
        // Remounted PlayerView defaults to FIT in XML — restore last mode so a
        // mid-stream remount cannot leave Zoom/Fill stuck or drop a user Fit.
        view.resizeMode = resizeMode
        // Cue paint is Flutter-side (issue 230) — keep native SubtitleView off.
        view.subtitleView?.visibility = View.GONE
        player?.let { view.player = it }
        // After MediaKit→Exo, TextureView can keep a bad scale until layout
        // remeasures (issue 129). Force a content-frame pass once attached.
        refreshContentFrameLayout()
    }

    fun detachView(view: PlayerView) {
        // Ignore stale PlatformView dispose after a remount already attached a new view.
        if (playerView !== view) return
        view.player = null
        playerView = null
    }

    fun open(
        url: String,
        headers: Map<String, String>,
        startMs: Long,
        subtitles: List<Map<String, String>>,
        options: ExoOpenOptions = ExoOpenOptions(),
    ) {
        videoAuto = true
        liveSpeedDisabledForUhd = null
        frameRateApplied = false
        pendingAudioRestore = null
        val hasDrm = options.drm?.licenseUrl?.isNotBlank() == true
        // Never cache encrypted DRM segments in the clear VOD disk cache.
        val cached = !options.live && !hasDrm && ForjaExoMediaCache.isCacheable(url)
        val existing = player
        // Soft reopen: reuse the ExoPlayer when the pipeline shape matches.
        // Full release+recreate on every IPTV reload / recovery ANRs ATV — goldfish
        // / MediaCodec release often exceeds the 5s input window (issue 128).
        val canReuse = existing != null &&
            lastOptions.live == options.live &&
            lastOptions.maxVideoHeight == options.maxVideoHeight &&
            lastOptions.maxVideoBitrate == options.maxVideoBitrate &&
            lastOptions.drm == options.drm &&
            lastHeaders == headers &&
            lastCached == cached
        // Release the old pipeline before remembering this open — stopInternal
        // clears lastUrl / lastOptions, and setSubtitles needs them later.
        if (!canReuse) stopInternal(releasePlayer = true)
        lastUrl = url
        lastOptions = options
        lastHeaders = headers
        lastCached = cached
        resetPlaybackStats()
        if (canReuse) {
            applyLiveTrackCaps(existing!!, options)
            existing.setMediaItem(
                mediaItemBuilder(url, subtitles, options).build(),
                /* resetPosition= */ startMs <= 0,
            )
            existing.prepare()
            if (startMs > 0) {
                existing.seekTo(startMs)
            }
            existing.playWhenReady = true
            startProgressLoop()
            // isPlaying may not re-fire when already true — re-assert Ambient lock.
            syncKeepScreenOn()
            return
        }

        val httpFactory = buildHttpFactory(headers)
        // DefaultDataSource handles file:// / content:// / asset; HTTP goes through [httpFactory].
        val baseFactory = DefaultDataSource.Factory(context, httpFactory)
        val dataSourceFactory = if (cached) {
            ForjaExoMediaCache.wrap(context, baseFactory)
        } else {
            baseFactory
        }
        val mediaSourceFactory = DefaultMediaSourceFactory(context)
            .setDataSourceFactory(dataSourceFactory)
            .setDrmSessionManagerProvider { mediaItem ->
                val drm = DefaultDrmSessionManagerProvider()
                drm.setDrmHttpDataSourceFactory(httpFactory)
                drm.get(mediaItem)
            }

        val builder = mediaItemBuilder(url, subtitles, options)

        val loadControl = if (options.live) {
            val atv = isTelevisionContext(context)
            DefaultLoadControl.Builder()
                .setBufferDurationsMs(
                    if (atv) LIVE_ATV_MIN_BUFFER_MS else LIVE_MIN_BUFFER_MS,
                    if (atv) LIVE_ATV_MAX_BUFFER_MS else LIVE_MAX_BUFFER_MS,
                    if (atv) LIVE_ATV_BUFFER_FOR_PLAYBACK_MS else LIVE_BUFFER_FOR_PLAYBACK_MS,
                    if (atv) {
                        LIVE_ATV_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS
                    } else {
                        LIVE_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS
                    },
                )
                .setPrioritizeTimeOverSizeThresholds(true)
                .build()
        } else {
            DefaultLoadControl.Builder()
                .setBufferDurationsMs(
                    VOD_MIN_BUFFER_MS,
                    VOD_MAX_BUFFER_MS,
                    VOD_BUFFER_FOR_PLAYBACK_MS,
                    VOD_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS,
                )
                .setBackBuffer(VOD_BACK_BUFFER_MS, /* retainBackBufferFromKeyframe= */ true)
                // Left false on purpose: the byte allocator stays the hard cap so
                // a 4K remux cannot buffer 120s into RAM on a TV box.
                .setPrioritizeTimeOverSizeThresholds(false)
                .build()
        }

        // Prefer HW decode; fall back to software if MediaCodec rejects the
        // stream (common on weak ATV SoCs with odd IPTV profiles).
        val renderersFactory = DefaultRenderersFactory(context)
            .setEnableDecoderFallback(true)
            .setExtensionRendererMode(DefaultRenderersFactory.EXTENSION_RENDERER_MODE_OFF)
            // Media3 only enables async MediaCodec queueing by default on API 31+.
            // Older leanback SoCs (Android 7 TVs) queue on the playback thread and
            // drop frames under load — force it on for even frame pacing (issue 108).
            .forceEnableMediaCodecAsynchronousQueueing()

        val exoBuilder = ExoPlayer.Builder(context)
            .setMediaSourceFactory(mediaSourceFactory)
            .setRenderersFactory(renderersFactory)
            .setLoadControl(loadControl)
            .setLivePlaybackSpeedControl(liveSpeedControl)
        if (!options.live && isTelevisionContext(context)) {
            // D-pad ±10s on a remote must feel instant. PREVIOUS_SYNC (not
            // CLOSEST_SYNC) so a resume never lands past unwatched footage.
            exoBuilder.setSeekParameters(SeekParameters.PREVIOUS_SYNC)
        }
        val exo = exoBuilder.build()
        // Pause when another app takes audio focus (Netflix, etc.) — issue 134.
        exo.setAudioAttributes(
            AudioAttributes.Builder()
                .setUsage(C.USAGE_MEDIA)
                .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
                .build(),
            /* handleAudioFocus= */ true,
        )
        exo.addListener(listener)
        exo.addAnalyticsListener(frameHealthListener)
        // Weak TVs throttle decode when nothing holds a wake lock. A two-hour
        // movie needs this at least as much as a live channel does (issue 151).
        exo.setWakeMode(
            if (ForjaExoMediaCache.isCacheable(url)) {
                C.WAKE_MODE_NETWORK
            } else {
                C.WAKE_MODE_LOCAL
            },
        )
        player = exo
        if (surfaceProducer != null) {
            // Issue 479: HW frames → Flutter TextureRegistry, not PlayerView.
            bindVideoSurface()
        } else {
            playerView?.player = exo
        }

        applyLiveTrackCaps(exo, options)

        exo.setMediaItem(builder.build())
        exo.prepare()
        if (startMs > 0) {
            exo.seekTo(startMs)
        }
        exo.playWhenReady = true
        startProgressLoop()
        syncKeepScreenOn()
    }

    /**
     * Soft-reload the current media with new external subtitle sideloads,
     * preserving position and play/pause. Used when online subs arrive or
     * the user picks a language after open.
     *
     * Remounts MergingMediaPeriod via [ExoPlayer.setMediaItem], which clears
     * track overrides — capture any user audio pick and restore on READY
     * (issue 537).
     */
    fun setSubtitles(subtitles: List<Map<String, String>>): Int {
        val p = player
        val url = lastUrl
        if (p == null || url == null) {
            Log.w(TAG, "setSubtitles skipped: player=${p != null} url=${url != null}")
            return 0
        }
        val pos = p.currentPosition
        val playWhenReady = p.playWhenReady
        pendingAudioRestore = captureAudioOverrideFingerprint(p)
        val item = mediaItemBuilder(url, subtitles, lastOptions).build()
        val accepted = item.localConfiguration?.subtitleConfigurations?.size ?: 0
        Log.i(
            TAG,
            "setSubtitles n=${subtitles.size} accepted=$accepted pos=$pos " +
                "audioRestore=${pendingAudioRestore != null}",
        )
        p.setMediaItem(item, pos)
        p.prepare()
        p.playWhenReady = playWhenReady
        return accepted
    }

    /**
     * Fingerprint of the currently selected audio track.
     *
     * Always capture: after [setMediaItem] Media3 may re-pick a different
     * default language. TrackGroup has no type field to filter overrides by.
     */
    private fun captureAudioOverrideFingerprint(p: ExoPlayer): AudioTrackFingerprint? {
        val tracks = p.currentTracks
        var audioOrdinal = 0
        for (gi in 0 until tracks.groups.size) {
            val group = tracks.groups[gi]
            if (group.type != C.TRACK_TYPE_AUDIO) continue
            for (ti in 0 until group.length) {
                // Same filter as restore — ordinals must stay aligned.
                if (!group.isTrackSupported(ti)) continue
                if (group.isTrackSelected(ti)) {
                    val f = group.getTrackFormat(ti)
                    return AudioTrackFingerprint(
                        language = f.language.orEmpty(),
                        label = f.label.orEmpty(),
                        formatId = f.id.orEmpty(),
                        bitrate = positiveBitrate(f.bitrate),
                        channelCount = positiveOrZero(f.channelCount),
                        sampleMimeType = f.sampleMimeType.orEmpty(),
                        audioOrdinal = audioOrdinal,
                    )
                }
                audioOrdinal++
            }
        }
        return null
    }

    /** @return true when an audio override was applied (wait for onTracksChanged). */
    private fun restorePendingAudioOverride(): Boolean {
        val fp = pendingAudioRestore ?: return false
        pendingAudioRestore = null
        val p = player ?: return false
        val tracks = p.currentTracks
        var bestGi = -1
        var bestTi = -1
        var bestScore = 0
        var ordinalGi = -1
        var ordinalTi = -1
        var audioOrdinal = 0
        for (gi in 0 until tracks.groups.size) {
            val group = tracks.groups[gi]
            if (group.type != C.TRACK_TYPE_AUDIO) continue
            for (ti in 0 until group.length) {
                if (!group.isTrackSupported(ti)) continue
                if (audioOrdinal == fp.audioOrdinal) {
                    ordinalGi = gi
                    ordinalTi = ti
                }
                val score = audioFingerprintScore(group.getTrackFormat(ti), fp)
                if (score > bestScore) {
                    bestScore = score
                    bestGi = gi
                    bestTi = ti
                }
                audioOrdinal++
            }
        }
        val minScore = when {
            fp.formatId.isNotEmpty() || fp.language.isNotEmpty() -> 40
            fp.label.isNotEmpty() -> 30
            else -> Int.MAX_VALUE // force ordinal fallback
        }
        val gi: Int
        val ti: Int
        if (bestGi >= 0 && bestScore >= minScore) {
            gi = bestGi
            ti = bestTi
        } else if (ordinalGi >= 0) {
            gi = ordinalGi
            ti = ordinalTi
            Log.i(TAG, "audio restore: ordinal fallback ${fp.audioOrdinal}")
        } else {
            Log.w(TAG, "audio restore: no match (bestScore=$bestScore)")
            return false
        }
        val group = tracks.groups[gi]
        p.trackSelectionParameters = p.trackSelectionParameters
            .buildUpon()
            .setTrackTypeDisabled(C.TRACK_TYPE_AUDIO, false)
            .setOverrideForType(
                TrackSelectionOverride(group.mediaTrackGroup, listOf(ti)),
            )
            .build()
        Log.i(TAG, "audio restore → gi=$gi ti=$ti score=$bestScore")
        return true
    }

    private fun audioFingerprintScore(f: Format, fp: AudioTrackFingerprint): Int {
        var score = 0
        val lang = f.language.orEmpty()
        val label = f.label.orEmpty()
        val id = f.id.orEmpty()
        if (fp.formatId.isNotEmpty() && id == fp.formatId) score += 100
        if (fp.language.isNotEmpty() && lang.equals(fp.language, ignoreCase = true)) {
            score += 40
        }
        if (fp.label.isNotEmpty() && label.equals(fp.label, ignoreCase = true)) {
            score += 30
        }
        val br = positiveBitrate(f.bitrate)
        if (fp.bitrate > 0 && br == fp.bitrate) score += 10
        val ch = positiveOrZero(f.channelCount)
        if (fp.channelCount > 0 && ch == fp.channelCount) score += 5
        if (fp.sampleMimeType.isNotEmpty() &&
            f.sampleMimeType.orEmpty() == fp.sampleMimeType
        ) {
            score += 5
        }
        return score
    }

    fun setSubtitleStyle(
        sizeSp: Float,
        textColorArgb: Int,
        backgroundOpacity: Float,
        bottomPaddingPx: Float,
        bold: Boolean,
        font: String,
    ) {
        // Appearance is applied in Flutter (issue 230). Keep last params for
        // API compatibility with Dart setSubtitleStyle calls.
        subtitleStyle = SubtitleStyleParams(
            sizeSp = sizeSp.coerceIn(10f, 80f),
            textColorArgb = textColorArgb,
            backgroundOpacity = backgroundOpacity.coerceIn(0f, 1f),
            bottomPaddingPx = bottomPaddingPx.coerceAtLeast(0f),
            bold = bold,
            font = font,
        )
    }

    private fun buildHttpFactory(headers: Map<String, String>): HttpDataSource.Factory {
        val httpFactory = OkHttpDataSource.Factory(ForjaPlaybackHttp.client)
        val requestHeaders = headers.toMutableMap()
        val userAgent = requestHeaders.remove("User-Agent")
            ?: requestHeaders.remove("user-agent")
        if (!userAgent.isNullOrEmpty()) {
            httpFactory.setUserAgent(userAgent)
        }
        if (requestHeaders.isNotEmpty()) {
            httpFactory.setDefaultRequestProperties(requestHeaders)
        }
        return httpFactory
    }

    private fun mediaItemBuilder(
        url: String,
        subtitles: List<Map<String, String>>,
        options: ExoOpenOptions,
    ): MediaItem.Builder {
        val builder = MediaItem.Builder().setUri(Uri.parse(url))
        // Force HLS/DASH/SS when the URI path has no extension (e.g. local
        // `/hls-proxy?url=…`). Without this, DefaultMediaSourceFactory picks
        // ProgressiveMediaSource and fails with UnrecognizedInputFormatException
        // on the playlist body — Live Sports Streamed handoff black screen.
        mimeForAdaptiveUrl(url)?.let { builder.setMimeType(it) }
        options.drm?.takeIf { it.licenseUrl.isNotBlank() }?.let { drm ->
            val uuid = when (drm.scheme.lowercase()) {
                "clearkey", "clear_key" -> C.CLEARKEY_UUID
                else -> C.WIDEVINE_UUID
            }
            val drmBuilder = MediaItem.DrmConfiguration.Builder(uuid)
                .setLicenseUri(drm.licenseUrl)
            if (drm.licenseHeaders.isNotEmpty()) {
                drmBuilder.setLicenseRequestHeaders(drm.licenseHeaders)
            }
            builder.setDrmConfiguration(drmBuilder.build())
        }
        if (subtitles.isNotEmpty()) {
            val configs = subtitles.mapNotNull { sub ->
                subtitleConfiguration(sub)
            }
            if (configs.isNotEmpty()) {
                builder.setSubtitleConfigurations(configs)
            }
        }
        // Live IPTV: sit behind the edge so TextureView + weak SoCs have cushion.
        // Phone keeps speed catch-up; ATV locks 1.0 (issue 233); UHD also via
        // [liveSpeedControl].
        // Continuity-proxy loopback is progressive MPEG-TS — LiveConfiguration
        // makes Exo seek/reopen to hold target offset, which kills the proxy
        // producer and gray-screens (issue 199 T18 follow-up). Deep LoadControl
        // still applies via options.live; skip live-edge offsets on loopback.
        if (options.live && !isLoopbackProgressiveLive(url)) {
            val atv = isTelevisionContext(context)
            val speedMin = if (atv) 1.0f else LIVE_SPEED_MIN
            val speedMax = if (atv) 1.0f else LIVE_SPEED_MAX
            builder.setLiveConfiguration(
                MediaItem.LiveConfiguration.Builder()
                    .setTargetOffsetMs(
                        if (atv) LIVE_ATV_TARGET_OFFSET_MS else LIVE_TARGET_OFFSET_MS,
                    )
                    .setMinOffsetMs(
                        if (atv) LIVE_ATV_MIN_OFFSET_MS else LIVE_MIN_OFFSET_MS,
                    )
                    .setMaxOffsetMs(
                        if (atv) LIVE_ATV_MAX_OFFSET_MS else LIVE_MAX_OFFSET_MS,
                    )
                    .setMinPlaybackSpeed(speedMin)
                    .setMaxPlaybackSpeed(speedMax)
                    .build(),
            )
        } else if (options.live && isLoopbackProgressiveLive(url)) {
            Log.i(TAG, "skip LiveConfiguration on continuity-proxy loopback")
        }
        return builder
    }

    /**
     * 4K live: disable Exo live edge speed-ramp (0.97–1.03) — that warble is
     * the stutter. HD/FHD keep catch-up. Adaptive ladder can flip either way.
     */
    private fun applyLiveSpeedForVideoSize(videoSize: VideoSize) {
        if (!lastOptions.live) return
        if (videoSize.width <= 0 && videoSize.height <= 0) return
        val wantDisable = isUhdVideo(videoSize.width, videoSize.height)
        if (liveSpeedDisabledForUhd == wantDisable) return
        liveSpeedDisabledForUhd = wantDisable
        val p = player ?: return
        if (wantDisable && abs(p.playbackParameters.speed - 1f) > 0.001f) {
            p.setPlaybackSpeed(1f)
        }
        Log.i(
            TAG,
            "live speed ${if (wantDisable) "OFF (UHD ${videoSize.width}x${videoSize.height})" else "ON (sub-UHD)"}",
        )
    }

    /**
     * Ask the display for a refresh rate that divides cleanly into the content
     * frame rate (issues 151 / 108). Live is included: a 50 or 25 fps channel on
     * a fixed 60 Hz TV judders exactly like low FPS. [frameRateApplied] makes this
     * one switch per open, so an adaptive ladder flip cannot re-trigger an HDMI
     * re-sync mid-channel.
     *
     * `Format.frameRate` is unset on many HLS variants; those get no switch
     * rather than a guess.
     */
    private fun applyContentFrameRate() {
        if (frameRateApplied) return
        val activity = activityProvider() ?: return
        if (!isTelevisionContext(context)) return
        val fps = player?.videoFormat?.frameRate ?: return
        if (fps <= 0f) return
        frameRateApplied = true
        ForjaDisplayFrameRate.apply(activity, fps)
    }

    /** HLS/DASH mime when URI inference would wrongly choose progressive. */
    private fun mimeForAdaptiveUrl(url: String): String? {
        val lower = url.lowercase()
        val nested = runCatching {
            Uri.parse(url).getQueryParameter("url")?.lowercase().orEmpty()
        }.getOrDefault("")
        val haystack = "$lower $nested"
        return when {
            haystack.contains(".mpd") -> MimeTypes.APPLICATION_MPD
            // SmoothStreaming (Shahid DRM / Azure Media) — Manifest without .ismss.
            haystack.contains(".ism") ||
                (haystack.contains("/manifest") &&
                    (haystack.contains("ism") || haystack.contains("smooth"))) ->
                MimeTypes.APPLICATION_SS
            haystack.contains(".m3u8") ||
                haystack.contains("/hls-proxy") ||
                haystack.contains("strmd.st") ||
                haystack.contains("indianservers.st") ||
                // Highfly / Streamed leaf CDN (Live Sports Stremio): signed
                // `/leaf/{id}/{token}/…` HLS without a `.m3u8` suffix — Exo
                // otherwise picks Progressive → UnrecognizedInputFormat →
                // IPTV watchdog "Reconnecting…" forever.
                haystack.contains("recaps.dev") ||
                haystack.contains("/leaf/") ||
                // VixSrc (and similar embeds): tokenised HLS at /playlist/{id}?token=
                // without a .m3u8 suffix — Exo defaults to progressive otherwise.
                (haystack.contains("/playlist/") && !haystack.contains("webmanifest")) ->
                MimeTypes.APPLICATION_M3U8
            else -> null
        }
    }

    private fun subtitleConfiguration(sub: Map<String, String>): MediaItem.SubtitleConfiguration? {
        val subUrl = sub["url"]?.trim().orEmpty()
        if (subUrl.isEmpty()) return null
        val mime = sub["mime"]?.takeIf { it.isNotBlank() }
            ?: mimeForSubtitleUrl(subUrl)
            ?: return null
        val lang = sub["lang"]?.takeIf { it.isNotBlank() } ?: "und"
        val label = sub["label"]?.takeIf { it.isNotBlank() } ?: lang
        val builder = MediaItem.SubtitleConfiguration.Builder(Uri.parse(subUrl))
            .setMimeType(mime)
            .setLanguage(lang)
            .setLabel(label)
            // Let Dart apply preferred language - do not force-select every track.
            .setSelectionFlags(0)
        // Media3 reports this back as Format.id — Dart selects the exact
        // sideload it picked, not the first track in the same language.
        sub["id"]?.takeIf { it.isNotBlank() }?.let { builder.setId(it) }
        return builder.build()
    }

    private fun mimeForSubtitleUrl(subUrl: String): String? {
        val path = subUrl.lowercase().substringBefore('?').substringBefore('#')
        return when {
            path.endsWith(".vtt") -> MimeTypes.TEXT_VTT
            path.endsWith(".srt") -> MimeTypes.APPLICATION_SUBRIP
            // ASS/SSA needs libass (media_kit) - skip rather than mis-label as VTT.
            path.endsWith(".ass") || path.endsWith(".ssa") -> null
            // Extensionless / unknown: MediaKit downloads as .srt; treat as SubRip.
            else -> MimeTypes.APPLICATION_SUBRIP
        }
    }

    private fun applyLiveTrackCaps(exo: ExoPlayer, options: ExoOpenOptions) {
        val maxHeight = resolveMaxVideoHeight(options)
        val maxBitrate = resolveMaxVideoBitrate(options, maxHeight)
        if (maxHeight <= 0 && maxBitrate <= 0) return
        var params = exo.trackSelectionParameters.buildUpon()
        if (maxHeight > 0) {
            // Width follows 16:9 from height - caps adaptive HLS/DASH variants.
            val maxWidth = (maxHeight * 16) / 9
            params = params.setMaxVideoSize(maxWidth, maxHeight)
        }
        if (maxBitrate > 0) {
            params = params.setMaxVideoBitrate(maxBitrate)
        }
        exo.trackSelectionParameters = params.build()
        Log.i(
            TAG,
            "open live=${options.live} maxHeight=$maxHeight maxBitrate=$maxBitrate sdk=${Build.VERSION.SDK_INT}",
        )
    }

    private fun resolveMaxVideoHeight(options: ExoOpenOptions): Int {
        // Settings opt-in only — never invent a device default cap.
        if (options.maxVideoHeight > 0) return options.maxVideoHeight
        return 0
    }

    private fun resolveMaxVideoBitrate(options: ExoOpenOptions, maxHeight: Int): Int {
        if (options.maxVideoBitrate > 0) return options.maxVideoBitrate
        return 0
    }

    fun play() {
        player?.play()
    }

    fun pause() {
        player?.pause()
    }

    fun seekTo(ms: Long) {
        player?.seekTo(ms)
        emitProgress()
    }

    fun setVolume(volume: Float) {
        player?.volume = volume.coerceIn(0f, 1f)
    }

    fun setRate(rate: Float) {
        player?.setPlaybackSpeed(rate.coerceIn(0.25f, 2.0f))
    }

    fun setResizeMode(mode: String) {
        resizeMode = when (mode) {
            "fill" -> AspectRatioFrameLayout.RESIZE_MODE_FILL
            "zoom" -> AspectRatioFrameLayout.RESIZE_MODE_ZOOM
            else -> AspectRatioFrameLayout.RESIZE_MODE_FIT
        }
        playerView?.resizeMode = resizeMode
        refreshContentFrameLayout()
    }

    /**
     * Re-assert FIT/user mode + content aspect after surface races (issue 129).
     *
     * ATV TextureView cold-open (emulator SurfaceProducer / goldfish) can keep a
     * zoomed matrix until remount — clear transform + re-apply VideoSize aspect
     * before Dart's one-shot PlatformView remount.
     */
    private fun refreshContentFrameLayout() {
        val view = playerView ?: return
        view.post {
            if (playerView !== view) return@post
            applyContentFramePass(view)
            // Second pass after layout — TextureView matrix sometimes sticks
            // until the frame after requestLayout (cold-open zoom).
            view.post {
                if (playerView !== view) return@post
                applyContentFramePass(view)
            }
        }
    }

    private fun applyContentFramePass(view: PlayerView) {
        view.resizeMode = resizeMode
        val videoSize = player?.videoSize
        if (videoSize != null && videoSize.height > 0) {
            val ratio =
                videoSize.width * videoSize.pixelWidthHeightRatio / videoSize.height
            view.findViewById<AspectRatioFrameLayout>(
                androidx.media3.ui.R.id.exo_content_frame,
            )?.setAspectRatio(ratio)
        }
        (view.videoSurfaceView as? TextureView)?.let { texture ->
            texture.setTransform(Matrix())
            texture.requestLayout()
        }
        view.requestLayout()
        view.invalidate()
    }

    fun getTracks(): Map<String, Any?> {
        val p = player ?: return emptyTracks()
        return mapOf(
            "audio" to trackList(p.currentTracks, C.TRACK_TYPE_AUDIO),
            "text" to trackList(p.currentTracks, C.TRACK_TYPE_TEXT),
            "video" to trackList(p.currentTracks, C.TRACK_TYPE_VIDEO),
            "videoAuto" to videoAuto,
            "textOff" to !p.currentTracks.isTypeSelected(C.TRACK_TYPE_TEXT),
            "rate" to p.playbackParameters.speed.toDouble(),
            "playback" to playbackStats(p),
        )
    }

    /**
     * Live / declared codecs + bitrates for Stream stats.
     * Prefer Format.bitrate; fall back to measured media / bandwidth for IPTV
     * progressive TS where Media3 leaves Format.NO_VALUE.
     */
    private fun playbackStats(p: ExoPlayer): Map<String, Any?> {
        val video = p.videoFormat
        val audio = p.audioFormat
        val declaredVideo = positiveBitrate(video?.bitrate)
        val declaredAudio = positiveBitrate(audio?.bitrate)
        val measured = when {
            measuredMediaBitrateBps > 0 -> measuredMediaBitrateBps
            bandwidthEstimateBps > 0 -> bandwidthEstimateBps
            else -> 0
        }
        val bufferedMs = (p.bufferedPosition - p.currentPosition).coerceAtLeast(0L)
        val fps = video?.frameRate?.takeIf { it > 0f && it != Format.NO_VALUE.toFloat() } ?: 0f
        return mapOf(
            "videoCodec" to codecLabel(video?.sampleMimeType),
            "audioCodec" to codecLabel(audio?.sampleMimeType),
            "width" to positiveOrZero(video?.width ?: 0),
            "height" to positiveOrZero(video?.height ?: 0),
            "fps" to fps.toDouble(),
            "videoBitrate" to if (declaredVideo > 0) declaredVideo else measured,
            "audioBitrate" to declaredAudio,
            "bandwidthEstimate" to bandwidthEstimateBps,
            "droppedFrames" to droppedFramesAccum,
            "bufferedMs" to bufferedMs,
        )
    }

    private fun positiveBitrate(raw: Int?): Int {
        if (raw == null || raw == Format.NO_VALUE || raw <= 0) return 0
        return raw
    }

    private fun positiveOrZero(raw: Int): Int =
        if (raw == Format.NO_VALUE || raw < 0) 0 else raw

    private fun codecLabel(mime: String?): String {
        if (mime.isNullOrBlank()) return ""
        return mime.substringAfter('/', mime)
    }

    fun selectTrack(type: String, trackId: String?) {
        val p = player ?: return
        val trackType = when (type) {
            "audio" -> C.TRACK_TYPE_AUDIO
            "text" -> C.TRACK_TYPE_TEXT
            "video" -> C.TRACK_TYPE_VIDEO
            else -> return
        }

        if (type == "video" && (trackId == null || trackId == "auto")) {
            videoAuto = true
            p.trackSelectionParameters = p.trackSelectionParameters
                .buildUpon()
                .clearOverridesOfType(C.TRACK_TYPE_VIDEO)
                .setTrackTypeDisabled(C.TRACK_TYPE_VIDEO, false)
                .build()
            // onTracksChanged emits — do not double-emit (issue 132).
            return
        }

        if (type == "text" && (trackId == null || trackId == "off")) {
            p.trackSelectionParameters = p.trackSelectionParameters
                .buildUpon()
                .clearOverridesOfType(C.TRACK_TYPE_TEXT)
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                .build()
            return
        }

        val parsed = parseTrackId(trackId ?: return) ?: return
        if (parsed.first != trackType) return
        val groups = p.currentTracks.groups
        if (parsed.second < 0 || parsed.second >= groups.size) return
        val group = groups[parsed.second]
        if (group.type != trackType) return
        if (parsed.third < 0 || parsed.third >= group.length) return

        if (type == "video") videoAuto = false

        p.trackSelectionParameters = p.trackSelectionParameters
            .buildUpon()
            .setTrackTypeDisabled(trackType, false)
            .setOverrideForType(
                TrackSelectionOverride(group.mediaTrackGroup, listOf(parsed.third)),
            )
            .build()
    }

    fun stop() {
        // Soft stop — keep the ExoPlayer instance so the next open can soft-reuse
        // without a MediaCodec release on the main thread (ATV ANR).
        stopProgressLoop()
        clearDisplayFrameRate()
        applyKeepScreenOn(false)
        pendingAudioRestore = null
        try {
            player?.stop()
            player?.clearMediaItems()
        } catch (_: Exception) {
        }
        lastUrl = null
    }

    fun dispose() {
        stopInternal(releasePlayer = true)
        releaseSurfaceProducer(clearPlayerSurface = false)
    }

    private fun emptyTracks(): Map<String, Any?> = mapOf(
        "audio" to emptyList<Map<String, Any?>>(),
        "text" to emptyList<Map<String, Any?>>(),
        "video" to emptyList<Map<String, Any?>>(),
        "videoAuto" to true,
        "textOff" to true,
        "rate" to 1.0,
        "playback" to emptyPlaybackStats(),
    )

    private fun emptyPlaybackStats(): Map<String, Any?> = mapOf(
        "videoCodec" to "",
        "audioCodec" to "",
        "width" to 0,
        "height" to 0,
        "fps" to 0.0,
        "videoBitrate" to 0,
        "audioBitrate" to 0,
        "bandwidthEstimate" to 0,
        "droppedFrames" to 0,
        "bufferedMs" to 0L,
    )

    private fun trackList(tracks: Tracks, type: Int): List<Map<String, Any?>> {
        // Adaptive ABR marks every candidate in the group selected. For Auto
        // video, only the track matching the currently playing format gets
        // the checkmark (quality menu + IPTV stats).
        val playingVideo =
            if (type == C.TRACK_TYPE_VIDEO && videoAuto) player?.videoFormat else null
        val selectedVideoIndex =
            if (playingVideo != null) indexOfBestVideoMatch(tracks, playingVideo) else -1

        val out = ArrayList<Map<String, Any?>>()
        var videoIndex = 0
        for (gi in 0 until tracks.groups.size) {
            val group = tracks.groups[gi]
            if (group.type != type) continue
            for (ti in 0 until group.length) {
                // HLS subtitle groups often report unsupported until a text
                // track is selected. Keep them in the menu anyway.
                if (!group.isTrackSupported(ti) && type != C.TRACK_TYPE_TEXT) {
                    continue
                }
                val format = group.getTrackFormat(ti)
                val id = "$type:$gi:$ti"
                val label = when (type) {
                    C.TRACK_TYPE_VIDEO -> {
                        val h = format.height
                        val bitrate = format.bitrate
                        when {
                            h > 0 -> "${h}p"
                            bitrate > 0 -> "${bitrate / 1000} kbps"
                            else -> "Track ${out.size + 1}"
                        }
                    }
                    else -> {
                        val lang = format.language
                        val label = format.label
                        val mime = format.sampleMimeType.orEmpty()
                        when {
                            !label.isNullOrBlank() -> label
                            !lang.isNullOrBlank() -> lang
                            // Anonymous CEA often paints nothing on VOD HLS —
                            // label clearly so Dart auto-select can skip it.
                            mime.contains("cea-608", ignoreCase = true) ||
                                mime.contains("cea-708", ignoreCase = true) ->
                                "CC ${out.size + 1}"
                            else -> "Track ${out.size + 1}"
                        }
                    }
                }
                val selected = when {
                    type == C.TRACK_TYPE_VIDEO && videoAuto ->
                        videoIndex == selectedVideoIndex
                    else -> group.isTrackSelected(ti)
                }
                if (type == C.TRACK_TYPE_VIDEO) videoIndex++
                val declared = positiveBitrate(format.bitrate)
                val bitrate = when {
                    declared > 0 -> declared
                    // Progressive IPTV often leaves ladder Format.NO_VALUE —
                    // surface the playing format / measured rate on the check.
                    type == C.TRACK_TYPE_VIDEO && selected ->
                        positiveBitrate(playingVideo?.bitrate).takeIf { it > 0 }
                            ?: measuredMediaBitrateBps.takeIf { it > 0 }
                            ?: bandwidthEstimateBps
                    type == C.TRACK_TYPE_AUDIO && selected ->
                        positiveBitrate(player?.audioFormat?.bitrate)
                    else -> 0
                }
                out.add(
                    mapOf(
                        "id" to id,
                        "label" to label,
                        "language" to (format.language ?: ""),
                        "selected" to selected,
                        "height" to positiveOrZero(format.height),
                        "bitrate" to bitrate,
                        "mimeType" to (format.sampleMimeType ?: ""),
                        "formatId" to (format.id ?: ""),
                    ),
                )
            }
        }
        return out
    }

    /** Best match to [playing] among supported video tracks; -1 if none score. */
    private fun indexOfBestVideoMatch(tracks: Tracks, playing: Format): Int {
        var bestIndex = -1
        var bestScore = 0
        var index = 0
        for (gi in 0 until tracks.groups.size) {
            val group = tracks.groups[gi]
            if (group.type != C.TRACK_TYPE_VIDEO) continue
            for (ti in 0 until group.length) {
                if (!group.isTrackSupported(ti)) continue
                val score = videoFormatMatchScore(group.getTrackFormat(ti), playing)
                if (score > bestScore) {
                    bestScore = score
                    bestIndex = index
                }
                index++
            }
        }
        return bestIndex
    }

    private fun videoFormatMatchScore(candidate: Format, playing: Format): Int {
        var score = 0
        if (candidate.height > 0 && playing.height > 0 && candidate.height == playing.height) {
            score += 100
        }
        if (candidate.width > 0 && playing.width > 0 && candidate.width == playing.width) {
            score += 10
        }
        if (candidate.bitrate > 0 && playing.bitrate > 0) {
            if (candidate.bitrate == playing.bitrate) {
                score += 50
            } else {
                // Prefer closer bitrate when several variants share a height.
                val delta = kotlin.math.abs(candidate.bitrate - playing.bitrate)
                val proximity = (40 - (delta / 50_000).coerceAtMost(40)).toInt()
                if (proximity > 0) score += proximity
            }
        }
        return score
    }

    private fun parseTrackId(id: String): Triple<Int, Int, Int>? {
        val parts = id.split(':')
        if (parts.size != 3) return null
        val type = parts[0].toIntOrNull() ?: return null
        val group = parts[1].toIntOrNull() ?: return null
        val track = parts[2].toIntOrNull() ?: return null
        return Triple(type, group, track)
    }

    private fun emitTracks() {
        emit(mapOf("type" to "tracksChanged") + getTracks())
    }

    private fun stopInternal(releasePlayer: Boolean) {
        stopProgressLoop()
        clearDisplayFrameRate()
        applyKeepScreenOn(false)
        player?.removeListener(listener)
        player?.removeAnalyticsListener(frameHealthListener)
        playerView?.player = null
        if (surfaceProducer != null) {
            try {
                player?.setVideoSurface(null)
            } catch (_: Exception) {
            }
            needsSurface = true
        }
        if (releasePlayer) {
            player?.release()
            player = null
            lastUrl = null
            lastOptions = ExoOpenOptions()
            lastHeaders = emptyMap()
            lastCached = false
        }
        pendingAudioRestore = null
        videoAuto = true
        liveSpeedDisabledForUhd = null
        resetPlaybackStats()
    }


    /**
     * Android TV Ambient Mode starts after ~10m with no user input unless the
     * foreground window holds [FLAG_KEEP_SCREEN_ON]. MediaKit's Video widget
     * re-acquires wakelock on every playing=true; Exo only had a one-shot Dart
     * enable — and PlayerView keepScreenOn inside a PlatformView does not always
     * propagate. Tie the Activity flag to playWhenReady (issue 201).
     */
    private fun syncKeepScreenOn() {
        val p = player
        val keep = p != null &&
            p.playWhenReady &&
            p.playbackState != Player.STATE_IDLE &&
            p.playbackState != Player.STATE_ENDED
        applyKeepScreenOn(keep)
    }

    private fun applyKeepScreenOn(keep: Boolean) {
        val activity = activityProvider() ?: return
        val apply = {
            activity.window?.let { window ->
                if (keep) {
                    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                } else {
                    window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                }
            }
            playerView?.keepScreenOn = keep
        }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            apply()
        } else {
            activity.runOnUiThread(apply)
        }
    }

    private fun clearDisplayFrameRate() {
        if (!frameRateApplied) return
        frameRateApplied = false
        activityProvider()?.let { ForjaDisplayFrameRate.clear(it) }
    }

    private fun startProgressLoop() {
        stopProgressLoop()
        val runnable = object : Runnable {
            override fun run() {
                emitProgress()
                mainHandler.postDelayed(this, 500)
            }
        }
        progressRunnable = runnable
        mainHandler.post(runnable)
    }

    private fun stopProgressLoop() {
        progressRunnable?.let { mainHandler.removeCallbacks(it) }
        progressRunnable = null
    }

    private fun emitProgress() {
        val p = player ?: return
        // Live / DVR: Player.duration is often TIME_UNSET; contentDuration or a
        // seekable timeline window still carries a scrubbable length for VOD-like
        // IPTV movies mis-tagged live, and for catch-up windows.
        var durationMs = p.duration
        if (durationMs <= 0) {
            val content = p.contentDuration
            if (content > 0) durationMs = content
        }
        if (durationMs <= 0 && !p.currentTimeline.isEmpty) {
            val window = Timeline.Window()
            p.currentTimeline.getWindow(p.currentMediaItemIndex, window)
            if (window.durationMs > 0) durationMs = window.durationMs
        }
        if (durationMs <= 0) durationMs = 0L
        emit(
            mapOf(
                "type" to "progress",
                "position" to p.currentPosition,
                "duration" to durationMs,
                "buffered" to p.bufferedPosition,
            ),
        )
    }

    private fun emit(payload: Map<String, Any?>) {
        val out = payload.toMutableMap()
        out["viewId"] = viewId
        emitEvent(out)
    }
}

class ForjaExoPlayerPlugin : MethodChannel.MethodCallHandler, EventChannel.StreamHandler {
    private var methodChannel: MethodChannel? = null
    private var eventChannel: EventChannel? = null
    private var appContext: Context? = null
    private var textureRegistry: TextureRegistry? = null
    /** Weak: the display frame-rate switch needs a window, not the app context. */
    private var activityRef: WeakReference<Activity>? = null
    private val hosts = ConcurrentHashMap<Int, ExoPlayerHost>()
    private var eventSink: EventChannel.EventSink? = null

    fun bindEngine(
        context: Context,
        messenger: io.flutter.plugin.common.BinaryMessenger,
        registry: io.flutter.plugin.platform.PlatformViewRegistry,
        textures: TextureRegistry,
    ) {
        appContext = context.applicationContext
        textureRegistry = textures
        (context as? Activity)?.let { activityRef = WeakReference(it) }
        ForjaExoMediaCache.warm(context.applicationContext)
        methodChannel = MethodChannel(messenger, CHANNEL)
        methodChannel?.setMethodCallHandler(this)
        eventChannel = EventChannel(messenger, EVENT_CHANNEL)
        eventChannel?.setStreamHandler(this)
        // PlatformView factory kept for legacy / debug; Dart Exo mounts use
        // SurfaceProducer + Texture (issue 479).
        registry.registerViewFactory(VIEW_TYPE, ExoPlayerViewFactory(this))
    }

    internal fun hostFor(viewId: Int): ExoPlayerHost {
        val ctx = appContext ?: throw IllegalStateException("ExoPlayer plugin not initialized")
        return hosts.getOrPut(viewId) {
            ExoPlayerHost(
                ctx,
                viewId,
                { activityRef?.get()?.takeUnless { it.isFinishing } },
            ) { event -> eventSink?.success(event) }
        }
    }

    internal fun releaseHost(viewId: Int) {
        hosts.remove(viewId)?.dispose()
    }

    /** Detach a surface only - host/player live until Dart calls [dispose]. */
    internal fun detachHostView(viewId: Int, view: PlayerView) {
        hosts[viewId]?.detachView(view)
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "isTelevision" -> {
                val ctx = appContext
                if (ctx == null) {
                    result.success(false)
                    return
                }
                result.success(isTelevisionContext(ctx))
            }
            // Allocate Flutter SurfaceProducer for Exo video (issue 479).
            // Returns textureId for Dart Texture(...). Call before open.
            "create" -> {
                val viewId = call.argument<Int>("viewId")
                    ?: return result.error("ARG", "viewId required", null)
                val textures = textureRegistry
                    ?: return result.error("STATE", "texture registry missing", null)
                val host = hostFor(viewId)
                val producer = textures.createSurfaceProducer()
                host.attachSurfaceProducer(producer)
                Log.i(TAG, "create viewId=$viewId textureId=${producer.id()}")
                result.success(producer.id().toInt())
            }
            "open" -> {
                val viewId = call.argument<Int>("viewId") ?: return result.error("ARG", "viewId required", null)
                val url = call.argument<String>("url") ?: return result.error("ARG", "url required", null)
                val headers = call.argument<Map<String, String>>("headers") ?: emptyMap()
                val startMs = call.argument<Number>("startMs")?.toLong() ?: 0L
                @Suppress("UNCHECKED_CAST")
                val subtitles = call.argument<List<Map<String, String>>>("subtitles") ?: emptyList()
                @Suppress("UNCHECKED_CAST")
                val drmRaw = call.argument<Map<String, Any?>>("drm")
                val drm = drmRaw?.let { raw ->
                    val licenseUrl = (raw["licenseUrl"] as? String)?.trim().orEmpty()
                    if (licenseUrl.isEmpty()) return@let null
                    @Suppress("UNCHECKED_CAST")
                    val licHeaders = (raw["licenseHeaders"] as? Map<String, String>)
                        ?: emptyMap()
                    ExoDrmOptions(
                        scheme = (raw["scheme"] as? String)?.trim().orEmpty().ifEmpty { "widevine" },
                        licenseUrl = licenseUrl,
                        licenseHeaders = licHeaders,
                    )
                }
                val options = ExoOpenOptions(
                    live = call.argument<Boolean>("live") == true,
                    maxVideoHeight = call.argument<Number>("maxVideoHeight")?.toInt() ?: 0,
                    maxVideoBitrate = call.argument<Number>("maxVideoBitrate")?.toInt() ?: 0,
                    drm = drm,
                )
                hostFor(viewId).open(url, headers, startMs, subtitles, options)
                result.success(null)
            }
            "play" -> {
                val viewId = call.argument<Int>("viewId")!!
                hostFor(viewId).play()
                result.success(null)
            }
            "pause" -> {
                val viewId = call.argument<Int>("viewId")!!
                hostFor(viewId).pause()
                result.success(null)
            }
            "seekTo" -> {
                val viewId = call.argument<Int>("viewId")!!
                val ms = call.argument<Number>("positionMs")?.toLong() ?: 0L
                hostFor(viewId).seekTo(ms)
                result.success(null)
            }
            "setVolume" -> {
                val viewId = call.argument<Int>("viewId")!!
                val volume = call.argument<Number>("volume")?.toFloat() ?: 1f
                hostFor(viewId).setVolume(volume)
                result.success(null)
            }
            "setRate" -> {
                val viewId = call.argument<Int>("viewId")!!
                val rate = call.argument<Number>("rate")?.toFloat() ?: 1f
                hostFor(viewId).setRate(rate)
                result.success(null)
            }
            "setResizeMode" -> {
                val viewId = call.argument<Int>("viewId")!!
                val mode = call.argument<String>("mode") ?: "fit"
                hostFor(viewId).setResizeMode(mode)
                result.success(null)
            }
            "getTracks" -> {
                val viewId = call.argument<Int>("viewId")!!
                result.success(hostFor(viewId).getTracks())
            }
            "selectTrack" -> {
                val viewId = call.argument<Int>("viewId")!!
                val type = call.argument<String>("type") ?: return result.error("ARG", "type required", null)
                val trackId = call.argument<String>("trackId")
                hostFor(viewId).selectTrack(type, trackId)
                result.success(null)
            }
            "setSubtitles" -> {
                val viewId = call.argument<Int>("viewId")
                    ?: return result.error("ARG", "viewId required", null)
                @Suppress("UNCHECKED_CAST")
                val subtitles = call.argument<List<Map<String, String>>>("subtitles") ?: emptyList()
                result.success(hostFor(viewId).setSubtitles(subtitles))
            }
            "setSubtitleStyle" -> {
                val viewId = call.argument<Int>("viewId")
                    ?: return result.error("ARG", "viewId required", null)
                hostFor(viewId).setSubtitleStyle(
                    sizeSp = call.argument<Number>("sizeSp")?.toFloat() ?: 24f,
                    textColorArgb = call.argument<Number>("textColorArgb")?.toInt()
                        ?: Color.WHITE,
                    backgroundOpacity = call.argument<Number>("backgroundOpacity")?.toFloat()
                        ?: 0f,
                    bottomPaddingPx = call.argument<Number>("bottomPaddingPx")?.toFloat()
                        ?: 0f,
                    bold = call.argument<Boolean>("bold") == true,
                    font = call.argument<String>("font") ?: "Default",
                )
                result.success(null)
            }
            "stop" -> {
                val viewId = call.argument<Int>("viewId")!!
                hostFor(viewId).stop()
                result.success(null)
            }
            "dispose" -> {
                val viewId = call.argument<Int>("viewId")!!
                releaseHost(viewId)
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
        eventSink = events
    }

    override fun onCancel(arguments: Any?) {
        eventSink = null
    }

    companion object {
        const val CHANNEL = "com.forjahq.app/exoplayer"
        const val EVENT_CHANNEL = "com.forjahq.app/exoplayer_events"
        const val VIEW_TYPE = "forja-exoplayer"
    }
}

class ExoPlayerViewFactory(private val plugin: ForjaExoPlayerPlugin) :
    io.flutter.plugin.platform.PlatformViewFactory(io.flutter.plugin.common.StandardMessageCodec.INSTANCE) {
    override fun create(context: Context, viewId: Int, args: Any?): io.flutter.plugin.platform.PlatformView {
        val map = args as? Map<*, *>
        val hostId = (map?.get("viewId") as? Number)?.toInt() ?: viewId
        val requested = (map?.get("surfaceType") as? String)?.lowercase() ?: "texture"
        // Goldfish/ranchu: SurfaceView MediaCodec often fails setOutputSurface
        // (BAD_INDEX) → audio-only + black hole covering Flutter chrome.
        val surfaceType =
            if (PlatformUtils.isLikelyEmulator()) "texture" else requested
        if (surfaceType != requested) {
            Log.i(
                "ForjaExo",
                "emulator: forcing texture_view (requested=$requested)",
            )
        }
        return ExoPlayerPlatformView(context, hostId, plugin, surfaceType)
    }
}

class ExoPlayerPlatformView(
    context: Context,
    private val hostId: Int,
    private val plugin: ForjaExoPlayerPlugin,
    surfaceType: String,
) : io.flutter.plugin.platform.PlatformView {
    // Phone: texture_view (TLHC-safe). ATV: surface_view + Dart hybrid composition
    // for accurate frame timing / full display resolution (TextureView felt low-FPS).
    private val playerView: PlayerView = LayoutInflater.from(context)
        .inflate(
            if (surfaceType == "surface") {
                R.layout.forja_exo_player_view_surface
            } else {
                R.layout.forja_exo_player_view
            },
            null,
        ) as PlayerView

    init {
        // Leanback D-pad must stay in Flutter chrome — PlayerView/SurfaceView
        // otherwise steals focus and remote keys do nothing (IPTV + VOD Exo).
        playerView.isFocusable = false
        playerView.isFocusableInTouchMode = false
        playerView.descendantFocusability = android.view.ViewGroup.FOCUS_BLOCK_DESCENDANTS
        playerView.clearFocus()
        // Children (SurfaceView) can still accept focus on some API levels.
        for (i in 0 until playerView.childCount) {
            val child = playerView.getChildAt(i)
            child.isFocusable = false
            child.isFocusableInTouchMode = false
            child.clearFocus()
        }
        // Letterbox (FIT) — never inherit ZOOM/FILL from a remounted view.
        playerView.resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
        // Media3 opt-in: SurfaceView inside Flutter hybrid composition / AndroidView
        // otherwise paints zoomed/cropped on API 34+ (androidx/media#1237). ATV
        // uses SurfaceView; phone TextureView does not need this.
        if (surfaceType == "surface") {
            playerView.setEnableComposeSurfaceSyncWorkaround(true)
        }
        plugin.hostFor(hostId).attachView(playerView)
    }

    override fun getView(): View = playerView

    override fun dispose() {
        // Do not releaseHost here - Flutter remounts VirtualDisplay AndroidViews
        // (common on ATV) and that would kill playback mid-stream.
        plugin.detachHostView(hostId, playerView)
    }
}
