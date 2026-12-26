import 'package:baribiz_mobile/core/services/ai_api.dart';
import 'package:baribiz_mobile/core/utils/formatters.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('negative stock formatting', () {
    test('formatStockPacks shows Minus for negative values', () {
      expect(formatStockPacks(-3, 1), 'Minus: -3 dona');
      expect(formatStockPacks(-3, 6), 'Minus: -3 dona');
      expect(formatStockPacks(-14, 12), 'Minus: -14 dona');
    });

    test('non-negative values keep blok + dona', () {
      expect(formatStockPacks(0, 6), '0 dona');
      expect(formatStockPacks(38, 6), '6 blok + 2 dona');
      expect(formatStockPacks(12, 6), '2 blok');
      expect(formatStockPacks(5, 12), '5 dona');
    });

    test('formatMeasuredStock marks negative measured stock', () {
      expect(formatMeasuredStock(-1500, 'kg'), 'Minus: -1,5 kg');
      expect(formatMeasuredStock(12500, 'kg'), '12,5 kg');
      expect(formatMeasured(-1250, 'metr'), '-1,25 metr');
    });
  });

  group('aiServerErrorMessage', () {
    test('maps the documented server codes', () {
      expect(
        aiServerErrorMessage(402, '{"error":"ai_balance_empty"}'),
        aiErrorMessage(AiError.balanceEmpty),
      );
      expect(
        aiServerErrorMessage(502, '{"error":"ai_key_invalid"}'),
        aiErrorMessage(AiError.keyInvalid),
      );
      expect(
        aiServerErrorMessage(429, '{"error":"ai_rate_limited"}'),
        aiErrorMessage(AiError.rateLimited),
      );
      expect(
        aiServerErrorMessage(504, '{"error":"ai_timeout"}'),
        aiErrorMessage(AiError.timeout),
      );
    });

    test('402 without a known code is still the empty balance', () {
      expect(
        aiServerErrorMessage(402, 'oops'),
        aiErrorMessage(AiError.balanceEmpty),
      );
    });

    test('unknown code or broken body gives null', () {
      expect(aiServerErrorMessage(500, '{"error":"other"}'), isNull);
      expect(aiServerErrorMessage(500, 'not json'), isNull);
    });

    test('rate limit message includes retry seconds', () {
      expect(
        aiServerErrorMessage(
          429,
          '{"error":"ai_rate_limited"}',
          retryAfterSec: 7,
        ),
        contains('7 soniya'),
      );
    });
  });
}
