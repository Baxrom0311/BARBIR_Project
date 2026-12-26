import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/state/app_controller.dart';
import '../../models/reorder.dart';

/// Buyurtma ro'yxati: products at or below their minimal stock, with the suggested order.
class ReorderScreen extends StatelessWidget {
  const ReorderScreen({super.key, required this.controller});

  final AppController controller;

  Future<void> _copy(BuildContext context, List<ReorderItem> items) async {
    final messenger = ScaffoldMessenger.of(context);
    await Clipboard.setData(ClipboardData(text: reorderText(items)));
    messenger.showSnackBar(
      const SnackBar(content: Text("Ro'yxat nusxalandi ✓")),
    );
  }

  @override
  Widget build(BuildContext context) {
    final items = reorderList(controller.products);
    return Scaffold(
      appBar: AppBar(
        title: const Text(
          "Buyurtma ro'yxati",
          style: TextStyle(fontSize: 20, fontWeight: FontWeight.w900),
        ),
        actions: [
          TextButton.icon(
            onPressed: items.isEmpty ? null : () => _copy(context, items),
            icon: const Icon(Icons.copy, size: 18),
            label: const Text('Nusxalash'),
          ),
        ],
      ),
      body: items.isEmpty
          ? const Center(
              child: Padding(
                padding: EdgeInsets.all(24),
                child: Text(
                  "Hozircha buyurtma kerak emas. Tovarda 'Minimal qoldiq' belgilang.",
                  textAlign: TextAlign.center,
                ),
              ),
            )
          : ListView.separated(
              padding: const EdgeInsets.all(16),
              itemCount: items.length,
              separatorBuilder: (_, _) => const Divider(height: 1),
              itemBuilder: (_, i) {
                final it = items[i];
                final pq = it.product.packQty;
                return ListTile(
                  contentPadding: EdgeInsets.zero,
                  title: Text(
                    it.product.name,
                    style: const TextStyle(fontWeight: FontWeight.w800),
                  ),
                  subtitle: Text(
                    'Qoldiq: ${it.product.stockLabel}\n'
                    'Yetishmaydi: ${formatBlokDona(it.shortage, pq)}',
                  ),
                  isThreeLine: true,
                  trailing: Text(
                    'Buyurtma:\n${formatBlokDona(it.suggested, pq)}',
                    textAlign: TextAlign.right,
                    style: const TextStyle(fontWeight: FontWeight.w800),
                  ),
                );
              },
            ),
    );
  }
}
