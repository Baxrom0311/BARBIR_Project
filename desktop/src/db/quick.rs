//! Quick products: the owner groups everyday products into sections (Sut, Non, Kokatlar, Paketlar ...), the cashier
//! taps a section and then a product. Every change queues the whole layout as one `quick_products` event (same
//! transaction), so the cloud, the web panel and the other kassas of the shop share it (db/profile_sync.rs).
#![allow(unused_imports)]
use super::*;
use rusqlite::{params, OptionalExtension};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickGroup {
    pub id: String,
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickItem {
    pub product_id: String,
    pub name: String,
    pub barcode: String,
    pub sale_price: i64,
    pub is_weighed: bool,
    /// `dona`, `kg`, `litr` or `metr`.
    pub unit: String,
}

impl QuickItem {
    pub fn unit_code(&self) -> &'static str {
        crate::weight::unit_of(self.is_weighed, &self.unit)
    }
}

impl Database {
    pub fn list_quick_groups(&self) -> DbResult<Vec<QuickGroup>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT g.id, g.name, (SELECT COUNT(*) FROM quick_items i JOIN products p ON p.id = i.product_id
                                        WHERE i.group_id = g.id AND p.is_active = 1)
                 FROM quick_groups g ORDER BY g.position, g.name COLLATE NOCASE",
            )?;
            let rows = stmt
                .query_map([], |r| Ok(QuickGroup { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? }))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn create_quick_group(&self, name: &str) -> DbResult<String> {
        let name = crate::validation::validate_entity_name(name, "Bo'lim nomi", 2, 40)?;
        let id = new_id();
        self.with_conn(|conn| {
            let dup: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM quick_groups WHERE name = ?1 COLLATE NOCASE)",
                params![name],
                |r| r.get(0),
            )?;
            if dup {
                return Err(DbError::Validation("Bunday bo'lim allaqachon bor".into()));
            }
            let count: i64 = conn.query_row("SELECT COUNT(*) FROM quick_groups", [], |r| r.get(0))?;
            if count >= 12 {
                return Err(DbError::Validation("Bo'limlar soni 12 tadan oshmasligi kerak".into()));
            }
            let pos: i64 = conn.query_row("SELECT COALESCE(MAX(position), 0) + 1 FROM quick_groups", [], |r| r.get(0))?;
            let tx = conn.transaction()?;
            tx.execute("INSERT INTO quick_groups (id, name, position) VALUES (?1, ?2, ?3)", params![id, name, pos])?;
            super::profile_sync::enqueue_quick_products(&tx)?;
            tx.commit()?;
            Ok(())
        })?;
        Ok(id)
    }

    pub fn rename_quick_group(&self, id: &str, name: &str) -> DbResult<()> {
        let name = crate::validation::validate_entity_name(name, "Bo'lim nomi", 2, 40)?;
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let n = tx.execute("UPDATE quick_groups SET name = ?1 WHERE id = ?2", params![name, id])?;
            if n == 0 {
                return Err(DbError::NotFound("Bo'lim topilmadi".into()));
            }
            super::profile_sync::enqueue_quick_products(&tx)?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn delete_quick_group(&self, id: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM quick_items WHERE group_id = ?1", params![id])?;
            if tx.execute("DELETE FROM quick_groups WHERE id = ?1", params![id])? > 0 {
                super::profile_sync::enqueue_quick_products(&tx)?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Moves a section one step up (`-1`) or down (`+1`) in the order the cashier sees.
    pub fn move_quick_group(&self, id: &str, delta: i32) -> DbResult<()> {
        let groups = self.list_quick_groups()?;
        let Some(i) = groups.iter().position(|g| g.id == id) else { return Ok(()) };
        let j = i as i64 + delta as i64;
        if j < 0 || j >= groups.len() as i64 {
            return Ok(());
        }
        let mut order: Vec<&str> = groups.iter().map(|g| g.id.as_str()).collect();
        order.swap(i, j as usize);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for (pos, gid) in order.iter().enumerate() {
                tx.execute("UPDATE quick_groups SET position = ?1 WHERE id = ?2", params![pos as i64, gid])?;
            }
            super::profile_sync::enqueue_quick_products(&tx)?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn add_quick_item(&self, group_id: &str, product_id: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let known: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM quick_groups WHERE id = ?1)", params![group_id], |r| r.get(0))?;
            let product: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![product_id], |r| r.get(0))?;
            if !known || !product {
                return Err(DbError::NotFound("Bo'lim yoki tovar topilmadi".into()));
            }
            let pos: i64 = conn.query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM quick_items WHERE group_id = ?1",
                params![group_id],
                |r| r.get(0),
            )?;
            let tx = conn.transaction()?;
            let added = tx.execute(
                "INSERT OR IGNORE INTO quick_items (group_id, product_id, position) VALUES (?1, ?2, ?3)",
                params![group_id, product_id, pos],
            )?;
            if added > 0 {
                super::profile_sync::enqueue_quick_products(&tx)?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn remove_quick_item(&self, group_id: &str, product_id: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            if tx.execute("DELETE FROM quick_items WHERE group_id = ?1 AND product_id = ?2", params![group_id, product_id])? > 0 {
                super::profile_sync::enqueue_quick_products(&tx)?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Moves a product inside its section to `to_index` (0-based, counted among ALL rows of the section) and
    /// renumbers the section 0..n so the order the cashier sees is exactly the order the owner left.
    pub fn move_quick_item_to(&self, group_id: &str, product_id: &str, to_index: usize) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut order: Vec<String> = {
                let mut stmt = tx.prepare("SELECT product_id FROM quick_items WHERE group_id = ?1 ORDER BY position, rowid")?;
                let rows = stmt.query_map(params![group_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let Some(from) = order.iter().position(|p| p == product_id) else {
                return Err(DbError::NotFound("Tovar bu bo'limda yo'q".into()));
            };
            let moved = order.remove(from);
            order.insert(to_index.min(order.len()), moved);
            for (pos, pid) in order.iter().enumerate() {
                tx.execute(
                    "UPDATE quick_items SET position = ?1 WHERE group_id = ?2 AND product_id = ?3",
                    params![pos as i64, group_id, pid],
                )?;
            }
            super::profile_sync::enqueue_quick_products(&tx)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Active products of a section, in the owner's order.
    pub fn list_quick_items(&self, group_id: &str) -> DbResult<Vec<QuickItem>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT p.id, p.name, p.barcode, p.sale_price, p.is_weighed, p.unit
                 FROM quick_items i JOIN products p ON p.id = i.product_id
                 WHERE i.group_id = ?1 AND p.is_active = 1 ORDER BY i.position, p.name COLLATE NOCASE",
            )?;
            let rows = stmt
                .query_map(params![group_id], |r| {
                    Ok(QuickItem {
                        product_id: r.get(0)?,
                        name: r.get(1)?,
                        barcode: r.get(2)?,
                        sale_price: r.get(3)?,
                        is_weighed: r.get::<_, i64>(4)? != 0,
                        unit: r.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}
