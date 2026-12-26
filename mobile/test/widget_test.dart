import 'dart:convert';

import 'package:baribiz_mobile/core/state/app_controller.dart';
import 'package:baribiz_mobile/core/utils/formatters.dart';
import 'package:baribiz_mobile/core/utils/pairing_parser.dart';
import 'package:baribiz_mobile/main.dart';
import 'package:flutter/material.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  test('formatUzs, formatStockPacks, and strict Uzbekistan phone validation', () {
    expect(formatUzs(0), '0');
    expect(formatUzs(82000), '82 000');
    expect(formatUzs(-18000), '-18 000');
    expect(formatStockPacks(38, 6), '6 blok + 2 dona');
    expect(formatStockPacks(240, 24), '10 blok');
    expect(formatStockPacks(5, 12), '5 dona');

    expect(formatUzPhone('+998777777777777777777'), '+998 77 777 77 77');
    expect(isValidUzPhone('+998 90 123 45 67'), isTrue);
    expect(isValidUzPhone('+998 71 200 10 10'), isTrue);
    expect(isValidUzPhone('+998 90 123'), isFalse);
    expect(isValidUzPhone('+998 00 123 45 67'), isFalse);
    expect(isValidUzPhone('+998 90 000 00 00'), isFalse);
  });

  test('parseScannerCode extracts EAN-13 and GS1 DataMatrix (Asl Belgisi)', () {
    final ean = parseScannerCode('4780012345678\r\n');
    expect(ean.barcode, '4780012345678');
    expect(ean.markingCode, isNull);

    final gs1 = parseScannerCode('0104780012345678215ABCdef123\x1d93ABCD');
    expect(gs1.barcode, '4780012345678');
    expect(gs1.markingCode, '0104780012345678215ABCdef123<GS>93ABCD');
  });

  test('QR Pairing URI build and parse handles local Wi-Fi, cloud, and JSON', () {
    final uri = buildPairingUri(
      serverUrl: 'http://192.168.1.42:8080/',
      syncToken: 'secret-123',
      storeName: 'Bari Biz!',
    );
    final parsed = parsePairingCode(uri)!;
    expect(parsed.serverUrl, 'http://192.168.1.42:8080');
    expect(parsed.syncToken, 'secret-123');
    expect(parsed.storeName, 'Bari Biz!');

    final jsonParsed = parsePairingCode(
      '{"url":"https://pos.baribiz.uz/","token":"tok-9"}',
    )!;
    expect(jsonParsed.serverUrl, 'https://pos.baribiz.uz');
    expect(jsonParsed.syncToken, 'tok-9');

    expect(parsePairingCode('not-a-valid-qr'), isNull);
  });

  testWidgets('Optimal 2-tab Ombor + Center SKANER + POS Ulash layout renders cleanly', (tester) async {
    SharedPreferences.setMockInitialValues({});
    FlutterSecureStorage.setMockInitialValues({});
    final controller = AppController();
    await controller.init(skipAuthForTest: true);
    expect(controller.products, isEmpty);

    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);

    await tester.pumpWidget(BariBizMobileApp(controller: controller));
    await tester.pumpAndSettle();

    // 1. Bugun (default screen) + Center SKANER pill + ZERO bloat tabs
    expect(find.text('BUGUN SAVDO'), findsOneWidget);
    expect(find.text('Bugun'), findsOneWidget);
    expect(find.text('SKANER'), findsOneWidget);
    await tester.tap(find.text('Ombor'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Ombor qiymati'), findsOneWidget);
    expect(find.text("Omborda hali mahsulotlar yo'q"), findsOneWidget);
    expect(find.text('POS Ulash'), findsOneWidget);
    expect(find.text('Smenalar'), findsOneWidget);
    expect(find.text('Inventar'), findsNothing);
    expect(find.text('Nazorat'), findsNothing);
    expect(find.text('Kassa'), findsNothing);

    // 2. POS Ulash tab — embedded Settings with QR, Wi-Fi Auto-Find, and version 1.1.1
    await tester.tap(find.text('POS Ulash'));
    await tester.pumpAndSettle();
    expect(find.text('QR ULASH'), findsOneWidget);
    expect(find.text("Wi-Fi'dan POS topish (Avto)"), findsOneWidget);
    // The list is lazy: the version line sits below the plans/contact card.
    await tester.dragUntilVisible(
      find.textContaining('1.1.1'),
      find.byType(Scrollable).last,
      const Offset(0, -300),
    );
    expect(find.textContaining('1.1.1'), findsOneWidget);
    expect(find.text('Biz bilan aloqa'), findsOneWidget);
  });

  test('Mobile Product Add, Exact Blok Kirim Math, Validations, Spisaniye & Delete POS sync', () async {
    SharedPreferences.setMockInitialValues({});
    FlutterSecureStorage.setMockInitialValues({});
    final controller = AppController();
    await controller.init();

    // Validation parity with Desktop POS: salePrice < costPrice rejected!
    await expectLater(
      controller.upsertProduct(
        name: 'Zarar Tovar',
        barcode: '4780099900000',
        category: 'Suv',
        packQty: 6,
        stockQty: 10,
        minStockQty: 6,
        costPrice: 10000,
        salePrice: 8000,
        isMarked: false,
      ),
      throwsException,
    );

    // 1. Add a brand-new product
    final added = await controller.upsertProduct(
      name: 'Chortoq 0.5L',
      barcode: '4780099911122',
      packBarcode: '4780099911123',
      category: 'Suv',
      packQty: 6,
      stockQty: 12,
      minStockQty: 6,
      costPrice: 8333,
      salePrice: 12000,
      isMarked: false,
    );
    expect(added.stockQty, 12);
    expect(controller.movements.first.kind, 'yangi_tovar');

    // 2. Exact Blok Kirim math: 2 bloks × 50 000 = 100 000 so'm EXACTLY (zero rounding loss!)
    await controller.recordQuickIntake(
      product: added,
      supplierName: 'Chortoq Zavod',
      packsQty: 2,
      unitsQty: 0,
      enteredAsPackCost: true,
      enteredPrice: 50000,
      paidUzs: 100000,
    );
    final afterIntake = controller.findExistingByBarcode('4780099911122')!;
    expect(afterIntake.stockQty, 24);
    expect(controller.movements.first.totalUzs, 100000);
    expect(controller.outbox.last.eventType, 'stock_intake');
    expect(controller.outbox.last.payload['total_cost'], 100000);
    expect(controller.outbox.last.payload['debt_uzs'], 0);

    // Overpaid intake rejected
    await expectLater(
      controller.recordQuickIntake(
        product: afterIntake,
        supplierName: 'Chortoq Zavod',
        packsQty: 1,
        unitsQty: 0,
        enteredAsPackCost: true,
        enteredPrice: 50000,
        paidUzs: 60000,
      ),
      throwsException,
    );

    // Writeoff > stock rejected; valid writeoff succeeds
    await expectLater(
      controller.recordWriteoff(
        product: afterIntake,
        qtyBase: 100,
        reason: 'Singan',
      ),
      throwsException,
    );
    await controller.recordWriteoff(
      product: afterIntake,
      qtyBase: 4,
      reason: 'Singan',
    );
    expect(controller.findExistingByBarcode('4780099911122')!.stockQty, 20);

    // Delete queues soft-delete (`is_active: false`) to POS!
    await controller.deleteProduct(
      controller.findExistingByBarcode('4780099911122')!,
    );
    expect(controller.findExistingByBarcode('4780099911122'), isNull);
    expect(controller.outbox.last.payload['is_active'], isFalse);
  });

  testWidgets('Mobile 3-stage Login: +998 phone mask, Password activation, PIN setup & Quick Unlock', (tester) async {
    SharedPreferences.setMockInitialValues({});
    FlutterSecureStorage.setMockInitialValues({});
    final controller = AppController(
      httpClient: MockClient((r) async {
        if (r.url.path == '/api/v1/auth/login') {
          return http.Response(
            jsonEncode({
              'phone': '+998901234567',
              'shops': [
                {
                  'shop_id': 'shop-1',
                  'store_name': 'Test',
                  'sync_url': 'https://pos.baribiz.uz',
                  'sync_token': 'bz1.shop.tok',
                },
              ],
            }),
            200,
          );
        }
        return http.Response('{"status":"ok"}', 200);
      }),
    );
    await controller.init();
    expect(controller.isAuthenticated, isFalse);
    expect(controller.authStage, 0);

    tester.view.physicalSize = const Size(412, 915);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);

    await tester.pumpWidget(BariBizMobileApp(controller: controller));
    await tester.pumpAndSettle();

    expect(find.text('Tizimga birinchi kirish'), findsOneWidget);
    expect(find.text('POS QR-KODINI SKANERLASH'), findsOneWidget);

    await tester.enterText(
      find.byType(TextField).at(0),
      '+99890123456799999',
    );
    await tester.enterText(find.byType(TextField).at(1), 'test-activation-pass');
    await tester.tap(find.text('DAVOM ETISH'));
    await tester.pumpAndSettle();

    expect(controller.ownerPhone, '+998 90 123 45 67');
    expect(controller.authStage, 1);

    for (final d in ['2', '5', '8', '0']) {
      await tester.tap(find.text(d));
      await tester.pump();
    }
    await tester.pumpAndSettle();
    for (final d in ['2', '5', '8', '0']) {
      await tester.tap(find.text(d));
      await tester.pump();
    }
    await tester.pumpAndSettle();

    expect(controller.isAuthenticated, isTrue);
    expect(find.text('BUGUN SAVDO'), findsOneWidget);
  });

  test('Pairing parser: cleartext http only for private LAN hosts, https for internet', () {
    expect(parsePairingCode('baribiz://pair?url=http%3A%2F%2F192.168.1.5%3A8080&token=t'), isNotNull);
    expect(parsePairingCode('baribiz://pair?url=http%3A%2F%2F172.20.10.2%3A8080&token=t'), isNotNull);
    expect(parsePairingCode('baribiz://pair?url=http%3A%2F%2Fevil.example.com&token=t'), isNull);
    expect(parsePairingCode('baribiz://pair?url=http%3A%2F%2F8.8.8.8&token=t'), isNull);
    expect(parsePairingCode('baribiz://pair?url=https%3A%2F%2Fpos.baribiz.uz&token=t'), isNotNull);
    expect(isPrivateLanHost('172.32.0.1'), isFalse);
  });

  test('No default PIN/token; PIN brute-force lockout after 5 failures', () async {
    SharedPreferences.setMockInitialValues({});
    FlutterSecureStorage.setMockInitialValues({});
    final c = AppController();
    await c.init(skipAuthForTest: true);
    expect(c.syncToken, isEmpty);
    expect(c.omborPin, isEmpty);
    expect(c.unlockWithPin('1234'), isFalse);
    expect(c.unlockWithPin(''), isFalse);
    await c.saveSecurityPin('4821');
    c.lockApp();
    for (var i = 0; i < 5; i++) {
      expect(c.unlockWithPin('0000'), isFalse);
    }
    expect(c.pinLockRemainingSeconds, greaterThan(0));
    expect(c.unlockWithPin('4821'), isFalse, reason: 'correct PIN is refused while locked');
  });
}
