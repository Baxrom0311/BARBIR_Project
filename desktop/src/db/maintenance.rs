//! Database: maintenance operations (moved out of db/mod.rs).
#![allow(unused_imports)]
use super::*;

impl Database {
    /// Creates a hot SQLite backup with `VACUUM INTO` (Z-report, every 4 hours, before an update, "Zaxira" button).
    /// The copy is written as `.part`, checked with `PRAGMA integrity_check` and only then renamed, so a partial or
    /// damaged file never carries a backup name. When the setting `backup_dir2` is set (for example a USB drive) the
    /// finished backup is copied there as well; a failure of that second copy does not fail the backup.
    pub fn backup_database<P: AsRef<Path>>(&self, backup_dir: P) -> DbResult<PathBuf> {
        let _serial = crate::backup::lock_backups();
        let dir = backup_dir.as_ref();
        std::fs::create_dir_all(dir)?;
        let name = crate::backup::backup_file_name(Utc::now());
        let target = dir.join(&name);
        let part = dir.join(format!("{name}{}", crate::backup::PART_EXT));
        let _ = std::fs::remove_file(&part);
        let part_str = part.to_string_lossy().replace('\'', "''");
        let written = self.with_conn(|conn| {
            conn.execute(&format!("VACUUM INTO '{part_str}'"), [])?;
            Ok(())
        });
        if let Err(err) = written {
            let _ = std::fs::remove_file(&part);
            return Err(err);
        }
        if let Err(reason) = crate::backup::verify_db_file(&part) {
            let _ = std::fs::remove_file(&part);
            return Err(DbError::Validation(format!("Zaxira nusxasi tekshiruvdan o'tmadi: {reason}")));
        }
        let finished = crate::fsutil::sync_file(&part).and_then(|_| std::fs::rename(&part, &target));
        if let Err(err) = finished {
            let _ = std::fs::remove_file(&part);
            return Err(err.into());
        }
        let _ = self.set_setting(crate::backup::SETTING_LAST_BACKUP_AT, &now_iso());
        let _ = self.maintenance_optimize();
        crate::backup::prune_dir_unlocked(dir, Utc::now());

        let dir2 = self
            .get_setting(crate::backup::SETTING_BACKUP_DIR2)
            .ok()
            .flatten()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        if let Some(dir2) = dir2 {
            match crate::backup::copy_to_secondary(&target, Path::new(&dir2)) {
                Ok(()) => {
                    let _ = self.set_setting(crate::backup::SETTING_LAST_BACKUP2_ERROR, "");
                }
                Err(err) => {
                    tracing::warn!(error = %err, folder = %dir2, "Ikkinchi zaxira papkasiga nusxalab bo'lmadi");
                    let _ = self.set_setting(crate::backup::SETTING_LAST_BACKUP2_ERROR, &err.to_string());
                }
            }
        }
        Ok(target)
    }

    /// Runs SQLite `PRAGMA quick_check` on startup to verify offline database integrity.
    pub fn check_integrity(&self) -> DbResult<bool> {
        self.with_conn(|conn| {
            let result: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            Ok(result.eq_ignore_ascii_case("ok"))
        })
    }

    /// Verifies that the FTS5 index row count matches `products`; rebuilds FTS5 automatically if drifted.
    pub fn ensure_fts5_healthy(&self) -> DbResult<bool> {
        self.with_conn(|conn| {
            let prod_count: i64 = conn.query_row("SELECT COUNT(*) FROM products", [], |r| r.get(0))?;
            let fts_count: i64 = conn
                .query_row("SELECT COUNT(*) FROM products_fts", [], |r| r.get(0))
                .unwrap_or(-1);
            if prod_count != fts_count {
                conn.execute("INSERT INTO products_fts(products_fts) VALUES('rebuild')", [])?;
                return Ok(true);
            }
            Ok(false)
        })
    }

    /// Keeps SQLite WAL bounded and query planner statistics fresh (called on Z-report & backups).
    pub fn maintenance_optimize(&self) -> DbResult<()> {
        self.with_conn(|conn| {
            let _ = conn.execute_batch(
                "
                PRAGMA wal_checkpoint(PASSIVE);
                PRAGMA incremental_vacuum(200);
                PRAGMA optimize;
                ",
            );
            Ok(())
        })
    }

    /// Seeds initial beverage/grocery sample products in unit tests ONLY.
    #[cfg(test)]
    pub fn seed_demo_data_if_empty(&self) -> DbResult<()> {
        let existing_count = self.with_conn(|conn| {
            let c: i64 = conn.query_row("SELECT COUNT(*) FROM products", [], |r| r.get(0))?;
            Ok(c)
        })?;
        if existing_count > 0 {
            return Ok(());
        }

        let demo_products = vec![
            products::UpsertProductInput {
                id: None,
                name: "Fanta Apelsin 1.5L".into(),
                barcode: "4780012345678".into(),
                pack_barcode: Some("4780012345679".into()),
                category: "Ichimliklar".into(),
                pack_qty: 6,
                stock_qty: 38, // 6 blok + 2 dona
                min_stock_qty: 12,
                cost_price: 9_000,
                sale_price: 11_000,
                pack_sale_price: Some(63_000),
                is_marked: true,
            },
            products::UpsertProductInput {
                id: None,
                name: "Coca-Cola 1.5L".into(),
                barcode: "478000123402".into(),
                pack_barcode: Some("478000123403".into()),
                category: "Ichimliklar".into(),
                pack_qty: 6,
                stock_qty: 54, // 9 blok
                min_stock_qty: 12,
                cost_price: 10_500,
                sale_price: 13_000,
                pack_sale_price: Some(75_000),
                is_marked: true,
            },
            products::UpsertProductInput {
                id: None,
                name: "Hydrolife 0.5L".into(),
                barcode: "4780098765432".into(),
                pack_barcode: Some("4780098765433".into()),
                category: "Suv".into(),
                pack_qty: 12,
                stock_qty: 16, // 1 blok + 4 dona (Kam!)
                min_stock_qty: 24,
                cost_price: 2_200,
                sale_price: 3_000,
                pack_sale_price: Some(36_000),
                is_marked: true,
            },
            products::UpsertProductInput {
                id: None,
                name: "Flash Up 0.45L".into(),
                barcode: "4780055512345".into(),
                pack_barcode: Some("4780055512346".into()),
                category: "Energetik".into(),
                pack_qty: 24,
                stock_qty: 240, // 10 blok
                min_stock_qty: 24,
                cost_price: 7_000,
                sale_price: 9_500,
                pack_sale_price: Some(228_000),
                is_marked: true,
            },
            products::UpsertProductInput {
                id: None,
                name: "Lipton Ice Tea 1L".into(),
                barcode: "4780077788899".into(),
                pack_barcode: Some("4780077788890".into()),
                category: "Ichimliklar".into(),
                pack_qty: 12,
                stock_qty: 0, // Tugagan!
                min_stock_qty: 12,
                cost_price: 7_800,
                sale_price: 10_000,
                pack_sale_price: Some(120_000),
                is_marked: false,
            },
            products::UpsertProductInput {
                id: None,
                name: "Pepsi 1.5L".into(),
                barcode: "4780011223344".into(),
                pack_barcode: Some("4780011223345".into()),
                category: "Ichimliklar".into(),
                pack_qty: 6,
                stock_qty: 42,
                min_stock_qty: 12,
                cost_price: 9_800,
                sale_price: 12_500,
                pack_sale_price: Some(72_000),
                is_marked: true,
            },
            products::UpsertProductInput {
                id: None,
                name: "Paket (katta)".into(),
                barcode: "200000000001".into(),
                pack_barcode: None,
                category: "Qo'shimcha".into(),
                pack_qty: 1,
                stock_qty: 500,
                min_stock_qty: 50,
                cost_price: 200,
                sale_price: 500,
                pack_sale_price: None,
                is_marked: false,
            },
            products::UpsertProductInput {
                id: None,
                name: "Stakan bir martalik".into(),
                barcode: "200000000002".into(),
                pack_barcode: None,
                category: "Qo'shimcha".into(),
                pack_qty: 50,
                stock_qty: 300,
                min_stock_qty: 50,
                cost_price: 150,
                sale_price: 500,
                pack_sale_price: Some(20_000),
                is_marked: false,
            },
        ];

        for item in demo_products {
            self.upsert_product(item)?;
        }

        // Seed default supplier
        self.create_supplier_with_deadline("Coca-Cola Bottlers Tashkent", "+998 71 200 10 10", "Asosiy ichimlik yetkazib beruvchi", 0, "")?;
        self.create_supplier_with_deadline("Hydrolife Distribyutor", "+998 90 123 45 67", "Suv va choylar", 0, "")?;

        // Ensure an open shift exists for the shop owner
        self.ensure_open_shift("Do'kon egasi", 500_000)?;
        Ok(())
    }

    /// Safely wipes ALL business tables (products, sales, intakes, writeoffs, shifts,
    /// suppliers, sync outbox, crash logs) back to a spotless ZERO state while preserving
    /// store `settings` (store name, owner, PIN, printer, theme) and creating a safety backup first.
    pub fn reset_all_business_data(&self, backup_dir: Option<&Path>) -> DbResult<()> {
        self.reset_business_data_guarded(backup_dir, true)
    }

    /// Events not yet delivered to the server (`pending` and `failed`): a reset would lose them for good.
    pub fn unsent_outbox_count(&self) -> DbResult<i64> {
        self.with_conn(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM sync_outbox WHERE status <> 'synced'", [], |r| r.get(0))?)
        })
    }

    /// The reset used by the "Bazani nolga tushirish" button. It is refused when the safety backup could not be
    /// made, and (unless `allow_losing_unsent`) while events are still waiting to be sent to the server.
    pub fn reset_business_data_guarded(&self, backup_dir: Option<&Path>, allow_losing_unsent: bool) -> DbResult<()> {
        if !allow_losing_unsent {
            let unsent = self.unsent_outbox_count()?;
            if unsent > 0 {
                return Err(DbError::Validation(format!("yuborilmagan {unsent} ta hodisa yo'qoladi")));
            }
        }
        if let Some(dir) = backup_dir {
            self.backup_database(dir)
                .map_err(|e| DbError::Validation(format!("zaxira yaratilmadi, tozalash bekor qilindi ({e})")))?;
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute_batch(
                "
                DELETE FROM cafe_order_lines;
                DELETE FROM cafe_orders;
                DELETE FROM cafe_product_modifier_groups;
                DELETE FROM cafe_modifier_options;
                DELETE FROM cafe_modifier_groups;
                DELETE FROM cafe_menu_items;
                DELETE FROM cafe_recipes;
                DELETE FROM cafe_recipe_usage;
                DELETE FROM cafe_config_versions;
                DELETE FROM cafe_waiter_requests;
                DELETE FROM cafe_open_order_lines;
                DELETE FROM cafe_open_orders;
                DELETE FROM cafe_prep_tickets;
                DELETE FROM sale_items;
                DELETE FROM sold_markings;
                DELETE FROM remote_markings;
                DELETE FROM sales;
                DELETE FROM stock_intakes;
                DELETE FROM stock_writeoffs;
                DELETE FROM held_carts;
                DELETE FROM cart_removals;
                DELETE FROM quick_items;
                DELETE FROM quick_groups;
                DELETE FROM cash_ops;
                DELETE FROM shifts;
                DELETE FROM customer_debt_txs;
                DELETE FROM customers;
                DELETE FROM supplier_transactions;
                DELETE FROM suppliers;
                DELETE FROM products;
                DELETE FROM sync_outbox;
                DELETE FROM crash_logs;
                DELETE FROM processed_mobile_events;
                ",
            )?;
            tx.commit()?;
            Ok(())
        })?;

        Ok(())
    }
}
