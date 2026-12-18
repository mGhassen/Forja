import 'dart:async';

import 'package:flutter/material.dart';
import 'package:forja/shared/player/controls/menus/hls_instream_audio.dart';
import 'package:forja/shared/player/controls/menus/player_popup_panel.dart';
import 'package:forja/shared/player/screens/utils.dart';
import 'package:media_kit/media_kit.dart';

class PlayerAudioMenu {
  static Future<void> show(
    BuildContext context, {
    required Player player,
    FutureOr<void> Function(AudioTrack track)? onTrackSelected,
    String? playUrl,
    Map<String, String>? headers,
    BuildContext? anchorContext,
    Alignment alignment = Alignment.bottomLeft,
    EdgeInsets margin = const EdgeInsets.only(left: 16, bottom: 88),
  }) async {
    final tracks = await hlsLabeledAudioTracks(
      player.state.tracks.audio
          .where((t) => t.id != 'no' && t.id != 'auto')
          .toList(),
      playUrl: playUrl,
      headers: headers,
    );
    final current = player.state.track.audio;
    final active = await resolveActiveAudioTrack(player);
    final selectedId = active?.id ?? current.id;

    if (!context.mounted) return;

    await PlayerPopupPanel.show(
      context: context,
      title: 'Audio',
      leadingIcon: Icons.audiotrack_rounded,
      alignment: alignment,
      margin: margin,
      anchorContext: anchorContext,
      child: tracks.isEmpty
          ? const Padding(
              padding: EdgeInsets.fromLTRB(12, 12, 12, 14),
              child: Text(
                'No audio tracks found',
                style: TextStyle(color: PlayerPopupTokens.muted),
              ),
            )
          : ListView(
              shrinkWrap: true,
              padding: const EdgeInsets.fromLTRB(12, 12, 12, 14),
              children: [
                for (var i = 0; i < tracks.length; i++)
                  _tile(
                    track: tracks[i],
                    index: i + 1,
                    selected: tracks[i].id == selectedId,
                    onTrackSelected: onTrackSelected,
                    player: player,
                  ),
              ],
            ),
    );
  }

  static Widget _tile({
    required AudioTrack track,
    required int index,
    required bool selected,
    required FutureOr<void> Function(AudioTrack track)? onTrackSelected,
    required Player player,
  }) {
    final label = formatPlayerTrackLabel(
      id: track.id,
      title: track.title,
      language: track.language,
      index: index,
    );
    return PlayerPopupListTile(
      label: label,
      subtitle: formatPlayerAudioFormatSubtitle(
        languageLabel: label,
        title: track.title,
        language: track.language,
        codec: track.codec,
        channels: track.channels,
        channelscount: track.channelscount,
        samplerate: track.samplerate,
        bitrate: track.bitrate,
      ),
      selected: selected,
      onTap: () async {
        PlayerPopupPanel.dismiss();
        if (!selected) {
          // Await prefs write before select so a fast Next Episode sees it.
          await onTrackSelected?.call(track);
          await selectPlayerAudioTrack(player, track);
        }
      },
    );
  }
}
