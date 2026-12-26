import 'dart:convert';

import 'package:baribiz_mobile/core/services/shifts_api.dart';
import 'package:baribiz_mobile/features/shifts/shifts_format.dart';
import 'package:baribiz_mobile/features/shifts/shifts_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

http.Client _client(
  int status,
  Object body, {
  void Function(http.Request)? onReq,
}) => MockClient((req) async {
  onReq?.call(req);
  return http.Response(
    jsonEncode(body),
    status,
    headers: {'content-type': 'application/json; charset=utf-8'},
  );
});

Map<String, dynamic> _shift({
  String id = 's1',
  int number = 129,
  String status = 'closed',
  String handover = 'pending',
  int cashDiff = -10000,
  bool counted = true,
  bool forgotten = false,
  String cashier = 'Dilnoza',
}) => {
  'id': id,
  'shift_number': number,
  'cashier_name': cashier,
  'opened_at': '2026-12-20T03:00:00Z',
  'closed_at': status == 'open' ? null : '2026-12-20T13:30:00Z',
  'opening_cash': 500000,
  'expected_cash': 3464000,
  'actual_cash': 3454000,
  'cash_diff': cashDiff,
  'total_cash_sales': 2000000,
  'total_card_sales': 1000000,
  'total_debt_sales': 50000,
  'total_refunds': 20000,
  'total_sales_count': 41,
  'net_profit': 400000,
  'status': status,
  'kassa_no': 2,
  'closed_by': cashier,
  'close_kind': 'normal',
  'counted': counted,
  'handover_status': handover,
  'handover_cash': null,
  'is_forgotten': forgotten,
  'attention': <String>[],
};

Future<ShiftsResult<ShiftsPage>> _list(http.Client c, {String? status}) =>
    fetchShiftsRequest(
      client: c,
      baseUrl: 'https://x.test/',
      token: 't',
      deviceId: 'd',
      status: status,
    );

void main() {
  group('parsing', () {
    test('list with cursor, headers and query', () async {
      late http.Request seen;
      final r = await _list(
        _client(200, {
          'shifts': [
            _shift(),
            _shift(id: 's2', number: 128, status: 'open', handover: 'none'),
          ],
          'next_cursor': 'abc',
        }, onReq: (q) => seen = q),
        status: 'pending',
      );
      expect(r.ok, isTrue);
      final p = r.value!;
      expect(p.shifts, hasLength(2));
      expect(p.nextCursor, 'abc');
      expect(p.shifts.first.isPending, isTrue);
      expect(p.shifts.first.revenue, 3050000);
      expect(p.shifts.last.isOpen, isTrue);
      expect(p.shifts.last.closedAt, isNull);
      expect(seen.url.path, '/api/v1/shifts');
      expect(seen.url.queryParameters['status'], 'pending');
      expect(seen.headers['Authorization'], 'Bearer t');
      expect(seen.headers['X-Device-ID'], 'd');
    });

    test(
      'missing, null and extra fields do not crash; defaults apply',
      () async {
        final r = await _list(
          _client(200, {
            'shifts': [
              {
                'id': 'x',
                'shift_number': null,
                'weird': 1,
                'attention': null,
                'counted': null,
              },
              'junk',
            ],
            'next_cursor': null,
          }),
        );
        final s = r.value!.shifts.single;
        expect(s.shiftNumber, 0);
        expect(s.counted, isTrue);
        expect(s.closeKind, 'normal');
        expect(s.handoverStatus, 'none');
        expect(s.handoverCash, isNull);
        expect(s.attention, isEmpty);
        expect(r.value!.nextCursor, isNull);
      },
    );

    test('summary parses and defaults the threshold', () async {
      final r = await fetchShiftsSummaryRequest(
        client: _client(200, {
          'pending_handover': 3,
          'forgotten_open': 1,
          'big_diff': 2,
          'uncounted': 1,
        }),
        baseUrl: 'https://x.test',
        token: 't',
        deviceId: 'd',
      );
      final s = r.value!;
      expect(s.pendingHandover, 3);
      expect(s.bigDiffThreshold, 10000);
      expect(s.isQuiet, isFalse);
    });

    test('detail parses cash ops', () async {
      late http.Request seen;
      final r = await fetchShiftDetailRequest(
        client: _client(200, {
          ..._shift(),
          'cash_ops': [
            {
              'id': 'o1',
              'kind': 'out',
              'amount_uzs': 25000,
              'reason': 'Inkassatsiya',
              'created_by': 'Dilnoza',
              'created_at': '2026-12-20T08:00:00Z',
            },
            {'id': 'o2', 'kind': 'transfer_in', 'amount_uzs': 1000},
          ],
        }, onReq: (q) => seen = q),
        baseUrl: 'https://x.test',
        token: 't',
        deviceId: 'd',
        shiftId: 's1',
      );
      expect(seen.url.path, '/api/v1/shifts/s1');
      final ops = r.value!.cashOps;
      expect(ops, hasLength(2));
      expect(ops.first.isOutgoing, isTrue);
      expect(ops.last.isOutgoing, isFalse);
      expect(ops.last.createdAt, isNull);
    });

    test(
      'accept posts received_cash; 409 and 400 map to plain errors',
      () async {
        late http.Request seen;
        final ok = await acceptHandoverRequest(
          client: _client(200, {
            ..._shift(handover: 'accepted'),
            'handover_cash': 3454000,
          }, onReq: (q) => seen = q),
          baseUrl: 'https://x.test',
          token: 't',
          deviceId: 'd',
          shiftId: 's1',
          receivedCash: 3454000,
        );
        expect(seen.method, 'POST');
        expect(seen.url.path, '/api/v1/shifts/s1/accept');
        expect(jsonDecode(seen.body), {'received_cash': 3454000});
        expect(ok.value!.isAccepted, isTrue);
        expect(ok.value!.handoverCash, 3454000);

        final c409 = await acceptHandoverRequest(
          client: _client(409, {'error': 'not_pending'}),
          baseUrl: 'https://x.test',
          token: 't',
          deviceId: 'd',
          shiftId: 's1',
          receivedCash: 1,
        );
        expect(c409.error, ShiftsError.conflict);
        expect(c409.message, shiftsErrorMessage(ShiftsError.conflict));

        final c400 = await acceptHandoverRequest(
          client: _client(400, {'error': "Summa manfiy bo'lmasligi kerak"}),
          baseUrl: 'https://x.test',
          token: 't',
          deviceId: 'd',
          shiftId: 's1',
          receivedCash: -1,
        );
        expect(c400.error, ShiftsError.badRequest);
        expect(c400.message, "Summa manfiy bo'lmasligi kerak");
      },
    );

    test('http failures', () async {
      expect((await _list(_client(500, {}))).error, ShiftsError.server);
      expect((await _list(_client(404, {}))).error, ShiftsError.notFound);
      expect(
        (await _list(_client(200, [1, 2]))).error,
        ShiftsError.badResponse,
      );
      final net = await fetchShiftsRequest(
        client: MockClient((_) async => throw http.ClientException('down')),
        baseUrl: 'https://x.test',
        token: 't',
        deviceId: 'd',
      );
      expect(net.error, ShiftsError.network);
    });
  });

  group('format', () {
    test('Tashkent time is UTC+5', () {
      expect(fmtShiftTime(DateTime.utc(2026, 12, 20, 21, 5)), '21.12 02:05');
      expect(fmtShiftTime(null), '—');
    });

    test('period collapses the date when on the same day', () {
      final s = ShiftView.fromJson(_shift());
      expect(fmtShiftPeriod(s), '20.12 08:00 – 18:30');
      final o = ShiftView.fromJson(_shift(status: 'open', handover: 'none'));
      expect(fmtShiftPeriod(o), '20.12 08:00 – hozir');
    });

    test('diff words and badges', () {
      expect(diffLabel(-1), 'KAM');
      expect(diffLabel(5), 'ORTIQ');
      expect(diffLabel(0), 'MOS');
      List<String> b(Map<String, dynamic> j) =>
          shiftBadges(ShiftView.fromJson(j)).map((e) => e.label).toList();
      expect(b(_shift(status: 'open', handover: 'none')), ['OCHIQ']);
      expect(b(_shift(status: 'open', handover: 'none', forgotten: true)), [
        'UNUTILGAN',
      ]);
      expect(b(_shift()), ['TOPSHIRILMAGAN']);
      expect(b(_shift(counted: false)), ['TOPSHIRILMAGAN', 'SANALMAGAN']);
      expect(b(_shift(handover: 'accepted')), ['QABUL QILINDI']);
    });
  });

  group('widgets', () {
    Future<void> pump(WidgetTester tester, FakeShifts f) async {
      tester.view.physicalSize = const Size(412, 915);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      final key = GlobalKey<ShiftsScreenState>();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ShiftsScreen(key: key, source: f),
          ),
        ),
      );
      key.currentState!.ensureLoaded();
      await tester.pumpAndSettle();
    }

    testWidgets('list shows rows, banner jumps to filter', (tester) async {
      final f = FakeShifts();
      await pump(tester, f);
      expect(find.text('#129  Dilnoza'), findsOneWidget);
      expect(find.text('TOPSHIRILMAGAN'), findsWidgets);
      expect(find.text('KAM 10 000 so\'m'), findsOneWidget);
      expect(find.text('2 ta smena topshirilmagan'), findsOneWidget);
      expect(find.text('Topshirilmagan'), findsOneWidget);

      await tester.tap(find.text('2 ta smena topshirilmagan'));
      await tester.pumpAndSettle();
      expect(f.statuses.last, 'pending');

      await tester.dragUntilVisible(
        find.text('Ochiq'),
        find.byType(ListView).first,
        const Offset(-100, 0),
      );
      await tester.tap(find.text('Ochiq'));
      await tester.pumpAndSettle();
      expect(f.statuses.last, 'open');
    });

    testWidgets('accept flow: prefilled, confirm, success refreshes list', (
      tester,
    ) async {
      final f = FakeShifts();
      await pump(tester, f);
      final listCalls = f.listCalls;
      await tester.tap(find.text('#129  Dilnoza'));
      await tester.pumpAndSettle();
      expect(find.text('Smena #129'), findsOneWidget);
      expect(
        find.text('Inkassatsiya'),
        findsNothing,
      ); // label is "Kassadan chiqim: Inkassatsiya"
      expect(find.textContaining('Inkassatsiya'), findsOneWidget);
      final field = tester.widget<TextField>(find.byType(TextField));
      expect(field.controller!.text, '3454000');

      await tester.enterText(find.byType(TextField), '3450000');
      await tester.ensureVisible(find.text('Qabul qildim'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Qabul qildim'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Tasdiqlash'));
      await tester.pumpAndSettle();
      expect(f.accepted, {'s1': 3450000});
      expect(find.text('Smena #129'), findsNothing);
      expect(f.listCalls, greaterThan(listCalls));
    });

    testWidgets('accept 409 shows the error and keeps the sheet', (
      tester,
    ) async {
      final f = FakeShifts()..acceptError = ShiftsError.conflict;
      await pump(tester, f);
      await tester.tap(find.text('#129  Dilnoza'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.text('Qabul qildim'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Qabul qildim'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Tasdiqlash'));
      await tester.pumpAndSettle();
      expect(
        find.text(shiftsErrorMessage(ShiftsError.conflict)),
        findsOneWidget,
      );
      expect(find.text('Smena #129'), findsOneWidget);
    });
  });
}

class FakeShifts implements ShiftsSource {
  final statuses = <String?>[];
  final accepted = <String, int>{};
  int listCalls = 0;
  ShiftsError? acceptError;

  @override
  Future<ShiftsResult<ShiftsPage>> fetchShifts({
    String? status,
    String? cursor,
  }) async {
    listCalls++;
    statuses.add(status);
    return ShiftsResult.ok(
      ShiftsPage(
        shifts: [
          ShiftView.fromJson(_shift()),
          ShiftView.fromJson(
            _shift(id: 's2', number: 128, handover: 'accepted', cashDiff: 0),
          ),
        ],
        nextCursor: null,
      ),
    );
  }

  @override
  Future<ShiftsResult<ShiftsSummary>> fetchShiftsSummary() async =>
      ShiftsResult.ok(
        ShiftsSummary.fromJson({
          'pending_handover': 2,
          'forgotten_open': 0,
          'big_diff': 0,
        }),
      );

  @override
  Future<ShiftsResult<ShiftView>> fetchShiftDetail(String id) async =>
      ShiftsResult.ok(
        ShiftView.fromJson({
          ..._shift(id: id),
          'cash_ops': [
            {
              'id': 'o1',
              'kind': 'out',
              'amount_uzs': 25000,
              'reason': 'Inkassatsiya',
              'created_by': 'Dilnoza',
              'created_at': '2026-12-20T08:00:00Z',
            },
          ],
        }),
      );

  @override
  Future<ShiftsResult<ShiftView>> acceptHandover(String id, int cash) async {
    if (acceptError != null) return ShiftsResult.fail(acceptError);
    accepted[id] = cash;
    return ShiftsResult.ok(
      ShiftView.fromJson({
        ..._shift(id: id, handover: 'accepted'),
        'handover_cash': cash,
      }),
    );
  }
}
