import 'package:flutter/material.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../models/cafe_waiter.dart';

/// What the waiter picked in the dish sheet.
class DishChoice {
  const DishChoice({
    required this.modifiers,
    required this.note,
    required this.qty,
  });

  final List<ModifierOption> modifiers;
  final String note;
  final int qty;
}

/// Builds the line note from the quick chips and the free text ("piyozsiz, achchiq, kam tuz").
String composeDishNote(Set<String> chips, String free) {
  final parts = <String>[
    for (final c in kWaiterNoteChips)
      if (chips.contains(c)) c,
    if (free.trim().isNotEmpty) free.trim(),
  ];
  return parts.join(', ');
}

/// Bottom sheet for one dish: modifier groups (min/max enforced), note chips, free note and quantity.
/// Returns null when dismissed.
Future<DishChoice?> showDishSheet(
  BuildContext context, {
  required CafeMenuItem item,
  required List<ModifierGroup> groups,
}) {
  return showModalBottomSheet<DishChoice>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    showDragHandle: true,
    builder: (_) => _DishSheet(item: item, groups: groups),
  );
}

class _DishSheet extends StatefulWidget {
  const _DishSheet({required this.item, required this.groups});

  final CafeMenuItem item;
  final List<ModifierGroup> groups;

  @override
  State<_DishSheet> createState() => _DishSheetState();
}

class _DishSheetState extends State<_DishSheet> {
  final Map<String, Set<String>> _selected = {};
  final Set<String> _chips = {};
  final TextEditingController _noteCtrl = TextEditingController();
  int _qty = 1;
  bool _triedSubmit = false;

  @override
  void dispose() {
    _noteCtrl.dispose();
    super.dispose();
  }

  Set<String> _sel(String groupId) => _selected.putIfAbsent(groupId, () => <String>{});

  void _toggle(ModifierGroup g, ModifierOption o) {
    final sel = _sel(g.id);
    setState(() {
      if (sel.contains(o.productId)) {
        sel.remove(o.productId);
      } else if (g.isSingle) {
        sel
          ..clear()
          ..add(o.productId);
      } else if (sel.length < g.maxAllowed) {
        sel.add(o.productId);
      }
    });
  }

  List<ModifierOption> get _chosen => [
    for (final g in widget.groups)
      for (final o in g.options)
        if (_selected[g.id]?.contains(o.productId) ?? false) o,
  ];

  int get _unitPrice => widget.item.price + _chosen.fold<int>(0, (s, o) => s + o.price);

  void _submit() {
    final err = validateModifierSelection(widget.groups, _selected);
    if (err != null) {
      setState(() => _triedSubmit = true);
      return;
    }
    Navigator.of(context).pop(
      DishChoice(
        modifiers: _chosen,
        note: composeDishNote(_chips, _noteCtrl.text),
        qty: _qty,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final err = validateModifierSelection(widget.groups, _selected);
    final bottomInset = MediaQuery.of(context).viewInsets.bottom;
    return Padding(
      padding: EdgeInsets.only(bottom: bottomInset),
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: MediaQuery.of(context).size.height * 0.88,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      widget.item.name,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w900),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Text(
                    "${formatUzs(widget.item.price)} so'm",
                    style: TextStyle(
                      fontSize: 14,
                      fontWeight: FontWeight.w700,
                      color: muted,
                      fontFeatures: const [FontFeature.tabularFigures()],
                    ),
                  ),
                ],
              ),
            ),
            Flexible(
              child: ListView(
                shrinkWrap: true,
                padding: const EdgeInsets.symmetric(horizontal: 16),
                children: [
                  for (final g in widget.groups) ...[
                    _GroupHeader(
                      group: g,
                      error: _triedSubmit ? g.validate(_selected[g.id]?.length ?? 0) : null,
                    ),
                    for (final o in g.options)
                      _OptionTile(
                        key: Key('mod-${g.id}-${o.productId}'),
                        option: o,
                        single: g.isSingle,
                        selected: _selected[g.id]?.contains(o.productId) ?? false,
                        enabled: g.isSingle ||
                            (_selected[g.id]?.contains(o.productId) ?? false) ||
                            (_selected[g.id]?.length ?? 0) < g.maxAllowed,
                        onTap: () => _toggle(g, o),
                      ),
                    const SizedBox(height: 10),
                  ],
                  const Text(
                    'Izoh',
                    style: TextStyle(fontSize: 14, fontWeight: FontWeight.w800),
                  ),
                  const SizedBox(height: 6),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      for (final chip in kWaiterNoteChips)
                        FilterChip(
                          key: Key('note-chip-$chip'),
                          label: Text(chip),
                          selected: _chips.contains(chip),
                          materialTapTargetSize: MaterialTapTargetSize.padded,
                          selectedColor: BariBizColors.omborOrange.withValues(alpha: 0.18),
                          onSelected: (on) => setState(() {
                            if (on) {
                              _chips.add(chip);
                            } else {
                              _chips.remove(chip);
                            }
                          }),
                        ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  TextField(
                    key: const Key('dish-note'),
                    controller: _noteCtrl,
                    maxLength: 120,
                    textInputAction: TextInputAction.done,
                    decoration: const InputDecoration(
                      hintText: 'Boshqa izoh (ixtiyoriy)',
                      isDense: true,
                      counterText: '',
                    ),
                  ),
                  const SizedBox(height: 12),
                ],
              ),
            ),
            const Divider(height: 1),
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 10, 16, 12),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (_triedSubmit && err != null)
                    Padding(
                      padding: const EdgeInsets.only(bottom: 8),
                      child: Text(
                        err,
                        style: const TextStyle(
                          color: BariBizColors.danger,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                    ),
                  Row(
                    children: [
                      WaiterQtyButtons(
                        keyPrefix: 'dish-qty',
                        value: _qty,
                        onChanged: (v) => setState(() => _qty = v),
                      ),
                      const SizedBox(width: 12),
                      Expanded(
                        child: FilledButton(
                          key: const Key('dish-add'),
                          style: FilledButton.styleFrom(
                            backgroundColor: err == null
                                ? BariBizColors.omborOrange
                                : BariBizColors.lightTextMuted,
                            foregroundColor: Colors.white,
                            minimumSize: const Size.fromHeight(52),
                            shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(14),
                            ),
                          ),
                          onPressed: _submit,
                          child: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: Text(
                              "Qo'shish · ${formatUzs(_unitPrice * _qty)} so'm",
                              style: const TextStyle(
                                fontWeight: FontWeight.w900,
                                fontSize: 15,
                                fontFeatures: [FontFeature.tabularFigures()],
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _GroupHeader extends StatelessWidget {
  const _GroupHeader({required this.group, this.error});

  final ModifierGroup group;
  final String? error;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    return Padding(
      padding: const EdgeInsets.only(top: 6, bottom: 4),
      child: Row(
        children: [
          Expanded(
            child: Text(
              group.name.isEmpty ? "Qo'shimcha" : group.name,
              style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w800),
            ),
          ),
          Text(
            group.ruleLabel,
            style: TextStyle(
              fontSize: 11.5,
              fontWeight: FontWeight.w700,
              color: error != null
                  ? BariBizColors.danger
                  : (group.isRequired ? BariBizColors.omborOrange : muted),
            ),
          ),
        ],
      ),
    );
  }
}

class _OptionTile extends StatelessWidget {
  const _OptionTile({
    super.key,
    required this.option,
    required this.single,
    required this.selected,
    required this.enabled,
    required this.onTap,
  });

  final ModifierOption option;
  final bool single;
  final bool selected;
  final bool enabled;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final icon = single
        ? (selected ? Icons.radio_button_checked_rounded : Icons.radio_button_off_rounded)
        : (selected ? Icons.check_box_rounded : Icons.check_box_outline_blank_rounded);
    return Opacity(
      opacity: enabled ? 1 : 0.45,
      child: InkWell(
        borderRadius: BorderRadius.circular(12),
        onTap: enabled ? onTap : null,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 48),
          child: Row(
            children: [
              Icon(icon, color: selected ? BariBizColors.omborOrange : muted),
              const SizedBox(width: 12),
              Expanded(
                child: Text(
                  option.name,
                  style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
                ),
              ),
              if (option.price != 0)
                Text(
                  "+${formatUzs(option.price)} so'm",
                  style: TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w700,
                    color: muted,
                    fontFeatures: const [FontFeature.tabularFigures()],
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Compact `[-] n [+]` with 48 px buttons.
class WaiterQtyButtons extends StatelessWidget {
  const WaiterQtyButtons({
    super.key,
    required this.keyPrefix,
    required this.value,
    required this.onChanged,
    this.min = 1,
    this.max = 99,
  });

  final String keyPrefix;
  final int value;
  final ValueChanged<int> onChanged;
  final int min;
  final int max;

  @override
  Widget build(BuildContext context) {
    final surface = Theme.of(context).colorScheme.surfaceContainerHigh;
    Widget btn(String suffix, IconData icon, VoidCallback? onTap) => SizedBox(
      width: 48,
      height: 48,
      child: Material(
        color: surface,
        borderRadius: BorderRadius.circular(12),
        child: InkWell(
          key: Key('$keyPrefix-$suffix'),
          borderRadius: BorderRadius.circular(12),
          onTap: onTap,
          child: Icon(icon, size: 24),
        ),
      ),
    );
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        btn('minus', Icons.remove_rounded, value > min ? () => onChanged(value - 1) : null),
        SizedBox(
          width: 40,
          child: Text(
            '$value',
            key: Key('$keyPrefix-value'),
            textAlign: TextAlign.center,
            style: const TextStyle(
              fontSize: 18,
              fontWeight: FontWeight.w900,
              fontFeatures: [FontFeature.tabularFigures()],
            ),
          ),
        ),
        btn('plus', Icons.add_rounded, value < max ? () => onChanged(value + 1) : null),
      ],
    );
  }
}
