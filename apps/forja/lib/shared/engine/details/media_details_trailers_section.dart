import 'package:flutter/material.dart';
import 'package:forja/shared/player/platform/youtube_stream_service.dart';
import 'package:forja/shell/focus/shell_focusable_tap.dart';
import 'package:forja/shell/tv/shell_tv_focus.dart';
import 'package:forja/shell/tv/tv_focus_graph.dart';
import 'package:forja/shell/routing/app_router.dart';
import 'package:forja_foundation/tokens/forja_details_tokens.dart';
import 'package:forja_foundation/widgets/chrome/shell_paint_scope.dart';
import 'package:forja_foundation/widgets/details/trailers_section.dart';
import 'package:rust/rust.dart';

/// Host wire — trailer player open around foundation trailers paint.
///
/// Does not resolve YouTube streams on mount (issue 535). Open resolves on tap.
class MediaDetailsTrailersSection extends StatefulWidget {
  const MediaDetailsTrailersSection({
    super.key,
    required this.trailers,
    this.movie,
    this.languageCode,
    this.outdentHorizontal = 0,
    this.tvTabId,
    this.tvRowId,
    this.tvRowOrder = 0,
    this.tvFocusUp,
  });

  final List<MediaTrailer> trailers;
  final Movie? movie;
  final String? languageCode;
  final double outdentHorizontal;
  final String? tvTabId;
  final String? tvRowId;
  final int tvRowOrder;
  final VoidCallback? tvFocusUp;

  @override
  State<MediaDetailsTrailersSection> createState() =>
      _MediaDetailsTrailersSectionState();
}

class _MediaDetailsTrailersSectionState
    extends State<MediaDetailsTrailersSection> {
  @override
  void initState() {
    super.initState();
    YoutubeStreamService.geoblockEpoch.addListener(_onGeoblockEpoch);
  }

  @override
  void dispose() {
    YoutubeStreamService.geoblockEpoch.removeListener(_onGeoblockEpoch);
    super.dispose();
  }

  void _onGeoblockEpoch() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final trailers = widget.trailers;
    if (trailers.isEmpty) return const SizedBox.shrink();

    final tabId = widget.tvTabId ?? ShellTvFocus.currentNavTabId;
    final rowId = widget.tvRowId ?? 'trailers';
    final items = [
      for (final t in trailers)
        DetailsTrailerItem(
          key: t.key,
          name: t.name,
          thumbnailUrl: t.youtubeThumbnail,
          official: t.official,
          geoblocked: YoutubeStreamService.isGeoblocked(t.key),
        ),
    ];

    final paint = DetailsTrailersSection(
      trailers: items,
      outdentHorizontal: widget.outdentHorizontal,
      onTap: (index) {
        AppRouter.openTrailerPlayer(
          context,
          trailers: trailers,
          initialIndex: index,
          movie: widget.movie,
          languageCode: widget.languageCode,
        );
      },
      itemBuilder: (context, {required index, required child}) {
        return shellFocusableTap(
          context: context,
          onTap: () {
            AppRouter.openTrailerPlayer(
              context,
              trailers: trailers,
              initialIndex: index,
              movie: widget.movie,
              languageCode: widget.languageCode,
            );
          },
          borderRadius: 10,
          showFocusBorder: true,
          focusBleedWidth: ShellPaintScope.usesTvDensityOf(context)
              ? DetailsTokens.trailerCardWidthTv
              : DetailsTokens.trailerCardWidth,
          listIndex: index,
          tvTabId: tabId,
          tvRowId: widget.tvRowId != null ? rowId : null,
          tvItemIndex: index,
          child: child,
        );
      },
    );

    if (tabId == null || widget.tvRowId == null) return paint;

    return TvKitRow(
      tabId: tabId,
      rowId: rowId,
      sortOrder: widget.tvRowOrder,
      itemCount: trailers.length,
      onFocusUp: widget.tvFocusUp,
      child: paint,
    );
  }
}
