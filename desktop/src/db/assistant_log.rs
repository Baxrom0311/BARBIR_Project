//! Journal of the AI assistant's proposed actions and what the owner decided (Ombor -> AI yordamchi -> Amallar jurnali).
#![allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantLogEntry {
    pub created_at: String,
    pub actor: String,
    pub tool: String,
    pub summary: String,
    /// "done", "dismissed" or "failed"
    pub outcome: String,
    pub detail: String,
}

impl Database {
    pub fn log_assistant_action(&self, actor: &str, tool: &str, summary: &str, outcome: &str, detail: &str) -> DbResult<()> {
        let (id, now) = (new_id(), now_iso());
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO assistant_log (id, created_at, actor, tool, summary, outcome, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, now, actor, tool, summary, outcome, detail],
            )?;
            Ok(())
        })
    }

    /// Newest first.
    pub fn list_assistant_log(&self, limit: i64) -> DbResult<Vec<AssistantLogEntry>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT created_at, actor, tool, summary, outcome, detail FROM assistant_log
                 ORDER BY created_at DESC, rowid DESC LIMIT ?1",
            )?;
            let rows = stmt
                .query_map(params![limit], |r| {
                    Ok(AssistantLogEntry {
                        created_at: r.get(0)?,
                        actor: r.get(1)?,
                        tool: r.get(2)?,
                        summary: r.get(3)?,
                        outcome: r.get(4)?,
                        detail: r.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}
