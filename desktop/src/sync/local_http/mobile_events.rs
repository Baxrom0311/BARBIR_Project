//! Embedded Wi-Fi sync server: mobile events (moved out of local_http.rs, no behaviour change).
#![allow(unused_imports)]
use super::*;
use crate::db::enqueue_outbox_as;
use crate::db::DbResult;

#[derive(Debug, Deserialize)]
pub(crate) struct MobileSyncPushRequest {
    #[serde(default)]
    pub(crate) events: Vec<MobileOutboxEvent>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct MobileOutboxEvent {
    pub(crate) id: String,
    pub(crate) event_type: String,
    pub(crate) payload: serde_json::Value,
}

pub(crate) fn is_event_processed(db: &Database, event_id: &str) -> bool {
    db.with_conn(|conn| processed_in(conn, event_id)).unwrap_or(false)
}

/// Same lookup on a connection/transaction that is already open (the check must sit inside the apply transaction).
fn processed_in(conn: &rusqlite::Connection, event_id: &str) -> DbResult<bool> {
    let found: Option<String> = conn
        .query_row(
            "SELECT event_id FROM processed_mobile_events WHERE event_id = ?1 LIMIT 1",
            params![event_id],
            |r| r.get(0),
        )
        .optional()?;
    // One table of applied ids for both routes: an event that already came through the cloud pull is dropped here.
    Ok(found.is_some() || crate::db::remote::is_known(conn, event_id)?)
}

fn mark_processed_in(conn: &rusqlite::Connection, event_id: &str) -> DbResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO processed_mobile_events (event_id, processed_at) VALUES (?1, ?2)",
        params![event_id, now_iso()],
    )?;
    crate::db::remote::mark_known(conn, event_id)?;
    Ok(())
}

/// Marks an event as applied (idempotent). `apply_mobile_event` already does this inside the effect's own
/// transaction; this stays for callers/tests that need the explicit step, and errors are reported, not swallowed.
#[cfg(test)]
pub(crate) fn mark_event_processed(db: &Database, event_id: &str) -> DbResult<()> {
    db.with_conn(|conn| mark_processed_in(conn, event_id))
}

/// What an event did inside its transaction.
struct Effect {
    changed: bool,
    warnings: Vec<String>,
}

impl Effect {
    fn none() -> Self {
        Self { changed: false, warnings: Vec::new() }
    }
}

/// Applies a phone event. The effect, the `processed` mark (and, for an unknown product, the deferral) are ONE SQLite
/// transaction: a crash can neither apply an event without remembering it nor remember it without applying it.
/// Returns `true` when the sender may stop retrying (applied, duplicate, deferred, or permanently unusable).
pub(crate) fn apply_mobile_event(db: &Database, ev: &MobileOutboxEvent, catalog_changed: &mut bool) -> bool {
    let first = db.with_conn(|conn| {
        let tx = conn.transaction()?;
        if processed_in(&tx, &ev.id)? {
            return Ok(Ok(Effect::none()));
        }
        match apply_effect(&tx, ev, false) {
            Ok(effect) => {
                mark_processed_in(&tx, &ev.id)?;
                tx.commit()?;
                Ok(Ok(effect))
            }
            Err(err) => {
                drop(tx); // rolls back every partial write of this event
                Ok(Err(err))
            }
        }
    });
    match first {
        Ok(Ok(effect)) => {
            finish_effect(db, ev, &effect, catalog_changed);
            true
        }
        Ok(Err(err)) | Err(err) if is_permanent_error(&err) => {
            // Deterministic failure: retrying cannot help. Remember the id (so it is not retried) and acknowledge.
            warn!(error = %err, event = %ev.id, event_type = %ev.event_type, "Mobil hodisa qo'llanmadi (doimiy xato)");
            match db.with_conn(|conn| {
                let tx = conn.transaction()?;
                mark_processed_in(&tx, &ev.id)?;
                tx.commit()?;
                Ok(())
            }) {
                Ok(()) => true,
                Err(e) => {
                    warn!(error = %e, event = %ev.id, "Mobil hodisani belgilab bo'lmadi — qayta uriniladi");
                    false
                }
            }
        }
        Ok(Err(err)) | Err(err) => {
            // Transient (DB busy/locked): NOT acknowledged, the phone retries.
            warn!(error = %err, event = %ev.id, "Mobil hodisani qo'llashda vaqtinchalik xato");
            false
        }
    }
}

fn finish_effect(db: &Database, ev: &MobileOutboxEvent, effect: &Effect, catalog_changed: &mut bool) {
    if effect.changed {
        *catalog_changed = true;
    }
    for w in &effect.warnings {
        db.record_warn("Telefon hodisasi", w, &ev.id);
    }
    // A phone-made product may be exactly what a deferred stock event was waiting for.
    if ev.event_type == "product_upsert" && effect.changed && db.retry_deferred_remote_events() {
        *catalog_changed = true;
    }
}

fn product_key(payload: &serde_json::Value) -> (&str, &str) {
    (
        payload.get("product_id").and_then(|x| x.as_str()).unwrap_or(""),
        payload.get("barcode").and_then(|x| x.as_str()).unwrap_or(""),
    )
}

/// `retry` = re-running an event that was deferred earlier (it is already marked processed).
fn apply_effect(tx: &rusqlite::Connection, ev: &MobileOutboxEvent, retry: bool) -> DbResult<Effect> {
    match ev.event_type.as_str() {
        "product_upsert" => {
            let Ok(mut prod) = serde_json::from_value::<Product>(ev.payload.clone()) else {
                return Ok(Effect::none()); // Drop malformed event instead of infinite retry
            };
            // Always stamp with POS server's authoritative clock so PC vs Android clock skew
            // never drops mobile edits/deletes during LWW timestamp comparison.
            prod.updated_at = now_iso();
            if prod.created_at.trim().is_empty() {
                prod.created_at = prod.updated_at.clone();
            }
            // Catalog edits from Mobile must never reset live stock (stock moves only via delta events).
            // Local merge + cloud copy (outbox, under the phone's own event id) are in the caller's transaction.
            // Cafe: optional `track_stock` (absent = keep the local value); the cloud copy carries it too.
            let track_stock = ev.payload.get("track_stock").and_then(serde_json::Value::as_bool);
            let (_, warnings) = Database::merge_phone_product_edit_in(tx, &prod, &ev.id, track_stock)?;
            Ok(Effect { changed: true, warnings })
        }
        "stock_intake" => {
            let v = &ev.payload;
            let (pid_raw, barcode) = product_key(v);
            let Some(product_id) = resolve_product_id_in(tx, pid_raw, barcode)? else {
                if !retry {
                    crate::db::remote::store_deferred(tx, &ev.id, "lan", &ev.event_type, "", v)?;
                }
                return Ok(Effect::none());
            };
            let packs_qty = v.get("packs_qty").and_then(|x| x.as_i64()).unwrap_or(0);
            let units_qty = v.get("units_qty").and_then(|x| x.as_i64()).unwrap_or(0);
            let unit_cost = v.get("unit_cost").and_then(|x| x.as_i64()).unwrap_or(0);
            let pack_cost = v.get("pack_cost").and_then(|x| x.as_i64()).unwrap_or(0);
            let use_pack_cost = packs_qty > 0 && pack_cost > 0;
            let paid_uzs = v.get("paid_uzs").and_then(|x| x.as_i64()).unwrap_or(0);
            let supplier_name = v
                .get("supplier_name")
                .and_then(|x| x.as_str())
                .unwrap_or("Mobil kirim")
                .to_string();
            let notes = v.get("notes").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let created_by = v
                .get("created_by")
                .and_then(|x| x.as_str())
                .unwrap_or("Mobil")
                .to_string();

            let input = IntakeInput {
                supplier_id: None,
                supplier_name,
                product_id,
                packs_qty,
                units_qty,
                entered_as_pack_cost: use_pack_cost,
                entered_price: if use_pack_cost { pack_cost } else { unit_cost },
                paid_uzs,
                notes,
                created_by,
            };
            Database::record_intake_in(tx, input, Some(&ev.id))?;
            Ok(Effect { changed: true, warnings: Vec::new() })
        }
        "writeoff" => {
            let v = &ev.payload;
            let (pid_raw, barcode) = product_key(v);
            let qty_base = v.get("qty_base").and_then(|x| x.as_i64()).unwrap_or(0);
            if qty_base <= 0 {
                return Ok(Effect::none());
            }
            let Some(product_id) = resolve_product_id_in(tx, pid_raw, barcode)? else {
                if !retry {
                    crate::db::remote::store_deferred(tx, &ev.id, "lan", &ev.event_type, "", v)?;
                }
                return Ok(Effect::none());
            };
            let reason = v
                .get("reason")
                .and_then(|x| x.as_str())
                .unwrap_or("Mobil spisaniye");
            let created_by = v.get("created_by").and_then(|x| x.as_str()).unwrap_or("Mobil");
            Database::record_writeoff_in(tx, &product_id, qty_base, reason, created_by, Some(&ev.id))?;
            Ok(Effect { changed: true, warnings: Vec::new() })
        }
        "inventory_audit" => {
            let Some(items) = ev.payload.get("items").and_then(|x| x.as_array()) else {
                return Ok(Effect::none());
            };
            let now = now_iso();
            // The cloud dedupes stocktakes by their own id, so make sure there is one.
            let mut payload = ev.payload.clone();
            let audit_id = payload
                .get("id")
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .unwrap_or(&ev.id)
                .to_string();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("id".into(), serde_json::Value::String(audit_id.clone()));
            }
            // The same stocktake may also come through the cloud pull (or be re-published by another
            // kassa): applied once, whichever route is first.
            if !retry && crate::db::remote::is_known(tx, &audit_id)? {
                return Ok(Effect::none());
            }
            let (applied, unmatched) = crate::db::remote::apply_audit_items(tx, items, &now)?;
            if !retry {
                // Same transaction: a crash can neither lose the cloud copy nor apply the delta twice.
                enqueue_outbox_as(tx, &ev.id, "inventory_audit", &audit_id, &payload)?;
                crate::db::remote::mark_known(tx, &audit_id)?;
            }
            let rest = crate::db::remote::matchable_items(unmatched);
            if !rest.is_empty() {
                // Products this kassa does not know yet: counted later, when they exist.
                let residual = serde_json::json!({"id": audit_id, "items": rest});
                crate::db::remote::store_deferred(tx, &ev.id, "lan", "inventory_audit", "", &residual)?;
            } else if retry {
                crate::db::remote::delete_deferred(tx, &ev.id)?;
            }
            Ok(Effect { changed: applied, warnings: Vec::new() })
        }
        other => {
            warn!(event_type = %other, event = %ev.id, "Noma'lum mobil hodisa turi e'tiborsiz qoldirildi");
            Ok(Effect::none())
        }
    }
}

/// Retry of a LAN event deferred for an unknown product. Returns true when stock changed.
pub(crate) fn retry_deferred_lan(db: &Database, row: &crate::db::remote::DeferredRow) -> DbResult<bool> {
    let ev = MobileOutboxEvent { id: row.event_id.clone(), event_type: row.event_type.clone(), payload: row.payload.clone() };
    let outcome = db.with_conn(|conn| {
        let tx = conn.transaction()?;
        if ev.event_type != "inventory_audit" {
            let (pid, bc) = product_key(&ev.payload);
            if resolve_product_id_in(&tx, pid, bc)?.is_none() {
                return Ok(Ok(false)); // still unknown
            }
        }
        match apply_effect(&tx, &ev, true) {
            Ok(effect) => {
                if ev.event_type != "inventory_audit" {
                    crate::db::remote::delete_deferred(&tx, &ev.id)?;
                }
                tx.commit()?;
                Ok(Ok(effect.changed))
            }
            Err(err) => {
                drop(tx);
                Ok(Err(err))
            }
        }
    })?;
    match outcome {
        Ok(changed) => Ok(changed),
        Err(err) if is_permanent_error(&err) => {
            db.with_conn(|conn| crate::db::remote::delete_deferred(conn, &ev.id))?;
            db.record_warn("Kechiktirilgan telefon hodisasi noto'g'ri", &err.to_string(), &ev.id);
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// Deterministic failures (bad input / missing entity) can never succeed on retry; everything else
/// (SQLite busy, poisoned lock, I/O) is transient and must be retried by the sender.
pub(crate) fn is_permanent_error(err: &DbError) -> bool {
    matches!(
        err,
        DbError::Validation(_) | DbError::NotFound(_) | DbError::DuplicateMarking(_)
    )
}

pub(crate) fn resolve_product_id_in(conn: &rusqlite::Connection, product_id: &str, barcode: &str) -> DbResult<Option<String>> {
    if !product_id.trim().is_empty() {
        let hit: Option<String> = conn
            .query_row("SELECT id FROM products WHERE id = ?1 AND is_active = 1", params![product_id], |r| r.get(0))
            .optional()?;
        if hit.is_some() {
            return Ok(hit);
        }
    }
    if !barcode.trim().is_empty() {
        return Ok(conn
            .query_row(
                "SELECT id FROM products WHERE is_active = 1 AND (barcode = ?1 OR pack_barcode = ?1) LIMIT 1",
                params![barcode.trim()],
                |r| r.get(0),
            )
            .optional()?);
    }
    Ok(None)
}
