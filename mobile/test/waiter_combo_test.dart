import 'dart:convert';

import 'package:baribiz_mobile/core/services/waiter_api.dart';
import 'package:baribiz_mobile/core/state/waiter_controller.dart';
import 'package:baribiz_mobile/core/utils/formatters.dart';
import 'package:baribiz_mobile/features/waiter/modifier_sheet.dart';
import 'package:baribiz_mobile/models/cafe_waiter.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';

http.Response _json(Object body, [int status = 200]) => http.Response.bytes(
  utf8.encode(jsonEncode(body)),
  status,
  headers: {'content-type': 'application/json; charset=utf-8'},
);

/// A menu item as `GET /api/v1/cafe/menu` sends a combo with swappable slots.
const _comboJson = {
  'product_id': 'p-combo',
  'name': 'Kombo 1',
  'price': 45000,
  'available': true,
  'modifier_group_ids': <String>[],
  'combo_items': ['Burger', 'Fri', 'Cola'],
  'combo_slots': [
    {
      'slot_no': 1,
      'name': 'Burger',
      'qty': 1,
      'choices': [
        {
          'product_id': 'p-burger',
          'name': 'Burger',
          'surcharge': 0,
          'is_default': true,
          'available': true,
        },
      ],
    },
    {
      'slot_no': 3,
      'name': 'Ichimlik',
      'qty': 1,
      'choices': [
        {
          'product_id': 'p-cola',
          'name': 'Cola',
          'surcharge': 0,
          'is_default': true,
          'available': true,
        },
        {
          'product_id': 'p-fanta',
          'name': 'Fanta',
          'surcharge': 3000,
          'is_default': false,
          'available': true,
        },
        {
          'product_id': 'p-sprite',
          'name': 'Sprite',
          'surcharge': 2000,
          'is_default': false,
          'available': false,
          'stop_reason': 'manual',
          'stop_label': 'TUGADI',
        },
      ],
    },
    {
      'slot_no': 2,
      'name': 'Garnir',
      'qty': 2,
      'choices': [
        {
          'product_id': 'p-fri',
          'name': 'Fri',
          'surcharge': 0,
          'is_default': true,
          'available': true,
        },
        {
          'product_id': 'p-salat',
          'name': 'Salat',
          'surcharge': 5000,
          'is_default': false,
          'available': true,
        },
      ],
    },
  ],
};

CafeMenuItem _combo() => CafeMenuItem.fromJson(Map<String, dynamic>.from(_comboJson));

void main() {
  group('combo JSON parsing', () {
    test('combo_slots and combo_items of a menu item', () {
      final item = _combo();
      expect(item.comboItems, ['Burger', 'Fri', 'Cola']);
      expect(item.comboSlots, hasLength(3));
      expect(item.hasComboChoices, isTrue);
      // The burger slot has one choice: shown nowhere, never sent.
      expect(item.swappableSlots.map((s) => s.slotNo), [3, 2]);
      final drink = item.swappableSlots.first;
      expect(drink.name, 'Ichimlik');
      expect(drink.defaultChoice?.productId, 'p-cola');
      expect(drink.initialChoice?.productId, 'p-cola');
      expect(drink.choiceById('p-fanta')?.surcharge, 3000);
      final sprite = drink.choiceById('p-sprite')!;
      expect(sprite.available, isFalse);
      expect(sprite.stopLabel, 'TUGADI');
      expect(item.swappableSlots.last.qty, 2);
    });

    test('an older kassa without combo fields: a plain dish', () {
      final item = CafeMenuItem.fromJson({
        'product_id': 'p1',
        'name': 'Lavash',
        'price': 30000,
      });
      expect(item.comboItems, isEmpty);
      expect(item.comboSlots, isEmpty);
      expect(item.hasComboChoices, isFalse);
      // A combo without swaps (only combo_items) also adds directly.
      final plainCombo = CafeMenuItem.fromJson({
        'product_id': 'p2',
        'name': 'Kombo 2',
        'price': 40000,
        'combo_items': ['Burger', 'Cola'],
      });
      expect(plainCombo.comboItems, hasLength(2));
      expect(plainCombo.swappableSlots, isEmpty);
    });

    test('odd combo fields never throw', () {
      final item = CafeMenuItem.fromJson({
        'product_id': 'p1',
        'name': 'Kombo',
        'price': 1,
        'combo_items': 'x',
        'combo_slots': [
          'garbage',
          {'slot_no': '4', 'name': null, 'qty': 0, 'choices': null},
          {
            'slot_no': 5,
            'choices': [
              {'name': 'no id'},
              {'product_id': 9, 'name': 'A', 'surcharge': -5},
              {'product_id': 'b', 'name': 'B', 'surcharge': '1500', 'available': 0},
            ],
          },
        ],
      });
      expect(item.comboItems, isEmpty);
      // The slot without choices is dropped.
      expect(item.comboSlots, hasLength(1));
      final s = item.comboSlots.single;
      expect(s.slotNo, 5);
      expect(s.qty, 1);
      expect(s.choices.map((c) => c.productId), ['9', 'b']);
      expect(s.choices.first.surcharge, 0); // never negative
      expect(s.defaultChoice?.productId, '9'); // no is_default -> the first
      expect(s.choices.last.surcharge, 1500);
      expect(s.choices.last.available, isFalse);
    });

    test('a stopped default preselects only a free swap, never a paid one', () {
      final free = ComboSlot.fromJson({
        'slot_no': 1,
        'name': 'Ichimlik',
        'choices': [
          {'product_id': 'a', 'name': 'Cola', 'is_default': true, 'available': false},
          {'product_id': 'b', 'name': 'Fanta', 'surcharge': 3000, 'available': true},
          {'product_id': 'c', 'name': 'Sprite', 'surcharge': 0, 'available': true},
        ],
      });
      expect(free.initialChoice?.productId, 'c');
      expect(comboSlotsMissingChoice([free], {}), isEmpty);

      final paidOnly = ComboSlot.fromJson({
        'slot_no': 1,
        'name': 'Ichimlik',
        'choices': [
          {'product_id': 'a', 'name': 'Cola', 'is_default': true, 'available': false},
          {'product_id': 'b', 'name': 'Fanta', 'surcharge': 3000, 'available': true},
        ],
      });
      expect(paidOnly.initialChoice, isNull);
      expect(comboSlotsMissingChoice([paidOnly], {}).single.slotNo, 1);
      expect(comboPicksFor([paidOnly], {}), isEmpty);
      // chosen by the waiter: complete, priced with the surcharge
      expect(comboSlotsMissingChoice([paidOnly], {1: 'b'}), isEmpty);
      expect(comboPicksFor([paidOnly], {1: 'b'}).single.surcharge, 3000);
      // a stopped choice never counts as chosen
      expect(comboSlotsMissingChoice([paidOnly], {1: 'a'}).length, 1);

      final none = ComboSlot.fromJson({
        'slot_no': 1,
        'choices': [
          {'product_id': 'a', 'name': 'Cola', 'is_default': true, 'available': false},
          {'product_id': 'b', 'name': 'Fanta', 'available': false},
        ],
      });
      expect(none.initialChoice, isNull);
      expect(comboSlotsMissingChoice([none], {}).length, 1);
    });

    test('order line with chosen combo parts and the server price', () {
      final o = OpenOrder.fromJson({
        'id': 'o1',
        'total': 98000,
        'lines': [
          {
            'id': 'l1',
            'product_id': 'p-combo',
            'name': 'Kombo 1',
            'qty': 2,
            'price': 48000,
            'kitchen_sent_qty': 2,
            'is_modifier': false,
            'combo_items': ['Burger', 'Fri x2', 'Fanta'],
            'combo_picks': [
              {'slot_no': 1, 'product_id': 'p-burger'},
            ],
          },
          {'id': 'l2', 'product_id': 'p-choy', 'name': 'Choy', 'qty': 1, 'price': 2000},
        ],
      });
      expect(o.lines.first.comboItems, ['Burger', 'Fri x2', 'Fanta']);
      expect(o.lines.first.price, 48000);
      expect(o.lines.first.lineTotal, 96000);
      expect(o.lines.last.comboItems, isEmpty);
      expect(o.total, 98000);
    });
  });

  group('combo picks -> POST body', () {
    test('selection maps to sorted picks of the swappable slots only', () {
      final item = _combo();
      final picks = comboPicksFor(item.comboSlots, {3: 'p-fanta', 1: 'p-burger'});
      // Slot 2 was not touched: its initial choice; slot 1 is not swappable: left out.
      expect(picks.map((p) => p.toRequest()).toList(), [
        {'slot_no': 2, 'product_id': 'p-fri'},
        {'slot_no': 3, 'product_id': 'p-fanta'},
      ]);
      expect(picks.last.surcharge, 3000);
      expect(picks.last.name, 'Fanta');
      // An id that is not a choice of the slot falls back to the initial choice.
      final bad = comboPicksFor(item.comboSlots, {3: 'p-unknown'});
      expect(bad.last.productId, 'p-cola');
      expect(comboPicksFor(const [], {}), isEmpty);
    });

    test('draft line: surcharges in the price, combo_picks in the request', () {
      final item = _combo();
      final picks = comboPicksFor(item.comboSlots, {3: 'p-fanta', 2: 'p-salat'});
      final line = DraftLine(
        key: 'k1',
        productId: item.productId,
        name: item.name,
        basePrice: item.price,
        qty: 2,
        comboPicks: picks,
      );
      expect(line.unitPrice, 45000 + 3000 + 5000);
      expect(line.lineTotal, 2 * 53000);
      expect(line.toRequestLine(), {
        'product_id': 'p-combo',
        'qty': 2,
        'note': '',
        'modifier_product_ids': <String>[],
        'combo_picks': [
          {'slot_no': 2, 'product_id': 'p-salat'},
          {'slot_no': 3, 'product_id': 'p-fanta'},
        ],
      });
      // A plain dish keeps the old request shape.
      const plain = DraftLine(key: 'k2', productId: 'p', name: 'x', basePrice: 1, qty: 1);
      expect(plain.toRequestLine().containsKey('combo_picks'), isFalse);
      expect(plain.toJson().containsKey('combo_picks'), isFalse);
      // Persisted (pending order) and read back.
      final back = DraftLine.fromJson(jsonDecode(jsonEncode(line.toJson())) as Map<String, dynamic>);
      expect(back.comboPicks.map((p) => p.productId), ['p-salat', 'p-fanta']);
      expect(back.unitPrice, 53000);
      expect(back.toRequestLine(), line.toRequestLine());
      expect(comboPicksLabel(picks), 'Salat (+${formatUzs(5000)}), Fanta (+${formatUzs(3000)})');
    });

    test('same combo with different picks = separate lines', () {
      final item = _combo();
      final w = WaiterController(api: () => null, waiterName: () => 'Ali');
      w.currentTableId = 't1';
      final fanta = comboPicksFor(item.comboSlots, {3: 'p-fanta'});
      final cola = comboPicksFor(item.comboSlots, {3: 'p-cola'});
      expect(w.addToDraft(item, comboPicks: fanta), isTrue);
      expect(w.addToDraft(item, comboPicks: cola), isTrue);
      expect(w.addToDraft(item, comboPicks: fanta), isTrue);
      expect(w.draft, hasLength(2));
      expect(w.draft.first.qty, 2);
      expect(w.draft.first.unitPrice, 48000);
      expect(w.draft.last.qty, 1);
      expect(w.draftTotal, 2 * 48000 + 45000);
      w.dispose();
    });

    test('send carries combo_picks; a 422 brings the kassa message back', () async {
      SharedPreferences.setMockInitialValues({});
      final bodies = <Map<String, dynamic>>[];
      var reject = true;
      final client = MockClient((req) async {
        bodies.add(jsonDecode(req.body) as Map<String, dynamic>);
        if (reject) {
          return _json({
            'error': 'validation',
            'message': '"Kombo 1": tugagan: Fanta. Boshqasini tanlang',
          }, 422);
        }
        return _json({
          'id': 'o1',
          'table_id': 't1',
          'total': 48000,
          'lines': [
            {
              'id': 'l1',
              'product_id': 'p-combo',
              'name': 'Kombo 1',
              'qty': 1,
              'price': 48000,
              'combo_items': ['Burger', 'Fri x2', 'Cola'],
            },
          ],
        });
      });
      var n = 0;
      final w = WaiterController(
        api: () => WaiterApi(baseUrl: 'http://192.168.1.5:8080', client: client, deviceId: 'd'),
        waiterName: () => 'Ali',
        newRequestId: () => 'req-${n++}',
      );
      await w.load();
      w.currentTableId = 't1';
      final item = _combo();
      w.addToDraft(item, comboPicks: comboPicksFor(item.comboSlots, {3: 'p-fanta'}));
      final r = await w.send();
      expect(r.error, WaiterError.validation);
      expect(r.message, '"Kombo 1": tugagan: Fanta. Boshqasini tanlang');
      expect(w.draftLocked, isFalse);
      expect((bodies.single['lines'] as List).single['combo_picks'], [
        {'slot_no': 2, 'product_id': 'p-fri'},
        {'slot_no': 3, 'product_id': 'p-fanta'},
      ]);

      reject = false;
      final ok = await w.send();
      expect(ok.ok, isTrue);
      expect(w.order?.lines.single.price, 48000);
      expect(w.order?.lines.single.comboItems, ['Burger', 'Fri x2', 'Cola']);
      w.dispose();
    });
  });

  group('combo sheet', () {
    testWidgets('a stopped default with only paid swaps: nothing selected, Qo\'shish disabled until chosen', (
      tester,
    ) async {
      tester.view.physicalSize = const Size(1080, 2400);
      tester.view.devicePixelRatio = 3;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final slot = ComboSlot.fromJson({
        'slot_no': 3,
        'name': 'Ichimlik',
        'choices': [
          {'product_id': 'p-cola', 'name': 'Cola', 'is_default': true, 'available': false, 'stop_label': 'TUGADI'},
          {'product_id': 'p-fanta', 'name': 'Fanta', 'surcharge': 3000, 'available': true},
        ],
      });
      DishChoice? result;
      final item = _combo();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Builder(
              builder: (context) => Center(
                child: ElevatedButton(
                  onPressed: () async {
                    result = await showDishSheet(context, item: item, groups: const [], comboSlots: [slot]);
                  },
                  child: const Text('ochish'),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('ochish'));
      await tester.pumpAndSettle();

      // nothing preselected: the base price, a hint, and the button does nothing
      expect(find.text("Qo'shish · ${formatUzs(45000)} so'm"), findsOneWidget);
      expect(find.byKey(const Key('combo-missing')), findsOneWidget);
      expect(tester.widget<FilledButton>(find.byKey(const Key('dish-add'))).onPressed, isNull);
      await tester.tap(find.byKey(const Key('dish-add')));
      await tester.pumpAndSettle();
      expect(result, isNull);

      await tester.ensureVisible(find.byKey(const Key('combo-3-p-fanta')));
      await tester.tap(find.byKey(const Key('combo-3-p-fanta')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('combo-missing')), findsNothing);
      expect(find.text("Qo'shish · ${formatUzs(48000)} so'm"), findsOneWidget);
      await tester.tap(find.byKey(const Key('dish-add')));
      await tester.pumpAndSettle();
      expect(result!.comboPicks.map((p) => p.toRequest()).toList(), [
        {'slot_no': 3, 'product_id': 'p-fanta'},
      ]);
    });

    testWidgets('defaults preselected, a swap adds its surcharge, Qo\'shish returns the picks', (
      tester,
    ) async {
      tester.view.physicalSize = const Size(1080, 2400);
      tester.view.devicePixelRatio = 3;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      DishChoice? result;
      final item = _combo();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Builder(
              builder: (context) => Center(
                child: ElevatedButton(
                  onPressed: () async {
                    result = await showDishSheet(
                      context,
                      item: item,
                      groups: const [],
                      comboSlots: item.swappableSlots,
                    );
                  },
                  child: const Text('ochish'),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('ochish'));
      await tester.pumpAndSettle();

      expect(find.text('Ichimlik'), findsOneWidget);
      expect(find.text('Garnir × 2'), findsOneWidget);
      expect(find.text("+${formatUzs(3000)} so'm"), findsOneWidget);
      expect(find.text('TUGADI'), findsOneWidget);
      expect(find.text("Qo'shish · ${formatUzs(45000)} so'm"), findsOneWidget);

      // A stopped swap cannot be chosen.
      await tester.ensureVisible(find.byKey(const Key('combo-3-p-sprite')));
      await tester.tap(find.byKey(const Key('combo-3-p-sprite')));
      await tester.pumpAndSettle();
      expect(find.text("Qo'shish · ${formatUzs(45000)} so'm"), findsOneWidget);

      await tester.ensureVisible(find.byKey(const Key('combo-3-p-fanta')));
      await tester.tap(find.byKey(const Key('combo-3-p-fanta')));
      await tester.pumpAndSettle();
      expect(find.text("Qo'shish · ${formatUzs(48000)} so'm"), findsOneWidget);

      await tester.tap(find.byKey(const Key('dish-add')));
      await tester.pumpAndSettle();
      expect(result, isNotNull);
      expect(result!.qty, 1);
      expect(result!.comboPicks.map((p) => p.toRequest()).toList(), [
        {'slot_no': 2, 'product_id': 'p-fri'},
        {'slot_no': 3, 'product_id': 'p-fanta'},
      ]);
    });
  });
}
