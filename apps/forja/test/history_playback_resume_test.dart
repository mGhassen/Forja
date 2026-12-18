import 'package:flutter_test/flutter_test.dart';
import 'package:forja/shared/playback/open/history_playback_resume.dart';

void main() {
  group('historyResumeAutoPlay', () {
    test('up_next and simkl_import auto-play (re-resolve)', () {
      expect(historyResumeAutoPlay('up_next'), isTrue);
      expect(historyResumeAutoPlay('simkl_import'), isTrue);
    });

    test('saved stream methods auto-play', () {
      expect(historyResumeAutoPlay('torrent'), isTrue);
      expect(historyResumeAutoPlay('stream'), isTrue);
      expect(historyResumeAutoPlay('amri'), isTrue);
      expect(historyResumeAutoPlay('stremio_direct'), isTrue);
    });

    test('trakt_import opens details without auto-play', () {
      expect(historyResumeAutoPlay('trakt_import'), isFalse);
    });

    test('unknown method does not auto-play', () {
      expect(historyResumeAutoPlay(null), isFalse);
      expect(historyResumeAutoPlay(''), isFalse);
      expect(historyResumeAutoPlay('weird'), isFalse);
    });
  });

  group('movieFromWatchHistory', () {
    test('coerces JSON num tmdbId and infers tv from season', () {
      final movie = movieFromWatchHistory({
        'tmdbId': 1399.0,
        'title': 'Game of Thrones',
        'posterPath': '/p.jpg',
        'backdropPath': '/b.jpg',
        'season': 1.0,
        'episode': 2.0,
        'imdbId': 'tt0944947',
      });
      expect(movie.id, 1399);
      expect(movie.mediaType, 'tv');
      expect(movie.imdbId, 'tt0944947');
    });
  });
}
