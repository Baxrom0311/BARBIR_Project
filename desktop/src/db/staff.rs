//! Staff accounts (personal PINs), per-cashier shifts, cash moving between shifts and the owner's handover.
//!
//! Rules this module enforces (the UI only asks, the database decides):
//! * a PIN identifies exactly one person, so no two active staff can share a PIN;
//! * every cashier has at most one open shift and sales/refunds/cash operations land in THAT shift only;
//! * anybody can close a shift that is not theirs, but then it is marked "not counted" and "closed by", so the
//!   owner can tell it apart from a counted close;
//! * a closed shift waits for the owner ("pending") and, once accepted, never changes again.
#![allow(unused_imports)]
use super::sales::{shift_from_row, Shift, SHIFT_COLS};
use super::security::{hash_pin, pin_matches_hash};
use super::*;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

pub const ROLE_CASHIER: &str = "kassir";
pub const ROLE_WAREHOUSE: &str = "omborchi";
pub const ROLE_OWNER: &str = "egasi";
/// Fixed id of the shop owner's row (it mirrors the PIN stored for the app / Ombor unlock).
pub const OWNER_STAFF_ID: &str = "owner";
/// Setting key: a cash out/in above this amount (so'm) needs the owner's approval. 0 = never.
pub const SETTING_CASHOP_OWNER_LIMIT: &str = "cashop_owner_limit_uzs";
/// Default for [`SETTING_CASHOP_OWNER_LIMIT`]: generous, so it only stops a drawer-emptying mistake or theft.
pub const DEFAULT_CASHOP_OWNER_LIMIT_UZS: i64 = 50_000_000;
/// A new cashier may give at most this much discount (percent of the receipt) until the owner changes it.
pub const DEFAULT_MAX_DISCOUNT_PCT: i64 = 5;

/// `true` when `discount` (so'm) is within `pct` percent of `subtotal`. 100% or more means "no limit".
pub fn discount_within_limit(subtotal: i64, discount: i64, pct: i64) -> bool {
    if discount <= 0 || pct >= 100 {
        return true;
    }
    discount.saturating_mul(100) <= subtotal.saturating_mul(pct.max(0))
}

/// `true` when a cash out/in of `amount` (so'm) is above the owner limit and so needs the owner's PIN. `limit` 0 = no limit.
pub fn cashop_needs_owner(limit: i64, amount: i64) -> bool {
    limit > 0 && amount > limit
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staff {
    pub id: String,
    pub full_name: String,
    pub role: String,
    pub active: bool,
}

/// One entry of the owner's daily movement journal (Ombor -> Bosh sahifa).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub at: String,
    /// 0 intake (kirim), 1 write-off (chiqim), 2 refund (vozvrat)
    pub kind: i32,
    pub detail: String,
    pub who: String,
    pub amount_uzs: i64,
}

/// One line of a held receipt: enough to rebuild it from the live product row.
///
/// The cafe fields are written only when set, so a shop's held receipts (always empty there) serialize exactly as
/// before, and files written before these fields existed still load (`default`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldLine {
    pub product_id: String,
    pub sold_as_pack: bool,
    pub qty: i64,
    pub marking_code: Option<String>,
    /// Cafe: this line's dish note ("piyozsiz"), see `CartLine::note`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Cafe: the receipt's order type (`takeaway` / `delivery`), stored on the receipt's FIRST line only; empty =
    /// dine-in (the default). Kept with the lines so it follows the receipt when empty slots are dropped on restore.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub order_type: String,
    /// Cafe combo: the picked component per slot (empty = not a combo / default components).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub combo: Vec<crate::cafe::combos::ComboSlotPick>,
    /// Cafe delivery: the receipt's attached delivery details (phone, address, fee, payment), FIRST line only, like
    /// `order_type`. Absent everywhere else, so older files and shop receipts are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<crate::cafe::delivery::DeliveryInfo>,
    /// O'lcham / rang varianti of the line (absent for every other line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CashOp {
    pub id: String,
    pub shift_id: String,
    /// `out`, `in`, `transfer_out` or `transfer_in`.
    pub kind: String,
    pub amount_uzs: i64,
    pub reason: String,
    pub note: String,
    pub counterpart_shift_id: Option<String>,
    pub created_by: String,
    pub created_at: String,
}

fn staff_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Staff> {
    Ok(Staff { id: row.get(0)?, full_name: row.get(1)?, role: row.get(2)?, active: row.get::<_, i64>(3)? != 0 })
}

/// Queues the staff row (with its PIN hash, never a PIN) so the server and every other kassa have the same people.
fn emit_staff(conn: &Connection, id: &str) -> DbResult<()> {
    let payload = conn
        .query_row(
            "SELECT id, full_name, role, pin_hash, active, updated_at, phone, max_discount_pct FROM staff WHERE id = ?1",
            params![id],
            |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "full_name": r.get::<_, String>(1)?,
                    "role": r.get::<_, String>(2)?,
                    "pin_hash": r.get::<_, String>(3)?,
                    "active": r.get::<_, i64>(4)? != 0,
                    "updated_at": r.get::<_, String>(5)?,
                    "phone": r.get::<_, String>(6)?,
                    "max_discount_pct": r.get::<_, i64>(7)?,
                }))
            },
        )
        .optional()?;
    if let Some(p) = payload {
        enqueue_outbox(conn, "staff_upsert", id, &p)?;
    }
    Ok(())
}

fn emit_cash_op(conn: &Connection, id: &str) -> DbResult<()> {
    let op = conn.query_row(
        "SELECT id, shift_id, kind, amount_uzs, reason, note, counterpart_shift_id, created_by, created_at
         FROM cash_ops WHERE id = ?1",
        params![id],
        |r| {
            Ok(CashOp {
                id: r.get(0)?,
                shift_id: r.get(1)?,
                kind: r.get(2)?,
                amount_uzs: r.get(3)?,
                reason: r.get(4)?,
                note: r.get(5)?,
                counterpart_shift_id: r.get(6)?,
                created_by: r.get(7)?,
                created_at: r.get(8)?,
            })
        },
    )?;
    enqueue_outbox(conn, "cash_op", id, &op)
}

fn valid_role(role: &str) -> bool {
    matches!(role, ROLE_CASHIER | ROLE_WAREHOUSE | ROLE_OWNER)
}

impl Database {
    // ---------------------------------------------------------------- staff

    pub fn get_staff(&self, id: &str) -> DbResult<Option<Staff>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row("SELECT id, full_name, role, active FROM staff WHERE id = ?1", params![id], staff_from_row)
                .optional()?)
        })
    }

    pub fn list_staff(&self, include_inactive: bool) -> DbResult<Vec<Staff>> {
        self.with_conn(|conn| {
            let sql = if include_inactive {
                "SELECT id, full_name, role, active FROM staff ORDER BY role = 'egasi' DESC, full_name COLLATE NOCASE"
            } else {
                "SELECT id, full_name, role, active FROM staff WHERE active = 1
                 ORDER BY role = 'egasi' DESC, full_name COLLATE NOCASE"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map([], staff_from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// (phone, biggest allowed discount in percent) of one person.
    pub fn staff_profile(&self, id: &str) -> DbResult<(String, i64)> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row("SELECT phone, max_discount_pct FROM staff WHERE id = ?1", params![id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .optional()?
                .unwrap_or((String::new(), 100)))
        })
    }

    /// The most discount (percent of the receipt) this person may give at the till; 100 = no limit.
    pub fn staff_max_discount(&self, id: &str) -> i64 {
        self.staff_profile(id).map(|(_, pct)| pct).unwrap_or(100)
    }

    /// Saves name, phone and discount limit of an existing person (the owner's name and phone also live in the
    /// shop settings, so they are written there and mirrored back into the staff row).
    pub fn update_staff_profile(&self, id: &str, full_name: &str, phone: &str, max_discount_pct: i64) -> DbResult<()> {
        let name = crate::validation::validate_entity_name(full_name, "Xodim ismi", 2, 80)?;
        let phone = crate::validation::validate_uz_phone(phone, false)?;
        if !(0..=100).contains(&max_discount_pct) {
            return Err(DbError::Validation("Chegirma 0 dan 100 foizgacha bo'lishi kerak".into()));
        }
        if self.get_staff(id)?.is_none() {
            return Err(DbError::NotFound("Xodim topilmadi".into()));
        }
        if id == OWNER_STAFF_ID {
            self.set_setting("owner_name", &name)?;
            self.set_setting("owner_phone", &phone)?;
            self.sync_owner_staff()?;
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE staff SET full_name = ?1, phone = ?2, max_discount_pct = ?3, updated_at = ?4 WHERE id = ?5",
                params![name, phone, max_discount_pct, now, id],
            )?;
            emit_staff(&tx, id)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// `true` when an ACTIVE staff member (other than `except_id`) already uses this PIN.
    fn pin_in_use(&self, pin: &str, except_id: Option<&str>) -> DbResult<bool> {
        let rows: Vec<(String, String)> = self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT id, pin_hash FROM staff WHERE active = 1")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        Ok(rows.iter().any(|(id, hash)| Some(id.as_str()) != except_id && pin_matches_hash(hash, pin)))
    }

    pub(crate) fn pin_taken_by_staff(&self, pin: &str, except_id: &str) -> DbResult<bool> {
        self.pin_in_use(pin, Some(except_id))
    }

    pub fn create_staff(&self, full_name: &str, role: &str, pin: &str) -> DbResult<Staff> {
        let name = crate::validation::validate_entity_name(full_name, "Xodim ismi", 2, 80)?;
        if !valid_role(role) || role == ROLE_OWNER {
            return Err(DbError::Validation("Xodim roli kassir yoki omborchi bo'lishi kerak".into()));
        }
        let pin = crate::validation::validate_pin(pin)?;
        if self.pin_in_use(&pin, None)? {
            return Err(DbError::Validation("Bu PIN band, boshqa PIN tanlang".into()));
        }
        let (id, now) = (new_id(), now_iso());
        let hash = hash_pin(&pin);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO staff (id, full_name, role, pin_hash, active, created_at, updated_at, max_discount_pct)
                 VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5, ?6)",
                params![id, name, role, hash, now, DEFAULT_MAX_DISCOUNT_PCT],
            )?;
            emit_staff(&tx, &id)?;
            tx.commit()?;
            Ok(())
        })?;
        Ok(Staff { id, full_name: name, role: role.into(), active: true })
    }

    /// Gives somebody a new PIN (the owner's own PIN goes through `set_ombor_pin`, which keeps both in step).
    pub fn set_staff_pin(&self, id: &str, new_pin: &str) -> DbResult<()> {
        if id == OWNER_STAFF_ID {
            return self.set_ombor_pin(new_pin);
        }
        let pin = crate::validation::validate_pin(new_pin)?;
        if self.get_staff(id)?.is_none() {
            return Err(DbError::NotFound("Xodim topilmadi".into()));
        }
        if self.pin_in_use(&pin, Some(id))? {
            return Err(DbError::Validation("Bu PIN band, boshqa PIN tanlang".into()));
        }
        let (hash, now) = (hash_pin(&pin), now_iso());
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute("UPDATE staff SET pin_hash = ?1, updated_at = ?2 WHERE id = ?3", params![hash, now, id])?;
            emit_staff(&tx, id)?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn set_staff_active(&self, id: &str, active: bool) -> DbResult<()> {
        if id == OWNER_STAFF_ID {
            return Err(DbError::Validation("Do'kon egasini o'chirib bo'lmaydi".into()));
        }
        if !active && self.open_shift_of(id)?.is_some() {
            return Err(DbError::Validation("Ochiq smenasi bor xodimni o'chirib bo'lmaydi: avval smenani yoping".into()));
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let n = tx.execute(
                "UPDATE staff SET active = ?1, updated_at = ?2 WHERE id = ?3",
                params![active as i64, now, id],
            )?;
            if n == 0 {
                return Err(DbError::NotFound("Xodim topilmadi".into()));
            }
            emit_staff(&tx, id)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Mirrors the owner's app PIN into the staff table, so the owner signs in the same way as everybody else.
    /// Idempotent; does nothing while no PIN has been created yet.
    pub(crate) fn sync_owner_staff(&self) -> DbResult<()> {
        let hash = self.get_setting("ombor_pin")?.unwrap_or_default();
        if hash.is_empty() {
            return Ok(());
        }
        let name = self.get_setting("owner_name")?.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Do'kon egasi".into());
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let same: bool = tx
                .query_row(
                    "SELECT full_name = ?2 AND pin_hash = ?3 FROM staff WHERE id = ?1",
                    params![OWNER_STAFF_ID, name, hash],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(false);
            if same {
                return Ok(());
            }
            tx.execute(
                "INSERT INTO staff (id, full_name, role, pin_hash, active, created_at, updated_at)
                 VALUES (?1, ?2, 'egasi', ?3, 1, ?4, ?4)
                 ON CONFLICT(id) DO UPDATE SET full_name = excluded.full_name, pin_hash = excluded.pin_hash,
                                               updated_at = excluded.updated_at",
                params![OWNER_STAFF_ID, name, hash, now],
            )?;
            emit_staff(&tx, OWNER_STAFF_ID)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Finds who owns this PIN. Wrong PINs count towards the brute-force lockout (5 failures lock the screen).
    pub fn authenticate_pin(&self, pin: &str) -> DbResult<Option<Staff>> {
        if self.pin_lock_remaining_secs() > 0 {
            return Ok(None);
        }
        let rows: Vec<(Staff, String)> = self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT id, full_name, role, active, pin_hash FROM staff WHERE active = 1")?;
            let rows = stmt
                .query_map([], |r| Ok((staff_from_row(r)?, r.get::<_, String>(4)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        // Check every row (no early exit) so the time taken does not reveal how far down the list a PIN is.
        let mut found = None;
        for (staff, hash) in rows {
            if pin_matches_hash(&hash, pin) && found.is_none() {
                found = Some(staff);
            }
        }
        self.note_pin_attempt(super::security::PinTarget::Login, found.is_some());
        Ok(found)
    }

    // --------------------------------------------------------------- shifts

    pub fn open_shift_of(&self, staff_id: &str) -> DbResult<Option<Shift>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!(
                        "SELECT {SHIFT_COLS} FROM shifts WHERE staff_id = ?1 AND status = 'open'
                         ORDER BY opened_at DESC LIMIT 1"
                    ),
                    params![staff_id],
                    shift_from_row,
                )
                .optional()?)
        })
    }

    pub fn list_open_shifts(&self) -> DbResult<Vec<Shift>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SHIFT_COLS} FROM shifts WHERE status = 'open' ORDER BY opened_at"
            ))?;
            let rows = stmt.query_map([], shift_from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Open shifts that were forgotten: opened on an earlier day (Tashkent time) or more than `max_age_hours` ago.
    pub fn stale_open_shifts(&self, max_age_hours: i64) -> DbResult<Vec<Shift>> {
        let now = chrono::Utc::now();
        let tz = tashkent_offset();
        let today = now.with_timezone(&tz).date_naive();
        Ok(self
            .list_open_shifts()?
            .into_iter()
            .filter(|s| match chrono::DateTime::parse_from_rfc3339(&s.opened_at) {
                Ok(opened) => {
                    let age = now.signed_duration_since(opened.with_timezone(&chrono::Utc));
                    age.num_hours() >= max_age_hours || opened.with_timezone(&tz).date_naive() < today
                }
                Err(_) => false,
            })
            .collect())
    }

    /// Opens a shift for this person. They count the drawer first, `opening_cash` is what they found in it.
    pub fn open_shift_for(&self, staff_id: &str, opening_cash: i64) -> DbResult<Shift> {
        self.open_shift_noted(staff_id, opening_cash, None, "")
    }

    /// Same as [`open_shift_for`](Self::open_shift_for); also remembers what the owner expected in the drawer
    /// and, when the count differs, the cashier's reason (shown in the shift history).
    pub fn open_shift_noted(
        &self,
        staff_id: &str,
        opening_cash: i64,
        expected: Option<i64>,
        note: &str,
    ) -> DbResult<Shift> {
        let note = note.trim().to_string();
        let staff = self
            .get_staff(staff_id)?
            .filter(|s| s.active)
            .ok_or_else(|| DbError::NotFound("Xodim topilmadi yoki o'chirilgan".into()))?;
        if opening_cash < 0 {
            return Err(DbError::Validation("Boshlang'ich naqd manfiy bo'lishi mumkin emas".into()));
        }
        let (id, now) = (new_id(), now_iso());
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let already: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM shifts WHERE staff_id = ?1 AND status = 'open')",
                params![staff.id],
                |r| r.get(0),
            )?;
            if already {
                return Err(DbError::Validation("Sizning ochiq smenangiz bor: avval uni yoping".into()));
            }
            let next_num: i64 =
                tx.query_row("SELECT COALESCE(MAX(shift_number), 0) + 1 FROM shifts", [], |r| r.get(0))?;
            tx.execute(
                "INSERT INTO shifts (id, shift_number, cashier_name, opened_at, opening_cash, expected_cash,
                                     status, staff_id, kassa_no, opening_expected, open_note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5, 'open', ?6, ?7, ?8, ?9)",
                params![
                    id,
                    next_num,
                    staff.full_name,
                    now,
                    opening_cash,
                    staff.id,
                    crate::db::remote::kassa_no_conn(&tx),
                    expected,
                    note
                ],
            )?;
            let opened: Shift =
                tx.query_row(&format!("SELECT {SHIFT_COLS} FROM shifts WHERE id = ?1"), params![id], shift_from_row)?;
            enqueue_outbox(&tx, "shift_open", &id, &opened)?;
            tx.commit()?;
            Ok(())
        })?;
        self.get_shift_by_id(&id)?.ok_or_else(|| DbError::NotFound("Smena topilmadi".into()))
    }

    /// Closes a shift. `closer_staff_id` is who pressed the button.
    ///
    /// * the shift's own cashier must give the counted cash (`Some`); the difference is theirs;
    /// * anybody else may close it with `None` (nobody counted: expected cash is used, difference 0, marked
    ///   "not counted") or with `Some` if they did count the drawer.
    pub fn close_shift_as(&self, shift_id: &str, actual_cash: Option<i64>, closer_staff_id: &str) -> DbResult<Shift> {
        let closer = self
            .get_staff(closer_staff_id)?
            .filter(|s| s.active)
            .ok_or_else(|| DbError::NotFound("Xodim topilmadi".into()))?;
        self.close_shift_inner(shift_id, actual_cash, Some(closer), "")
    }

    /// Same as [`close_shift_as`](Self::close_shift_as) and also stores why the count differs from the expected cash.
    pub fn close_shift_with_reason(
        &self,
        shift_id: &str,
        actual_cash: Option<i64>,
        closer_staff_id: &str,
        reason: &str,
    ) -> DbResult<Shift> {
        let closer = self
            .get_staff(closer_staff_id)?
            .filter(|s| s.active)
            .ok_or_else(|| DbError::NotFound("Xodim topilmadi".into()))?;
        self.close_shift_inner(shift_id, actual_cash, Some(closer), reason)
    }

    pub(crate) fn close_shift_inner(
        &self,
        shift_id: &str,
        actual_cash: Option<i64>,
        closer: Option<Staff>,
        reason: &str,
    ) -> DbResult<Shift> {
        if actual_cash.is_some_and(|c| c < 0) {
            return Err(DbError::Validation("Kassadagi haqiqiy naqd summa manfiy bo'lishi mumkin emas!".into()));
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut shift: Shift = tx
                .query_row(
                    &format!("SELECT {SHIFT_COLS} FROM shifts WHERE id = ?1 AND status = 'open'"),
                    params![shift_id],
                    shift_from_row,
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound("Ochiq smena topilmadi".into()))?;

            let held: i64 = tx.query_row("SELECT COUNT(*) FROM held_carts WHERE shift_id = ?1", params![shift_id], |r| r.get(0))?;
            let by_owner = closer.as_ref().is_some_and(|c| c.role == ROLE_OWNER);
            if held > 0 {
                if !by_owner {
                    return Err(DbError::Validation(
                        "Savatda tovar bor: avval to'lang yoki bekor qiling. Boshqa kassirning cheki bo'lsa, do'kon egasiga murojaat qiling".into(),
                    ));
                }
                tx.execute("DELETE FROM held_carts WHERE shift_id = ?1", params![shift_id])?;
            }
            let own = match &closer {
                None => true,
                Some(c) => shift.staff_id.is_empty() || c.id == shift.staff_id,
            };
            let (kind, closed_by) = match (&closer, own) {
                (Some(c), false) if c.role == ROLE_OWNER => ("forced", c.full_name.clone()),
                (Some(c), false) => ("by_other", c.full_name.clone()),
                (Some(c), true) => ("normal", c.full_name.clone()),
                (None, _) => ("normal", shift.cashier_name.clone()),
            };
            let (actual, counted) = match (own, actual_cash) {
                (true, None) => {
                    return Err(DbError::Validation("Smenani yopish uchun kassadagi naqd pulni sanab kiriting".into()))
                }
                (_, Some(c)) => (c, true),
                (false, None) => (shift.expected_cash, false),
            };
            let diff = if counted { actual - shift.expected_cash } else { 0 };
            shift.closed_at = Some(now.clone());
            shift.actual_cash = Some(actual);
            shift.cash_diff = Some(diff);
            shift.status = "closed".into();
            shift.closed_by = closed_by.clone();
            shift.close_kind = kind.into();
            shift.counted = counted;
            shift.handover_status = "pending".into();
            shift.cash_diff_reason = if diff != 0 { reason.trim().to_string() } else { String::new() };

            tx.execute(
                "UPDATE shifts SET closed_at = ?1, actual_cash = ?2, cash_diff = ?3, status = 'closed',
                        closed_by = ?4, close_kind = ?5, counted = ?6, handover_status = 'pending',
                        cash_diff_reason = ?8
                 WHERE id = ?7",
                params![now, actual, diff, closed_by, kind, counted as i64, shift_id, shift.cash_diff_reason],
            )?;
            if shift.kassa_no <= 0 {
                shift.kassa_no = crate::db::remote::kassa_no_conn(&tx);
            }
            enqueue_outbox(&tx, "shift_close", &shift.id, &shift)?;
            tx.commit()?;
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE); PRAGMA optimize;");
            Ok(shift)
        })
    }

    /// Shifts that were opened before staff accounts existed belong to nobody: close them quietly at startup
    /// (nothing is deleted: their sales stay in the reports). Returns how many were closed.
    pub fn close_legacy_shifts(&self) -> DbResult<usize> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let legacy: Vec<Shift> = {
                let mut stmt = tx.prepare(&format!(
                    "SELECT {SHIFT_COLS} FROM shifts WHERE status = 'open' AND staff_id = ''"
                ))?;
                let rows = stmt.query_map([], shift_from_row)?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            for mut shift in legacy.iter().cloned() {
                tx.execute(
                    "UPDATE shifts SET closed_at = ?1, actual_cash = expected_cash, cash_diff = 0, status = 'closed',
                            closed_by = 'tizim', close_kind = 'forced', counted = 0, handover_status = 'none'
                     WHERE id = ?2",
                    params![now, shift.id],
                )?;
                shift.closed_at = Some(now.clone());
                shift.actual_cash = Some(shift.expected_cash);
                shift.cash_diff = Some(0);
                shift.status = "closed".into();
                shift.closed_by = "tizim".into();
                shift.close_kind = "forced".into();
                shift.counted = false;
                if shift.kassa_no <= 0 {
                    shift.kassa_no = crate::db::remote::kassa_no_conn(&tx);
                }
                enqueue_outbox(&tx, "shift_close", &shift.id, &shift)?;
            }
            tx.commit()?;
            Ok(legacy.len())
        })
    }

    /// Every shift of this kassa (open and closed), newest first.
    pub fn list_recent_shifts(&self, limit: i64) -> DbResult<Vec<Shift>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SHIFT_COLS} FROM shifts ORDER BY shift_number DESC, opened_at DESC LIMIT ?1"
            ))?;
            let rows = stmt.query_map(params![limit.max(1)], shift_from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// A random 4-digit PIN that nobody uses yet (for the owner to hand to a new cashier).
    pub fn suggest_free_pin(&self) -> DbResult<String> {
        for _ in 0..300 {
            let n = Uuid::new_v4().as_u128() % 10_000;
            let pin = format!("{n:04}");
            if !self.pin_in_use(&pin, None)? {
                return Ok(pin);
            }
        }
        Err(DbError::Validation("Bo'sh PIN topilmadi".into()))
    }

    /// Replaces the stored receipts of a shift (empty receipts are not stored).
    pub fn save_held_carts(&self, shift_id: &str, carts: &[Vec<HeldLine>]) -> DbResult<()> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM held_carts WHERE shift_id = ?1", params![shift_id])?;
            for (slot, lines) in carts.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
                tx.execute(
                    "INSERT INTO held_carts (shift_id, slot, lines, updated_at) VALUES (?1, ?2, ?3, ?4)",
                    params![shift_id, slot as i64, serde_json::to_string(lines)?, now],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn load_held_carts(&self, shift_id: &str) -> DbResult<Vec<Vec<HeldLine>>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT lines FROM held_carts WHERE shift_id = ?1 ORDER BY slot")?;
            let rows = stmt.query_map(params![shift_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows.into_iter().filter_map(|j| serde_json::from_str::<Vec<HeldLine>>(&j).ok()).filter(|l| !l.is_empty()).collect())
        })
    }

    /// Stock movements (intakes, write-offs, refunds) created in `[since_iso, until_iso)`, newest first.
    /// The lines of one saved partiya (same user, same supplier, saved within a few seconds, note "Partiya") are
    /// shown as ONE entry "Partiya: 3 tovar · Ta'minotchi" with the summed cost.
    pub fn list_journal(&self, since_iso: &str, until_iso: &str, limit: i64) -> DbResult<Vec<JournalEntry>> {
        let fallback_kassa = self.kassa_no();
        self.with_conn(|conn| {
            let qty_text = |unit: &str, base: i64| {
                if crate::weight::is_measured_unit(unit) { crate::weight::format_qty_stock(base, unit) } else { format!("{base} dona") }
            };
            let mut out: Vec<JournalEntry> = Vec::new();

            // --- intakes (kirim), partiya lines collapsed ---
            struct Line {
                at: String,
                name: String,
                qty: String,
                supplier: String,
                who: String,
                cost: i64,
                partiya: bool,
            }
            let mut stmt = conn.prepare(
                "SELECT si.created_at, si.product_name, si.total_base_qty, COALESCE(p.unit, 'dona'),
                        si.supplier_name, si.created_by, si.total_cost, si.notes
                   FROM stock_intakes si LEFT JOIN products p ON p.id = si.product_id
                  WHERE si.created_at >= ?1 AND si.created_at < ?2 ORDER BY si.created_at DESC, si.id DESC",
            )?;
            let lines = stmt
                .query_map(params![since_iso, until_iso], |r| {
                    let unit: String = r.get(3)?;
                    Ok(Line {
                        at: r.get(0)?,
                        name: r.get(1)?,
                        qty: qty_text(unit.as_str(), r.get(2)?),
                        supplier: r.get(4)?,
                        who: r.get(5)?,
                        cost: r.get(6)?,
                        partiya: r.get::<_, String>(7)? == "Partiya",
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let secs = |iso: &str| chrono::DateTime::parse_from_rfc3339(iso).map(|t| t.timestamp()).unwrap_or(0);
            let mut i = 0;
            while i < lines.len() {
                let first = &lines[i];
                let mut j = i + 1;
                if first.partiya {
                    // the lines are newest first, so a group runs back in time from its last saved line
                    while j < lines.len()
                        && lines[j].partiya
                        && lines[j].who == first.who
                        && lines[j].supplier == first.supplier
                        && (secs(&first.at) - secs(&lines[j].at)).abs() <= 5
                    {
                        j += 1;
                    }
                }
                let group = &lines[i..j];
                let supplier = if first.supplier.trim().is_empty() { String::new() } else { format!(" · {}", first.supplier) };
                let detail = if group.len() > 1 {
                    format!("Partiya: {} tovar{supplier}", group.len())
                } else {
                    format!("{} +{}{supplier}", first.name, first.qty)
                };
                out.push(JournalEntry {
                    at: first.at.clone(),
                    kind: 0,
                    detail,
                    who: first.who.clone(),
                    amount_uzs: group.iter().fold(0i64, |a, l| a.saturating_add(l.cost)),
                });
                i = j;
            }

            // --- write-offs (chiqim) ---
            let mut stmt = conn.prepare(
                "SELECT w.created_at, w.product_name, w.qty_base, COALESCE(p.unit, 'dona'), w.reason, w.created_by, w.total_loss
                   FROM stock_writeoffs w LEFT JOIN products p ON p.id = w.product_id
                  WHERE w.created_at >= ?1 AND w.created_at < ?2",
            )?;
            let rows = stmt
                .query_map(params![since_iso, until_iso], |r| {
                    let unit: String = r.get(3)?;
                    let reason: String = r.get(4)?;
                    Ok(JournalEntry {
                        at: r.get(0)?,
                        kind: 1,
                        detail: format!(
                            "{} \u{2212}{}{}",
                            r.get::<_, String>(1)?,
                            qty_text(unit.as_str(), r.get(2)?),
                            if reason.trim().is_empty() { String::new() } else { format!(" · {reason}") }
                        ),
                        who: r.get(5)?,
                        amount_uzs: r.get(6)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            out.extend(rows);

            // --- refunds (vozvrat): what came back and which receipt it belongs to ---
            let mut stmt = conn.prepare(
                "SELECT s.id, s.created_at, s.cashier_name, s.total_uzs, s.receipt_number,
                        COALESCE(o.kassa_no, 0), COALESCE(o.receipt_number, 0)
                   FROM sales s LEFT JOIN sales o ON o.id = s.refund_of_sale_id
                  WHERE s.is_refund = 1 AND s.created_at >= ?1 AND s.created_at < ?2",
            )?;
            let refunds = stmt
                .query_map(params![since_iso, until_iso], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (sale_id, at, who, total, own_no, orig_kassa, orig_no) in refunds {
                let mut stmt = conn.prepare(
                    "SELECT product_name, base_qty,
                            COALESCE((SELECT p.unit FROM products p WHERE p.id = sale_items.product_id), 'dona')
                       FROM sale_items WHERE sale_id = ?1 ORDER BY rowid",
                )?;
                let items = stmt
                    .query_map(params![sale_id], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.abs(), r.get::<_, String>(2)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                let receipt = if orig_no > 0 {
                    crate::db::remote::format_receipt_no(if orig_kassa > 0 { orig_kassa } else { fallback_kassa }, orig_no)
                } else {
                    crate::db::remote::format_receipt_no(fallback_kassa, own_no)
                };
                let what = match items.as_slice() {
                    [] => "Vozvrat".to_string(),
                    [(n, q, w)] => format!("{n} +{}", qty_text(w.as_str(), *q)),
                    [(n, q, w), rest @ ..] => format!("{n} +{} va yana {} ta", qty_text(w.as_str(), *q), rest.len()),
                };
                out.push(JournalEntry { at, kind: 2, detail: format!("{what} · chek {receipt}"), who, amount_uzs: -total });
            }

            out.sort_by(|a, b| b.at.cmp(&a.at));
            out.truncate(limit.max(1) as usize);
            Ok(out)
        })
    }

    /// Remembers which prices a product's shelf tag was printed with: one piece and the block price (0 when the
    /// tag has no block line). Local only, never synced.
    pub fn record_tag_print(&self, product_id: &str, price_uzs: i64, pack_price_uzs: i64) -> DbResult<()> {
        let now = now_iso();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO tag_prints (product_id, price_uzs, pack_price_uzs, printed_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(product_id) DO UPDATE SET price_uzs = excluded.price_uzs,
                     pack_price_uzs = excluded.pack_price_uzs, printed_at = excluded.printed_at",
                params![product_id, price_uzs, pack_price_uzs, now],
            )?;
            Ok(())
        })
    }

    /// product id -> `(piece price, block price)` printed on its tag. The block price is -1 for a tag printed
    /// before block prices were remembered (it is then not compared).
    pub fn tag_print_prices(&self) -> DbResult<std::collections::HashMap<String, (i64, i64)>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT product_id, price_uzs, pack_price_uzs FROM tag_prints")?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))))?
                .collect::<Result<std::collections::HashMap<_, _>, _>>()?;
            Ok(rows)
        })
    }

    /// Closed shifts whose cash the owner has not taken over yet.
    pub fn pending_handovers(&self) -> DbResult<Vec<Shift>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SHIFT_COLS} FROM shifts WHERE status = 'closed' AND handover_status = 'pending'
                 ORDER BY closed_at"
            ))?;
            let rows = stmt.query_map([], shift_from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// The owner counts the cash the cashier handed in and accepts the shift. After this it never changes.
    pub fn accept_handover(&self, shift_id: &str, received_cash: i64, by_staff_id: &str) -> DbResult<Shift> {
        if received_cash < 0 {
            return Err(DbError::Validation("Qabul qilingan summa manfiy bo'lishi mumkin emas".into()));
        }
        let by = self
            .get_staff(by_staff_id)?
            .filter(|s| s.active && s.role == ROLE_OWNER)
            .ok_or_else(|| DbError::Validation("Hisobotni faqat do'kon egasi qabul qila oladi".into()))?;
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let n = tx.execute(
                "UPDATE shifts SET handover_status = 'accepted', handover_cash = ?1, handover_at = ?2, handover_by = ?3
                 WHERE id = ?4 AND status = 'closed' AND handover_status = 'pending'",
                params![received_cash, now, by.full_name, shift_id],
            )?;
            if n == 0 {
                return Err(DbError::Validation("Bu smena qabul qilish uchun kutmayapti".into()));
            }
            enqueue_outbox(
                &tx,
                "handover_accept",
                shift_id,
                &serde_json::json!({
                    "shift_id": shift_id, "received_cash": received_cash,
                    "accepted_by": by.full_name, "accepted_at": now, "source": "desktop",
                }),
            )?;
            tx.commit()?;
            Ok(())
        })?;
        self.get_shift_by_id(shift_id)?.ok_or_else(|| DbError::NotFound("Smena topilmadi".into()))
    }

    // ------------------------------------------------------------ cash ops

    /// The amount above which a cash out/in needs the owner (0 = no limit).
    pub fn cashop_owner_limit(&self) -> i64 {
        self.get_setting(SETTING_CASHOP_OWNER_LIMIT)
            .ok()
            .flatten()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v >= 0)
            .unwrap_or(DEFAULT_CASHOP_OWNER_LIMIT_UZS)
    }

    /// Like [`record_cash_op`](Self::record_cash_op), but an amount above [`cashop_owner_limit`](Self::cashop_owner_limit)
    /// is refused unless `approved_by` (the owner's name) is given; the approver is written into the note.
    #[allow(clippy::too_many_arguments)]
    pub fn record_cash_op_approved(
        &self,
        shift_id: &str,
        kind: &str,
        amount: i64,
        reason: &str,
        note: &str,
        by: &str,
        approved_by: Option<&str>,
    ) -> DbResult<CashOp> {
        let approver = approved_by.map(str::trim).filter(|n| !n.is_empty());
        let limit = self.cashop_owner_limit();
        if cashop_needs_owner(limit, amount) && approver.is_none() {
            return Err(DbError::Validation(format!(
                "{} so'mdan katta summa uchun do'kon egasining ruxsati (PIN) kerak",
                crate::db::format_uzs(limit)
            )));
        }
        match approver {
            Some(name) if amount > limit && limit > 0 => {
                let note = if note.trim().is_empty() {
                    format!("Tasdiqladi: {name}")
                } else {
                    format!("{} (tasdiqladi: {name})", note.trim())
                };
                self.record_cash_op(shift_id, kind, amount, reason, &note, by)
            }
            _ => self.record_cash_op(shift_id, kind, amount, reason, note, by),
        }
    }

    /// Takes cash out of (`out`) or puts cash into (`in`) an open shift's drawer.
    pub fn record_cash_op(
        &self,
        shift_id: &str,
        kind: &str,
        amount: i64,
        reason: &str,
        note: &str,
        by: &str,
    ) -> DbResult<CashOp> {
        if kind != "out" && kind != "in" {
            return Err(DbError::Validation("Amal turi noto'g'ri".into()));
        }
        if amount <= 0 {
            return Err(DbError::Validation("Summa noldan katta bo'lishi kerak".into()));
        }
        let (id, now) = (new_id(), now_iso());
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let expected: i64 = tx
                .query_row("SELECT expected_cash FROM shifts WHERE id = ?1 AND status = 'open'", params![shift_id], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or_else(|| DbError::Validation("Smena ochiq emas".into()))?;
            if kind == "out" && amount > expected {
                return Err(DbError::Validation(format!(
                    "Tortmada bunchalik naqd yo'q: kutilgan {} so'm",
                    crate::db::format_uzs(expected)
                )));
            }
            let delta = if kind == "out" { -amount } else { amount };
            tx.execute("UPDATE shifts SET expected_cash = expected_cash + ?1 WHERE id = ?2", params![delta, shift_id])?;
            tx.execute(
                "INSERT INTO cash_ops (id, shift_id, kind, amount_uzs, reason, note, created_by, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, shift_id, kind, amount, reason.trim(), note.trim(), by, now],
            )?;
            emit_cash_op(&tx, &id)?;
            tx.commit()?;
            Ok(())
        })?;
        Ok(CashOp {
            id,
            shift_id: shift_id.into(),
            kind: kind.into(),
            amount_uzs: amount,
            reason: reason.trim().into(),
            note: note.trim().into(),
            counterpart_shift_id: None,
            created_by: by.into(),
            created_at: now,
        })
    }

    /// Moves cash from one open shift to another in one step (both drawers change or neither does).
    /// The receiving cashier confirms with their PIN in the UI before this is called.
    pub fn transfer_cash(&self, from_shift: &str, to_shift: &str, amount: i64, reason: &str, by: &str) -> DbResult<()> {
        if from_shift == to_shift {
            return Err(DbError::Validation("Pulni o'z smenangizga uzatib bo'lmaydi".into()));
        }
        if amount <= 0 {
            return Err(DbError::Validation("Summa noldan katta bo'lishi kerak".into()));
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let open_expected = |id: &str| -> DbResult<i64> {
                tx.query_row("SELECT expected_cash FROM shifts WHERE id = ?1 AND status = 'open'", params![id], |r| r.get(0))
                    .optional()?
                    .ok_or_else(|| DbError::Validation("Ikkala smena ham ochiq bo'lishi kerak".into()))
            };
            let from_expected = open_expected(from_shift)?;
            open_expected(to_shift)?;
            if amount > from_expected {
                return Err(DbError::Validation(format!(
                    "Tortmada bunchalik naqd yo'q: kutilgan {} so'm",
                    crate::db::format_uzs(from_expected)
                )));
            }
            tx.execute("UPDATE shifts SET expected_cash = expected_cash - ?1 WHERE id = ?2", params![amount, from_shift])?;
            tx.execute("UPDATE shifts SET expected_cash = expected_cash + ?1 WHERE id = ?2", params![amount, to_shift])?;
            for (shift, other, kind) in [(from_shift, to_shift, "transfer_out"), (to_shift, from_shift, "transfer_in")] {
                let op_id = new_id();
                tx.execute(
                    "INSERT INTO cash_ops (id, shift_id, kind, amount_uzs, reason, counterpart_shift_id, created_by, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![op_id, shift, kind, amount, reason.trim(), other, by, now],
                )?;
                emit_cash_op(&tx, &op_id)?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn list_cash_ops(&self, shift_id: &str) -> DbResult<Vec<CashOp>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, shift_id, kind, amount_uzs, reason, note, counterpart_shift_id, created_by, created_at
                 FROM cash_ops WHERE shift_id = ?1 ORDER BY created_at, id",
            )?;
            let rows = stmt
                .query_map(params![shift_id], |r| {
                    Ok(CashOp {
                        id: r.get(0)?,
                        shift_id: r.get(1)?,
                        kind: r.get(2)?,
                        amount_uzs: r.get(3)?,
                        reason: r.get(4)?,
                        note: r.get(5)?,
                        counterpart_shift_id: r.get(6)?,
                        created_by: r.get(7)?,
                        created_at: r.get(8)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

// ------------------------------------------------------------ events pulled from the server / other kassas

/// `staff_upsert` from another kassa: the same person, same PIN hash. Newer `updated_at` wins; staff are never deleted
/// (a dismissed person just becomes inactive).
///
/// The OWNER is special (anyone holding the shop sync token, e.g. a paired phone, can send events): a remote event
/// can never replace the owner PIN of a kassa that already has one, never deactivate the owner, and the `egasi`
/// role exists only on the owner row (no second owner can be created, the owner cannot be demoted). A kassa that has
/// no owner PIN yet (fresh install joining a shop) takes the first owner hash so it can be set up. The owner changes
/// the PIN on each kassa himself.
pub(super) fn apply_staff_event(conn: &Connection, payload: &serde_json::Value) -> DbResult<super::remote::RemoteOutcome> {
    let text = |k: &str| payload.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let (id, name, role, hash, updated) = (text("id"), text("full_name"), text("role"), text("pin_hash"), text("updated_at"));
    let active = payload.get("active").and_then(|v| v.as_bool()).unwrap_or(true);
    if id.is_empty() || name.is_empty() || !valid_role(&role) || !hash.starts_with("pbkdf2-sha256$") || updated.is_empty() {
        return Err(DbError::Validation("staff_upsert: noto'g'ri ma'lumot".into()));
    }
    // `egasi` belongs to the owner row alone.
    if (id == OWNER_STAFF_ID) != (role == ROLE_OWNER) {
        return Ok(super::remote::RemoteOutcome::Ignored);
    }
    let owner_pin_local: String = if id == OWNER_STAFF_ID {
        conn.query_row("SELECT value FROM settings WHERE key = 'ombor_pin'", [], |r| r.get::<_, String>(0))
            .optional()?
            .unwrap_or_default()
    } else {
        String::new()
    };
    let owner_pin_protected = !owner_pin_local.is_empty();
    let (hash, active) = if owner_pin_protected {
        let kept: Option<String> = conn
            .query_row("SELECT pin_hash FROM staff WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?;
        (kept.filter(|h| !h.is_empty()).unwrap_or(owner_pin_local), true)
    } else {
        (hash, active)
    };
    let local: Option<String> = conn
        .query_row("SELECT updated_at FROM staff WHERE id = ?1", params![id], |r| r.get(0))
        .optional()?;
    if let Some(local) = local {
        let newer = match (chrono::DateTime::parse_from_rfc3339(&updated), chrono::DateTime::parse_from_rfc3339(&local)) {
            (Ok(r), Ok(l)) => r > l,
            _ => updated > local,
        };
        if !newer {
            return Ok(super::remote::RemoteOutcome::Ignored);
        }
    }
    // `phone` and `max_discount_pct` are optional: an older kassa does not send them (keep what we have).
    let phone = payload.get("phone").and_then(|v| v.as_str()).map(|p| p.trim().to_string());
    let max_discount = payload.get("max_discount_pct").and_then(|v| v.as_i64()).map(|p| p.clamp(0, 100));
    conn.execute(
        "INSERT INTO staff (id, full_name, role, pin_hash, active, created_at, updated_at, phone, max_discount_pct)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, COALESCE(?7, ''), COALESCE(?8, ?9))
         ON CONFLICT(id) DO UPDATE SET full_name = excluded.full_name, role = excluded.role,
                pin_hash = excluded.pin_hash, active = excluded.active, updated_at = excluded.updated_at,
                phone = COALESCE(?7, staff.phone), max_discount_pct = COALESCE(?8, staff.max_discount_pct)",
        params![
            id,
            name,
            role,
            hash,
            active as i64,
            updated,
            phone,
            max_discount,
            if role == ROLE_CASHIER { DEFAULT_MAX_DISCOUNT_PCT } else { 100 }
        ],
    )?;
    if id == OWNER_STAFF_ID && !owner_pin_protected {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('ombor_pin', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![hash],
        )?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('pin_configured', 'true') ON CONFLICT(key) DO UPDATE SET value = 'true'",
            [],
        )?;
    }
    Ok(super::remote::RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}

/// `handover_accept` from the owner's phone (or another kassa): marks the shift as taken over, once.
pub(super) fn apply_handover_event(conn: &Connection, payload: &serde_json::Value) -> DbResult<super::remote::RemoteOutcome> {
    let shift_id = payload.get("shift_id").and_then(|v| v.as_str()).unwrap_or("").trim();
    let Some(cash) = payload.get("received_cash").and_then(|v| v.as_i64()).filter(|c| *c >= 0) else {
        return Err(DbError::Validation("handover_accept: summa noto'g'ri".into()));
    };
    if shift_id.is_empty() {
        return Err(DbError::Validation("handover_accept: smena yo'q".into()));
    }
    let by = payload.get("accepted_by").and_then(|v| v.as_str()).unwrap_or("");
    let at = payload.get("accepted_at").and_then(|v| v.as_str()).unwrap_or("");
    let n = conn.execute(
        "UPDATE shifts SET handover_status = 'accepted', handover_cash = ?1, handover_at = ?2, handover_by = ?3
         WHERE id = ?4 AND status = 'closed' AND handover_status = 'pending'",
        params![cash, at, by, shift_id],
    )?;
    Ok(if n > 0 {
        super::remote::RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() }
    } else {
        super::remote::RemoteOutcome::Ignored
    })
}
