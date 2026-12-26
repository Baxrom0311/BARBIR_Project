//! Database: crash logs operations (moved out of db/mod.rs).
#![allow(unused_imports)]
use super::*;

impl Database {
    pub fn record_crash_log(&self, rec: &CrashLogRecord) -> DbResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO crash_logs (
                    id, device_id, store_name, app_version, os_info, level,
                    title, message, stack_trace, context, occurred_at, status
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'pending')",
                params![
                    rec.id,
                    rec.device_id,
                    rec.store_name,
                    rec.app_version,
                    rec.os_info,
                    rec.level,
                    rec.title,
                    rec.message,
                    rec.stack_trace,
                    rec.context,
                    rec.occurred_at,
                ],
            )?;
            Ok(())
        })
    }

    pub fn pending_crash_log_count(&self) -> DbResult<i64> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM crash_logs WHERE status = 'pending'",
                [],
                |row| row.get(0),
            )?;
            Ok(count)
        })
    }

    pub fn fetch_pending_crash_logs(&self, limit: i64) -> DbResult<Vec<CrashLogRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, device_id, store_name, app_version, os_info, level,
                        title, message, stack_trace, context, occurred_at
                 FROM crash_logs
                 WHERE status = 'pending'
                 ORDER BY occurred_at ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], |row| {
                Ok(CrashLogRecord {
                    id: row.get(0)?,
                    device_id: row.get(1)?,
                    store_name: row.get(2)?,
                    app_version: row.get(3)?,
                    os_info: row.get(4)?,
                    level: row.get(5)?,
                    title: row.get(6)?,
                    message: row.get(7)?,
                    stack_trace: row.get(8)?,
                    context: row.get(9)?,
                    occurred_at: row.get(10)?,
                })
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
    }

    pub fn mark_crash_logs_synced(&self, ids: &[String]) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for id in ids {
                tx.execute(
                    "UPDATE crash_logs SET status = 'synced', synced_at = ?1 WHERE id = ?2",
                    params![now, id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn mark_crash_logs_attempt_failed(&self, ids: &[String]) -> DbResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for id in ids {
                tx.execute(
                    "UPDATE crash_logs SET attempts = attempts + 1 WHERE id = ?1",
                    params![id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }
}
