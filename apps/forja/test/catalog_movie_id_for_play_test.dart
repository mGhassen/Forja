import 'package:flutter_test/flutter_test.dart';
import 'package:forja/shared/engine/runtime/open/meta_movie.dart';
import 'package:forja/shared/playback/play_resolve.dart';
import 'package:forja_foundation/protocol/protocol.dart';

void main() {
  group('catalogMovieIdForPlay', () {
    test('prefers enrich ids.tmdb over hub open.id', () {
      final meta = MetaItem.fromJson({
        'id': 'kisskh:13422',
        'type': 'drama',
        'name': 'Test Drama',
        'ids': {'kisskh': '13422', 'tmdb': '999001'},
        'open': {
          'surface': 'drama',
          'id': '13422',
          'extract': {
            'resolveType': 'drama',
            'panelCategory': 'drama',
            'ctx': {'kisskhId': 13422},
          },
        },
      });
      expect(catalogMovieIdForPlay(meta), 999001);
      expect(catalogPlayContextFromMeta(meta: meta).movie.id, 999001);
      expect(meta.open?.idInt, 13422);
    });

    test('falls back to open.id when ids.tmdb missing', () {
      final meta = MetaItem.fromJson({
        'id': 'kisskh:13422',
        'type': 'drama',
        'name': 'Test Drama',
        'ids': {'kisskh': '13422'},
        'open': {
          'surface': 'drama',
          'id': '13422',
          'extract': {
            'resolveType': 'drama',
            'panelCategory': 'drama',
            'ctx': {'kisskhId': 13422},
          },
        },
      });
      expect(catalogMovieIdForPlay(meta), 13422);
    });

    test('home tmdb open.id still works without ids map', () {
      final meta = MetaItem.fromJson({
        'id': 'tmdb:tv:1396',
        'type': 'tv',
        'name': 'Breaking Bad',
        'open': {'surface': 'tmdb', 'id': '1396', 'mediaType': 'tv'},
      });
      expect(catalogMovieIdForPlay(meta), 1396);
      expect(metaItemToMovie(meta)?.id, 1396);
    });

    test('hub play context keeps enriched title logo for player hero', () {
      final meta = MetaItem.fromJson({
        'id': 'test-hub:1',
        'type': 'series',
        'name': 'Test Series',
        'logo': 'https://tmdb.forjahq.xyz/t/p/w500/title-logo.png',
        'background': 'https://cdn.example/backdrop.jpg',
        'videos': [
          {'id': '1', 'episode': 1, 'title': 'Episode 1'},
          {'id': '2', 'episode': 2, 'title': 'Episode 2'},
        ],
      });
      final ctx = catalogPlayContextFromMeta(meta: meta);
      expect(
        ctx.movie.logoPath,
        'https://tmdb.forjahq.xyz/t/p/w500/title-logo.png',
      );
      expect(
        metaItemToMovie(meta)?.logoPath,
        'https://tmdb.forjahq.xyz/t/p/w500/title-logo.png',
      );
    });

    test('hub play context keeps enriched episode stills for player panel', () {
      final meta = MetaItem.fromJson({
        'id': 'test-hub:1',
        'type': 'drama',
        'name': 'Test Series',
        'background': 'https://cdn.example/backdrop.jpg',
        'videos': [
          {
            'id': '1',
            'episode': 1,
            'title': 'Episode 1',
            'thumbnail': 'https://image.tmdb.org/t/p/w300/still1.jpg',
          },
          {
            'id': '2',
            'episode': 2,
            'title': 'Pilot Part Two',
            'thumbnail': '/still2.jpg',
          },
        ],
      });
      final ctx = catalogPlayContextFromMeta(meta: meta);
      expect(ctx.kitEpisodes, isNotNull);
      expect(ctx.kitEpisodes!.length, 2);
      expect(
        ctx.kitEpisodes![0].thumbnailUrl,
        'https://tmdb.forjahq.xyz/t/p/w300/still1.jpg',
      );
      expect(ctx.kitEpisodes![1].thumbnailUrl, contains('still2.jpg'));
    });

    test('TMDB episode video id does not pin selectedPluginIds', () {
      final meta = MetaItem.fromJson({
        'id': 'tmdb:tv:215704',
        'type': 'tv',
        'name': 'The Gentlemen',
        'open': {'surface': 'tmdb', 'id': '215704', 'mediaType': 'tv'},
        'videos': [
          {
            'id': '215704:S1E1',
            'episode': 1,
            'season': 1,
            'title': 'Episode 1',
          },
        ],
      });
      final ep = meta.videos.first;
      final ctx = catalogPlayContextFromMeta(
        meta: meta,
        episode: ep,
        season: 1,
        episodeNumber: 1,
      );
      expect(ctx.selectedPluginIds, isNull);
    });

    test('hub continue resume keeps season when only episodeNumber is set', () {
      final meta = MetaItem.fromJson({
        'id': 'tmdb:tv:1',
        'type': 'series',
        'name': 'Multi-season',
        'open': {
          'surface': 'tmdb',
          'id': '1',
          'extras': {'mediaType': 'tv'},
        },
      });
      final ctx = catalogPlayContextFromMeta(
        meta: meta,
        episodeNumber: 4,
        season: 3,
      );
      expect(ctx.season, 3);
      expect(ctx.episode, 4);
    });

    test('provider-scoped episode video id pins selectedPluginIds', () {
      final meta = MetaItem.fromJson({
        'id': 'larozaa:ser1',
        'type': 'series',
        'name': 'Test Arabic',
        'open': {'surface': 'arabic', 'id': 'ser1', 'source': 'larozaa'},
        'videos': [
          {
            'id': 'larozaa:999',
            'episode': 1,
            'season': 1,
            'title': 'Episode 1',
          },
        ],
      });
      final ep = meta.videos.first;
      final ctx = catalogPlayContextFromMeta(
        meta: meta,
        episode: ep,
        season: 1,
        episodeNumber: 1,
      );
      expect(ctx.selectedPluginIds, {'larozaa'});
    });
  });
}
