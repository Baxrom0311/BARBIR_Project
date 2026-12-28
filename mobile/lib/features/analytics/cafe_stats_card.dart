import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/services/cafe_stats_api.dart';
import '../../core/state/app_controller.dart';
import 'analytics_format.dart';
import 'analytics_widgets.dart';

/// Owner "Tahlil" tab, cafe / fast-food shops only: orders, average check, service charge, order types,
/// busiest hours, TOP dishes and kitchen ticket failures from `GET /api/v1/cafe/stats`.
/// An old server (404) hides the card completely.
class CafeStatsCard extends StatefulWidget {
  const CafeStatsCard({super.key, required this.controller});
  final AppController controller;

  @override
  State<CafeStatsCard> createState() => CafeStatsCardState();
}

class CafeStatsCardState extends State<CafeStatsCard> {
  int _days = 1; // 1 = Bugun, 7, 30
  bool _loading = false;
  bool _unsupported = false;
  String? _error;
  CafeStats? _stats;

  @override
  void initState() {
    super.initState();
    unawaited(reload());
  }

  Future<void> reload() async {
    if (_loading) return;
    setState(() {
      _loading = true;
      _error = null;
    });
    final days = _days;
    final r = await widget.controller.fetchCafeStats(days: days);
    if (!mounted || days != _days) return;
    setState(() {
      _loading = false;
      _unsupported = r.unsupported;
      if (r.stats != null) {
        _stats = r.stats;
      } else if (!r.unsupported) {
        _error = r.error;
      }
    });
  }

  void _select(int days) {
    if (days == _days) return;
    setState(() {
      _days = days;
      _loading = false;
    });
    unawaited(reload());
  }

  @override
  Widget build(BuildContext context) {
    if (_unsupported) return const SizedBox.shrink();
    final muted = Theme.of(context).colorScheme.onSurfaceVariant;
    final s = _stats;
    return Container(
      padding: const EdgeInsets.fromLTRB(12, 10, 12, 12),
      decoration: cardDecoration(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(Icons.restaurant_rounded, size: 18),
              const SizedBox(width: 6),
              const Expanded(
                child: Text('Kafe', style: TextStyle(fontSize: 16, fontWeight: FontWeight.w900)),
              ),
              SegmentedButton<int>(
                showSelectedIcon: false,
                style: const ButtonStyle(visualDensity: VisualDensity.compact),
                segments: const [
                  ButtonSegment(value: 1, label: Text('Bugun')),
                  ButtonSegment(value: 7, label: Text('7 kun')),
                  ButtonSegment(value: 30, label: Text('30 kun')),
                ],
                selected: {_days},
                onSelectionChanged: (v) => _select(v.first),
              ),
            ],
          ),
          if (_loading)
            const Padding(
              padding: EdgeInsets.only(top: 8),
              child: LinearProgressIndicator(minHeight: 3),
            ),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(_error!, style: const TextStyle(color: Colors.redAccent, fontSize: 12)),
            ),
          if (s != null) ...[
            const SizedBox(height: 10),
            Row(
              children: [
                Expanded(child: StatTile('Buyurtmalar', '${s.orders}', hint: "o'rtacha ${fmtNum(s.avgItemsPerOrder)} taom")),
                const SizedBox(width: 8),
                Expanded(child: StatTile("O'rtacha chek", fmtSom(s.avgCheckUzs))),
              ],
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(child: StatTile('Tushum', fmtSom(s.revenueUzs), hint: 'foyda ${fmtSom(s.profitUzs)}')),
                const SizedBox(width: 8),
                Expanded(child: StatTile('Xizmat haqi', fmtSom(s.serviceChargeUzs))),
              ],
            ),
            const SizedBox(height: 10),
            _ShareLine('Shu yerda', s.dineIn, s.share(s.dineIn)),
            _ShareLine('Olib ketish', s.takeaway, s.share(s.takeaway)),
            _ShareLine('Yetkazish', s.delivery, s.share(s.delivery)),
            const SizedBox(height: 8),
            _HourlyBars(s.hourly),
            const SizedBox(height: 4),
            Text(
              [
                if (s.peakHour != null) "Eng gavjum soat: ${s.peakHour.toString().padLeft(2, '0')}:00",
                if (s.kitchenFailed > 0) 'Oshxona cheki chiqmagan: ${s.kitchenFailed} ta',
              ].join(' · '),
              style: TextStyle(
                fontSize: 12,
                color: s.kitchenFailed > 0 ? Colors.redAccent : muted,
                fontWeight: s.kitchenFailed > 0 ? FontWeight.w700 : FontWeight.w400,
              ),
            ),
            if (s.topDishes.isNotEmpty) ...[
              const SizedBox(height: 10),
              const Text('TOP taomlar', style: TextStyle(fontSize: 13, fontWeight: FontWeight.w800)),
              const SizedBox(height: 4),
              for (var i = 0; i < s.topDishes.length; i++)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 3),
                  child: Row(
                    children: [
                      SizedBox(width: 22, child: Text('${i + 1}', style: TextStyle(color: muted, fontSize: 12))),
                      Expanded(
                        child: Text(
                          s.topDishes[i].name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontWeight: FontWeight.w600),
                        ),
                      ),
                      Text('${s.topDishes[i].qty} ta', style: TextStyle(color: muted, fontSize: 12)),
                      const SizedBox(width: 10),
                      Text(
                        fmtSom(s.topDishes[i].revenueUzs),
                        style: const TextStyle(fontWeight: FontWeight.w800),
                      ),
                    ],
                  ),
                ),
            ] else if (s.orders == 0)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text("Bu davrda buyurtmalar yo'q", style: TextStyle(color: muted, fontSize: 12)),
              ),
          ],
        ],
      ),
    );
  }
}

class _ShareLine extends StatelessWidget {
  const _ShareLine(this.label, this.count, this.share);
  final String label;
  final int count;
  final double share;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        children: [
          SizedBox(width: 90, child: Text(label, style: const TextStyle(fontSize: 13))),
          Expanded(
            child: ClipRRect(
              borderRadius: BorderRadius.circular(4),
              child: LinearProgressIndicator(value: share, minHeight: 8),
            ),
          ),
          SizedBox(
            width: 80,
            child: Text(
              '$count · ${(share * 100).round()}%',
              textAlign: TextAlign.right,
              style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700),
            ),
          ),
        ],
      ),
    );
  }
}

class _HourlyBars extends StatelessWidget {
  const _HourlyBars(this.hourly);
  final List<int> hourly;

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final maxN = hourly.fold<int>(0, (m, n) => n > m ? n : m);
    return SizedBox(
      height: 64,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.end,
        children: [
          for (var h = 0; h < hourly.length; h++)
            Expanded(
              child: Column(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  Container(
                    height: maxN == 0 ? 2 : 2 + 44 * hourly[h] / maxN,
                    margin: const EdgeInsets.symmetric(horizontal: 1),
                    decoration: BoxDecoration(
                      color: hourly[h] > 0 ? cs.primary : cs.outlineVariant,
                      borderRadius: BorderRadius.circular(2),
                    ),
                  ),
                  SizedBox(
                    height: 14,
                    child: h % 6 == 0
                        ? Text('$h', style: TextStyle(fontSize: 9, color: cs.onSurfaceVariant))
                        : null,
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}
