import 'dart:convert';
import 'dart:typed_data';

import 'package:baribiz_mobile/core/services/ai_api.dart';
import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/models/product.dart';
import 'package:baribiz_mobile/models/receipt_draft.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

Product _p(
  String id, {
  bool weighed = false,
  int pack = 1,
  int stock = 0,
  int cost = 1000,
}) => Product(
  id: id,
  name: 'Tovar $id',
  barcode: 'bc-$id',
  category: 'x',
  packQty: pack,
  stockQty: stock,
  minStockQty: 0,
  costPrice: cost,
  salePrice: 5000,
  isMarked: false,
  isActive: true,
  createdAt: '2026-12-01T00:00:00Z',
  updatedAt: '2026-12-01T00:00:00Z',
  isWeighed: weighed,
);

Map<String, dynamic> _item(
  int idx,
  String pid, {
  num qty = 2,
  String unit = 'dona',
  num? price = 1000,
  num? total = 2000,
  double score = 0.9,
  List<String> flags = const [],
}) => {
  'idx': idx,
  'name': 'Satr $idx',
  'qty': qty,
  'unit': unit,
  'unit_price': price,
  'total': total,
  'flags': flags,
  'matches': [
    {
      'product_id': pid,
      'name': 'n',
      'barcode': 'b',
      'is_weighed': false,
      'score': score,
    },
  ],
};

Map<String, dynamic> _body(
  List<Map<String, dynamic>> items, {
  int? total = 2000,
  int discount = 0,
}) => {
  'doc_type': 'chek',
  'supplier': 'Ali MChJ',
  'date': '2026-12-18',
  'currency': 'UZS',
  'items': items,
  'discount': discount,
  'total': total,
  'checks': {'sum_ok': true, 'line_math_ok': true, 'date_ok': true},
  'warnings': <String>[],
  'usage': {'scans_used': 3, 'scans_limit': 10, 'resets': '2027-01-01'},
};

http.Response _json(Object b, [int s = 200, Map<String, String>? h]) =>
    http.Response(
      jsonEncode(b),
      s,
      headers: {'content-type': 'application/json', ...?h},
    );

final _img = [
  AiImage(Uint8List.fromList([1, 2, 3])),
];

Future<AiResult<ReceiptDraft>> _scan(
  http.Response Function(http.Request) h, {
  List<Product>? products,
  String? consent = kAiConsentVersion,
}) => scanReceiptRequest(
  client: MockClient((r) async => h(r)),
  baseUrl: 'https://x.test/',
  token: 'tok',
  deviceId: 'dev',
  images: _img,
  products: products ?? [_p('a')],
  consent: consent,
);

Future<AppController> _ctrl(List<Product> ps) async {
  SharedPreferences.setMockInitialValues({});
  FlutterSecureStorage.setMockInitialValues({});
  final c = AppController();
  await c.init(skipAuthForTest: true);
  c.products = ps;
  return c;
}

void main() {
  group('parsing', () {
    test('parses draft, usage, preselects local match', () async {
      late http.Request seen;
      final r = await _scan((req) {
        seen = req;
        return _json(_body([_item(0, 'a'), _item(1, 'zzz')], total: 4000));
      });
      expect(seen.url.toString(), 'https://x.test/api/v1/ai/receipt');
      expect(seen.headers['Authorization'], 'Bearer tok');
      final sent = jsonDecode(seen.body) as Map;
      expect((sent['images'] as List).first['mime'], 'image/jpeg');
      expect((sent['images'] as List).first['data_base64'], 'AQID');
      final d = r.value!;
      expect(d.supplier, 'Ali MChJ');
      expect(d.lines.length, 2);
      expect(d.lines[0].product!.id, 'a');
      expect(d.lines[1].product, isNull); // unknown id -> unmatched
      expect(r.usage!.label, 'Bu oy: 3/10');
    });

    test('garbage body -> badResponse', () async {
      final r = await _scan((_) => http.Response('nope', 200));
      expect(r.error, AiError.badResponse);
    });
  });

  group('errors', () {
    test('429 quota with usage', () async {
      final r = await _scan(
        (_) => _json({
          'error': 'ai_quota_exceeded',
          'usage': {
            'scans_used': 10,
            'scans_limit': 10,
            'resets': '2027-01-01',
          },
        }, 429),
      );
      expect(r.error, AiError.quotaExceeded);
      expect(r.message, 'Oylik AI limiti tugadi (10/10). Tarifni yangilang.');
    });

    test('429 rate limit with Retry-After', () async {
      final r = await _scan(
        (_) => _json({'error': 'rate_limited'}, 429, {'retry-after': '12'}),
      );
      expect(r.error, AiError.rateLimited);
      expect(r.retryAfterSec, 12);
    });

    test('503, 502, 504, 400, 401', () async {
      expect(
        (await _scan((_) => _json({'error': 'ai_not_configured'}, 503)))
            .message,
        'AI hozircha ulanmagan',
      );
      expect(
        (await _scan((_) => _json({'error': 'ai_provider_failed'}, 502))).error,
        AiError.providerFailed,
      );
      expect((await _scan((_) => _json({}, 504))).error, AiError.timeout);
      expect(
        (await _scan((_) => _json({'error': 'image_too_large'}, 400))).error,
        AiError.imageTooLarge,
      );
      expect(
        (await _scan((_) => _json({'error': 'session_revoked'}, 401))).error,
        AiError.sessionRevoked,
      );
      expect((await _scan((_) => _json({}, 401))).error, AiError.unauthorized);
    });

    test('network error is retryable', () async {
      final r = await scanReceiptRequest(
        client: MockClient((_) async => throw http.ClientException('down')),
        baseUrl: 'https://x.test',
        token: 't',
        deviceId: 'd',
        images: _img,
        products: const [],
        consent: 'ai-v1',
      );
      expect(r.error, AiError.network);
      expect(aiErrorRetryable(r.error!), isTrue);
    });

    test('client-side limits', () async {
      final big = AiImage(Uint8List(kMaxReceiptImageBytes + 1));
      final c = MockClient((_) async => _json({}));
      Future<AiResult<ReceiptDraft>> go(List<AiImage> i) => scanReceiptRequest(
        client: c,
        baseUrl: 'u',
        token: 't',
        deviceId: 'd',
        images: i,
        products: const [],
        consent: 'ai-v1',
      );
      expect((await go([big])).error, AiError.imageTooLarge);
      expect(
        (await go([_img[0], _img[0], _img[0], _img[0]])).error,
        AiError.tooManyImages,
      );
      expect((await go([])).error, AiError.invalidImage);
    });

    test('usage endpoint', () async {
      final r = await fetchAiUsageRequest(
        client: MockClient(
          (_) async =>
              _json({'scans_used': 1, 'scans_limit': 5, 'resets': 'x'}),
        ),
        baseUrl: 'u',
        token: 't',
        deviceId: 'd',
      );
      expect(r.value!.label, 'Bu oy: 1/5');
    });
  });

  group('local recompute', () {
    ReceiptDraft draft(List<Map<String, dynamic>> items, {int? total}) =>
        ReceiptDraft.parse(jsonEncode(_body(items, total: total)), [
          _p('a'),
          _p('b'),
        ])!;

    test('sums and mismatch after edits', () {
      final d = draft([_item(0, 'a'), _item(1, 'b')], total: 4000);
      expect(d.documentSum, 4000);
      expect(d.sumMismatch, isFalse);
      d.lines[0].qty = 3;
      d.lines[0].recomputeTotal();
      expect(d.documentSum, 5000);
      expect(d.sumMismatch, isTrue);
      expect(d.sumDifference, 1000);
      d.discount = 1000;
      expect(d.sumMismatch, isFalse);
    });

    test('skipped lines leave includedSum but not documentSum', () {
      final d = draft([_item(0, 'a'), _item(1, 'b')], total: 4000);
      d.lines[1].skipped = true;
      expect(d.includedSum, 2000);
      expect(d.documentSum, 4000);
      expect(d.sumMismatch, isFalse);
    });

    test('line math issue', () {
      final d = draft([_item(0, 'a', total: 9999)]);
      expect(d.lines[0].issues, contains('Miqdor × narx ≠ summa'));
    });

    test('unmatched blocks approval until matched or skipped', () {
      final d = draft([_item(0, 'a'), _item(1, 'unknown')]);
      expect(d.canApprove, isFalse);
      expect(d.unmatchedCount, 1);
      d.lines[1].skipped = true;
      expect(d.canApprove, isTrue);
      d.lines[1].skipped = false;
      d.lines[1].product = _p('b');
      expect(d.canApprove, isTrue);
    });

    test('missing price or fractional dona blocks', () {
      final d = draft([_item(0, 'a', price: null)]);
      expect(d.canApprove, isFalse);
      final e = draft([_item(0, 'a', qty: 1.5)]);
      expect(e.canApprove, isFalse);
    });

    test('all skipped cannot approve', () {
      final d = draft([_item(0, 'a')]);
      d.lines[0].skipped = true;
      expect(d.canApprove, isFalse);
    });
  });

  group('approval', () {
    test('kg -> grams for weighed products', () {
      final w = _p('w', weighed: true);
      final d = ReceiptDraft.parse(
        jsonEncode(
          _body([
            _item(0, 'w', qty: 12.347, unit: 'kg', price: 40000, total: 493880),
          ], total: 493880),
        ),
        [w],
      )!;
      final it = d.buildIntakes('r1').single;
      expect(it.unitsQty, 12347);
      expect(it.packsQty, 0);
      expect(it.enteredAsPackCost, isFalse);
      expect(it.enteredPrice, 40000);
      expect(it.intakeId, 'r1-0');
    });

    test('blok line -> packs with pack cost', () {
      final p = _p('a', pack: 12);
      final d = ReceiptDraft.parse(
        jsonEncode(
          _body([
            _item(0, 'a', qty: 3, unit: 'blok', price: 24000, total: 72000),
          ]),
        ),
        [p],
      )!;
      final it = d.buildIntakes('r').single;
      expect((it.packsQty, it.unitsQty, it.enteredAsPackCost), (3, 0, true));
    });

    test('same payload as manual intake (apart from ids/time)', () async {
      final p = _p('a', pack: 12, stock: 5, cost: 900);
      final w = _p('w', weighed: true, stock: 1000, cost: 30000);
      final manual = await _ctrl([p, w]);
      await manual.recordQuickIntake(
        product: p,
        supplierName: 'Ali MChJ',
        packsQty: 3,
        unitsQty: 0,
        enteredAsPackCost: true,
        enteredPrice: 24000,
        paidUzs: 72000,
        notes: 'N',
      );
      await manual.recordQuickIntake(
        product: w,
        supplierName: 'Ali MChJ',
        packsQty: 0,
        unitsQty: 2500,
        enteredAsPackCost: false,
        enteredPrice: 40000,
        paidUzs: 100000,
        notes: 'N',
      );

      final ai = await _ctrl([p, w]);
      final d = ReceiptDraft.parse(
        jsonEncode(
          _body([
            _item(0, 'a', qty: 3, unit: 'blok', price: 24000, total: 72000),
            _item(1, 'w', qty: 2.5, unit: 'kg', price: 40000, total: 100000),
          ], total: 172000),
        ),
        [p, w],
      )!;
      final n = await ai.recordReceiptIntake(
        lines: d.buildIntakes('rcp'),
        supplierName: 'Ali MChJ',
        notes: 'N',
      );
      expect(n, 2);

      Map<String, dynamic> norm(Map<String, dynamic> m) => {...m}
        ..remove('id')
        ..remove('created_at');
      final mp = manual.outbox.map((e) => norm(e.payload)).toList();
      // manual inserts in call order; both flows append to outbox in line order.
      final ap = ai.outbox.map((e) => norm(e.payload)).toList();
      expect(ap, mp);
      expect(ai.outbox.every((e) => e.eventType == 'stock_intake'), isTrue);
      expect(ai.products.firstWhere((x) => x.id == 'w').stockQty, 3500);
      expect(ai.products.firstWhere((x) => x.id == 'a').stockQty, 41);
    });

    test('double approval books once', () async {
      final p = _p('a');
      final c = await _ctrl([p]);
      final d = ReceiptDraft.parse(jsonEncode(_body([_item(0, 'a')])), [p])!;
      final lines = d.buildIntakes('same');
      expect(await c.recordReceiptIntake(lines: lines, supplierName: ''), 1);
      expect(await c.recordReceiptIntake(lines: lines, supplierName: ''), 0);
      expect(c.outbox.length, 1);
      expect(c.products.single.stockQty, 2);
    });

    test('invalid line writes nothing', () async {
      final p = _p('a', stock: 1);
      final c = await _ctrl([p]);
      final bad = ReceiptIntakeLine(
        intakeId: 'x',
        product: p,
        packsQty: 0,
        unitsQty: 0,
        enteredAsPackCost: false,
        enteredPrice: 10,
      );
      await expectLater(
        c.recordReceiptIntake(lines: [bad], supplierName: ''),
        throwsException,
      );
      expect(c.outbox, isEmpty);
      expect(c.products.single.stockQty, 1);
    });
  });

  group('AI consent', () {
    test('request body carries consent', () async {
      late http.Request seen;
      await _scan((r) {
        seen = r;
        return _json(_body([_item(0, 'a')]));
      });
      expect((jsonDecode(seen.body) as Map)['consent'], kAiConsentVersion);
    });

    test('missing consent sends nothing', () async {
      var calls = 0;
      final r = await _scan((_) {
        calls++;
        return _json({});
      }, consent: null);
      expect(r.error, AiError.consentRequired);
      expect(calls, 0);
    });

    test('ai_consent_required maps to consentRequired', () async {
      final r = await _scan(
        (_) => _json({'error': 'ai_consent_required'}, 400),
      );
      expect(r.error, AiError.consentRequired);
    });

    test('persisted per shop, revoke clears, version bump re-asks', () async {
      final c = await _ctrl([_p('a')]);
      expect(c.hasAiConsent, isFalse);
      c.syncToken = 'shop-token-A';
      await c.grantAiConsent();
      expect(c.hasAiConsent, isTrue);
      expect(c.aiConsent!.version, kAiConsentVersion);
      c.syncToken = 'shop-token-B';
      expect(c.hasAiConsent, isFalse);
      c.syncToken = 'shop-token-A';
      expect(c.hasAiConsent, isTrue);
      // older stored version no longer counts
      final prefs = await SharedPreferences.getInstance();
      final key = prefs.getKeys().firstWhere((k) => k.contains('ai_consent'));
      await prefs.setString(
        key,
        jsonEncode({'version': 'ai-v0', 'at': '2026-01-01T00:00:00Z'}),
      );
      expect(c.hasAiConsent, isFalse);
      await c.grantAiConsent();
      await c.revokeAiConsent();
      expect(c.aiConsent, isNull);
      expect(prefs.getKeys().any((k) => k.contains('ai_consent')), isFalse);
    });

    test('controller scan without consent sends nothing', () async {
      final c = await _ctrl([_p('a')]);
      final r = await c.scanReceipt(_img);
      expect(r.error, AiError.consentRequired);
    });
  });
}
