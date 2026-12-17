import 'package:flutter_test/flutter_test.dart';
import 'package:forja/shared/player/platform/youtube_stream_service.dart';

void main() {
  test('isGeoblockedError detects country restriction messages', () {
    expect(
      YoutubeStreamService.isGeoblockedError(
        "Video 'uaDeobqouGQ' is unplayable.\n"
        'Reason: The uploader has not made this video available in your country',
      ),
      isTrue,
    );
    expect(
      YoutubeStreamService.isGeoblockedError('Video is geo-restricted'),
      isTrue,
    );
    expect(
      YoutubeStreamService.isGeoblockedError('Sign in to confirm your age'),
      isFalse,
    );
  });

  test('takePrefetchIds caps at defaultPrefetchLimit', () {
    expect(YoutubeStreamService.defaultPrefetchLimit, 1);
    expect(YoutubeStreamService.maxConcurrentResolves, 1);
    expect(YoutubeStreamService.takePrefetchIds(['a', '', 'b', 'c']), ['a']);
    expect(YoutubeStreamService.takePrefetchIds(['a', 'b', 'c'], limit: 2), [
      'a',
      'b',
    ]);
    expect(YoutubeStreamService.takePrefetchIds(['', ''], limit: 3), isEmpty);
  });
}
