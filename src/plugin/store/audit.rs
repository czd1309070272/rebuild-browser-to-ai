//! Fast operational lookups. The cursor is a local cache, never a signed trust anchor.
use super::*;
use rusqlite::{Transaction, TransactionBehavior};

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("
    CREATE TABLE IF NOT EXISTS checked_head(singleton INTEGER PRIMARY KEY CHECK(singleton=1),seq INTEGER,hash TEXT);
    CREATE TRIGGER IF NOT EXISTS audit_updated AFTER UPDATE ON events BEGIN DELETE FROM checked_head; END;
    CREATE TRIGGER IF NOT EXISTS audit_deleted AFTER DELETE ON events BEGIN DELETE FROM checked_head; END;
    CREATE TRIGGER IF NOT EXISTS audit_replaced AFTER INSERT ON events BEGIN DELETE FROM checked_head WHERE seq>=NEW.seq; END;
    CREATE INDEX IF NOT EXISTS audit_activation ON events(json_extract(body,'$.id'),seq)
        WHERE json_extract(body,'$.op') IN ('enable','rollback','update');
    CREATE INDEX IF NOT EXISTS audit_report ON events(json_extract(body,'$.id'),json_extract(body,'$.digest'),seq)
        WHERE json_extract(body,'$.op')='test';
    CREATE INDEX IF NOT EXISTS audit_task ON events(json_extract(body,'$.id'),json_extract(body,'$.detail.task'),seq);
    CREATE INDEX IF NOT EXISTS audit_grant ON events(json_extract(body,'$.id'),json_extract(body,'$.detail.approvedTask'),seq)
        WHERE json_extract(body,'$.op')='grant';")?;
    Ok(())
}

impl Store {
    fn verify_chain(&self, filter: Option<&str>) -> Result<Vec<Value>> {
        // Explicit history queries always start at genesis, regardless of the cache.
        let (mut seq, mut prev): (i64, String) = if filter.is_none() {
            self.db
                .query_row(
                    "SELECT seq,hash FROM checked_head WHERE singleton=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let start = seq;
        let mut stmt = self
            .db
            .prepare("SELECT seq,body,hash FROM events WHERE seq>? ORDER BY seq")?;
        let mut rows = stmt.query([seq])?;
        let mut events = vec![];
        while let Some(row) = rows.next()? {
            seq += 1;
            let body: String = row.get(1)?;
            let hash: String = row.get(2)?;
            let value: Value = serde_json::from_str(&body)?;
            ensure!(
                row.get::<_, i64>(0)? == seq
                    && digest(body.as_bytes()) == hash
                    && value["prev"] == prev,
                "broken audit chain"
            );
            if filter.is_some_and(|id| id.is_empty() || value["id"] == id) {
                events.push(value);
            }
            prev = hash;
        }
        if filter.is_none() && seq != start {
            self.db.execute(
                "INSERT OR REPLACE INTO checked_head VALUES(1,?,?)",
                params![seq, prev],
            )?;
        }
        Ok(events)
    }

    pub fn events(&self, id: &str) -> Result<Vec<Value>> {
        self.verify_chain(Some(id))
    }

    // Use the caller's activation transaction if present. Other readers update
    // the cursor and resolve their evidence in one consistent DB snapshot.
    pub fn evidence(
        &self,
        id: &str,
        hash: &str,
        task: Option<&str>,
        preview: Option<&str>,
    ) -> Result<Vec<Value>> {
        let tx = if self.db.is_autocommit() {
            Some(Transaction::new_unchecked(
                &self.db,
                TransactionBehavior::Immediate,
            )?)
        } else {
            None
        };
        self.verify_chain(None)?;
        let mut stmt=self.db.prepare("
            SELECT body FROM events WHERE seq IN (
              SELECT max(seq) FROM events WHERE json_extract(body,'$.id')=?1
                AND json_extract(body,'$.op') IN ('enable','rollback','update')
              UNION ALL SELECT max(seq) FROM events WHERE json_extract(body,'$.id')=?1
                AND json_extract(body,'$.op')='test' AND json_extract(body,'$.digest')=?2
              UNION ALL SELECT seq FROM events WHERE json_extract(body,'$.id')=?1
                AND json_extract(body,'$.detail.task') IN (?3,?4)
              UNION ALL SELECT seq FROM events WHERE json_extract(body,'$.id')=?1
                AND json_extract(body,'$.op')='grant' AND json_extract(body,'$.detail.approvedTask')=?3
            ) ORDER BY seq")?;
        let mut rows = stmt.query(params![id, hash, task, preview])?;
        let mut events = vec![];
        while let Some(row) = rows.next()? {
            events.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
        }
        if let Some(tx) = tx {
            tx.commit()?;
        }
        Ok(events)
    }
}
