//! Database: outbox operations (moved out of db/mod.rs).
#![allow(unused_imports)]
use super::*;

impl Database {
    /// Prunes already-synced outbox/crash/idempotency records older than 30 days so local DB stays compact.
    pub fn prune_synced_queues(&self) -> DbResult<()> {
        let cutoff = (Utc::now() - Duration::days(30)).to_rfc3339();
        self.with_conn(|conn| {
            let _ = conn.execute(
                "DELETE FROM sync_outbox WHERE status = 'synced' AND synced_at IS NOT NULL AND synced_at < ?1",
                params![cutoff],
            );
            let _ = conn.execute(
                "DELETE FROM crash_logs WHERE status = 'synced' AND synced_at IS NOT NULL AND synced_at < ?1",
                params![cutoff],
            );
            // `applied_remote_events` is deliberately NEVER pruned: the pull cursor can be reset to 0 (server log
            // restored) and the replay must still recognise every event already applied, or stock would double-count.
            let _ = conn.execute(
                "DELETE FROM processed_mobile_events WHERE processed_at < ?1",
                params![cutoff],
            );
            Ok(())
        })
    }

    pub fn pending_outbox_count(&self) -> DbResult<i64> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sync_outbox WHERE status = 'pending'",
                [],
                |row| row.get(0),
            )?;
            Ok(count)
        })
    }

    /// Oldest first by INSERTION order (`rowid`), never by the wall clock: a clock set back (dead CMOS battery, time
    /// sync after a long offline period) must not reorder events, e.g. a refund ahead of its sale.
    pub fn fetch_pending_outbox(&self, limit: i64) -> DbResult<Vec<OutboxEvent>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, event_type, entity_id, payload, created_at
                 FROM sync_outbox
                 WHERE status = 'pending'
                 ORDER BY rowid ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], |row| {
                let payload_str: String = row.get(3)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    payload_str,
                    row.get::<_, String>(4)?,
                ))
            })?;

            let mut out = Vec::new();
            for item in rows {
                let (id, event_type, entity_id, payload_str, created_at) = item?;
                let payload = serde_json::from_str(&payload_str)
                    .unwrap_or_else(|_| serde_json::json!({ "raw": payload_str }));
                out.push(OutboxEvent {
                    id,
                    event_type,
                    entity_id,
                    payload,
                    created_at,
                });
            }
            Ok(out)
        })
    }

    pub fn mark_outbox_synced(&self, ids: &[String]) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for id in ids {
                tx.execute(
                    "UPDATE sync_outbox SET status = 'synced', synced_at = ?1, last_error = NULL WHERE id = ?2",
                    params![now, id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn mark_outbox_attempt_failed(&self, ids: &[String], error_msg: &str) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for id in ids {
                // Park the event as 'failed' once it exhausted its attempts so one poison event
                // can never block the rest of the queue forever.
                tx.execute(
                    "UPDATE sync_outbox SET attempts = attempts + 1, last_error = ?1,
                        status = CASE WHEN attempts + 1 >= ?3 THEN 'failed' ELSE status END
                     WHERE id = ?2 AND status = 'pending'",
                    params![error_msg, id, MAX_OUTBOX_ATTEMPTS],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Records a transient error (e.g. network down) WITHOUT consuming an attempt.
    pub fn note_outbox_error(&self, ids: &[String], error_msg: &str) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for id in ids {
                tx.execute(
                    "UPDATE sync_outbox SET last_error = ?1 WHERE id = ?2 AND status = 'pending'",
                    params![error_msg, id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Permanently parks events the server rejected as malformed.
    pub fn mark_outbox_rejected(&self, ids: &[String], error_msg: &str) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for id in ids {
                tx.execute(
                    "UPDATE sync_outbox SET status = 'failed', last_error = ?1 WHERE id = ?2 AND status = 'pending'",
                    params![error_msg, id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Moves every `failed` event back to `pending` with a fresh attempt counter (owner action
    /// "Qayta urinish"). Returns how many events were re-queued. Nothing is deleted.
    pub fn requeue_failed_outbox(&self) -> DbResult<i64> {
        self.with_conn(|conn| {
            let n = conn.execute(
                "UPDATE sync_outbox SET status = 'pending', attempts = 0 WHERE status = 'failed'",
                [],
            )?;
            Ok(n as i64)
        })
    }

    /// The most recent error text of the `failed` events (empty when none), for the owner's sync screen.
    pub fn failed_outbox_reason(&self) -> DbResult<String> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT COALESCE(last_error, '') FROM sync_outbox WHERE status = 'failed'
                 ORDER BY rowid DESC LIMIT 1",
            )?;
            let mut rows = stmt.query([])?;
            let reason = match rows.next()? {
                Some(row) => row.get::<_, String>(0)?,
                None => String::new(),
            };
            Ok(reason)
        })
    }

    /// When the server last accepted an event (`synced_at` of the newest `synced` row), `None` when nothing was
    /// delivered yet (or only rows older than the 30-day prune). Survives restarts, unlike the in-memory light.
    pub fn last_outbox_synced_at(&self) -> DbResult<Option<String>> {
        self.with_conn(|conn| {
            let last: Option<String> = conn.query_row(
                "SELECT MAX(synced_at) FROM sync_outbox WHERE status = 'synced'",
                [],
                |row| row.get(0),
            )?;
            Ok(last)
        })
    }

    /// Number of events parked as `failed` (need manual attention).
    pub fn failed_outbox_count(&self) -> DbResult<i64> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sync_outbox WHERE status = 'failed'",
                [],
                |row| row.get(0),
            )?;
            Ok(count)
        })
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn pending_events_go_out_in_insertion_order_even_when_the_clock_went_backwards() {
        let db = Database::open_in_memory().expect("db");
        db.with_conn(|conn| {
            conn.execute("DELETE FROM sync_outbox", [])?;
            // Inserted first, but stamped with the LATEST wall-clock time (the clock was set back afterwards).
            for (id, at) in [
                ("e1-sale", "2026-12-20T10:00:00+00:00"),
                ("e2-refund", "2026-12-19T09:00:00+00:00"),
                ("e3-intake", "2026-12-18T08:00:00+00:00"),
            ] {
                conn.execute(
                    "INSERT INTO sync_outbox (id, event_type, entity_id, payload, status, created_at)
                     VALUES (?1, 'sale', ?1, '{}', 'pending', ?2)",
                    params![id, at],
                )?;
            }
            Ok(())
        })
        .expect("seed");
        let ids: Vec<String> = db.fetch_pending_outbox(10).expect("fetch").into_iter().map(|e| e.id).collect();
        assert_eq!(ids, vec!["e1-sale", "e2-refund", "e3-intake"]);
        let first_two: Vec<String> = db.fetch_pending_outbox(2).expect("fetch").into_iter().map(|e| e.id).collect();
        assert_eq!(first_two, vec!["e1-sale", "e2-refund"]);
    }

    #[test]
    fn reset_is_refused_while_unsent_events_exist_unless_confirmed() {
        let db = Database::open_in_memory().expect("db");
        db.with_conn(|conn| {
            conn.execute("DELETE FROM sync_outbox", [])?;
            conn.execute(
                "INSERT INTO sync_outbox (id, event_type, entity_id, payload, status, created_at)
                 VALUES ('p1', 'sale', 'p1', '{}', 'pending', '2026-12-20T10:00:00+00:00'),
                        ('f1', 'sale', 'f1', '{}', 'failed', '2026-12-20T10:01:00+00:00')",
                [],
            )?;
            Ok(())
        })
        .expect("seed");
        assert_eq!(db.unsent_outbox_count().expect("count"), 2);
        let err = db.reset_business_data_guarded(None, false).expect_err("refused");
        assert!(err.to_string().contains("yuborilmagan 2 ta hodisa yo'qoladi"), "{err}");
        assert_eq!(db.unsent_outbox_count().expect("count"), 2, "nothing deleted by the refusal");
        db.reset_business_data_guarded(None, true).expect("confirmed reset");
        assert_eq!(db.unsent_outbox_count().expect("count"), 0);
    }

    #[test]
    fn reset_is_aborted_when_the_safety_backup_fails() {
        let db = Database::open_in_memory().expect("db");
        db.create_supplier_with_deadline("Saqlanishi kerak", "+998 90 123 45 67", "", 0, "").expect("supplier");
        // A backup folder below a regular file can never be created.
        let dir = crate::fsutil::test_dir("reset-backup-fail");
        let file = dir.join("not-a-folder");
        std::fs::write(&file, b"x").expect("file");
        let bad_dir = file.join("backups");
        let err = db.reset_business_data_guarded(Some(&bad_dir), true).expect_err("aborted");
        assert!(err.to_string().contains("zaxira yaratilmadi"), "{err}");
        assert_eq!(db.list_suppliers().expect("list").len(), 1, "data untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
