//! Abuse reports (SEAT_API.md §7, CR-S150; the `report` table of CR-S152): MKWMP's model without a
//! `kind`. A report is tied to its reporter by (name key, the profile's `created_ms`), so a later
//! holder of the name neither sees nor inherits it, and to the reported name by value only (no
//! foreign key): a report about a player outlives that player's profile. Nothing here logs; the
//! owner reads reports on the VM's terminal only.

use crate::name_key;
use crate::store::{Profile, Registry, StoreError};
use fi_protocol::seat::{REPORT_DETAILS_MAX, REPORT_KEEP_DAYS, REPORT_REASONS, Report};
use rusqlite::{OptionalExtension, Transaction, params};

const DAY_MS: i64 = 86_400_000;

/// Why a report is refused (SEAT_API.md §7).
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    /// 400 `REPORT_SELF`.
    #[error("self")]
    SelfName,
    /// 400 `REPORT_INVALID` (a bad `reason`).
    #[error("invalid reason")]
    Invalid,
    /// 404 `REPORT_UNKNOWN` (no such live, named, unbanned gamertag).
    #[error("unknown")]
    Unknown,
    /// 409 `REPORT_ACTIVE` (withdraw the open one first).
    #[error("active")]
    Active,
    /// 404 `REPORT_NOT_FOUND` (withdraw, close or delete of nothing).
    #[error("not found")]
    NotFound,
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for ReportError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(StoreError(e))
    }
}

/// Printable text only: control characters but `\n` become a space, then trimmed and cut to `max`
/// characters (MKWMP's `clean_text`).
pub fn clean_text(s: &str, max: usize) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect();
    t.trim().chars().take(max).collect()
}

fn secs(ms: i64) -> u64 {
    u64::try_from(ms.div_euclid(1000)).unwrap_or(0)
}

const COLS: &str =
    "id, reporter_name, reported_name, reported_created_ms, reason, details, created_ms,
    status, closed_ms, outcome";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Report> {
    Ok(Report {
        id: r.get(0)?,
        reporter: r.get(1)?,
        reported: r.get(2)?,
        reported_created: secs(r.get(3)?),
        reason: r.get(4)?,
        details: r.get(5)?,
        created: secs(r.get(6)?),
        status: r.get(7)?,
        closed: r.get::<_, Option<i64>>(8)?.map(secs),
        outcome: r.get(9)?,
    })
}

/// Deletes every report `key` (the holder created at `created_ms`) filed (self delete, reset).
pub(crate) fn delete_filed(
    tx: &Transaction<'_>,
    key: &str,
    created_ms: i64,
) -> Result<usize, rusqlite::Error> {
    tx.execute(
        "DELETE FROM report WHERE reporter_key = ?1 AND reporter_created_ms = ?2",
        params![key, created_ms],
    )
}

impl Registry {
    /// `POST /seat/v1/reports`: `reporter` reports `other_name`.
    pub fn report_file(
        &mut self,
        reporter: &Profile,
        other_name: &str,
        reason: &str,
        details: &str,
        now: i64,
    ) -> Result<Report, ReportError> {
        if name_key(other_name.trim()) == reporter.key {
            return Err(ReportError::SelfName);
        }
        if !REPORT_REASONS.contains(&reason) {
            return Err(ReportError::Invalid);
        }
        let details = clean_text(details, REPORT_DETAILS_MAX);
        let other = match self.named(other_name.trim())? {
            Some(p) if !p.banned => p,
            _ => return Err(ReportError::Unknown),
        };
        let tx = self.conn_mut().transaction()?;
        let open: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM report WHERE reporter_key = ?1
                AND reporter_created_ms = ?2 AND status = 'open')",
            params![reporter.key, reporter.created_ms],
            |r| r.get(0),
        )?;
        if open {
            return Err(ReportError::Active);
        }
        tx.execute(
            "INSERT INTO report (reporter_key, reporter_created_ms, reporter_name, reported_key,
                reported_name, reported_created_ms, reason, details, created_ms, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'open')",
            params![
                reporter.key,
                reporter.created_ms,
                reporter.gamertag,
                other.key,
                other.gamertag,
                other.created_ms,
                reason,
                details,
                now
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Report {
            id,
            reporter: reporter.gamertag.clone(),
            reported: other.gamertag,
            reported_created: secs(other.created_ms),
            reason: reason.to_owned(),
            details,
            created: secs(now),
            status: "open".into(),
            closed: None,
            outcome: None,
        })
    }

    /// `GET /seat/v1/reports`: `reporter`'s open report (this holder of the name only).
    pub fn report_open(&self, reporter: &Profile) -> Result<Option<Report>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLS} FROM report WHERE reporter_key = ?1 AND reporter_created_ms = ?2
                     AND status = 'open'"
                ),
                params![reporter.key, reporter.created_ms],
                row,
            )
            .optional()?)
    }

    /// `DELETE /seat/v1/reports`: withdraws (deletes) `reporter`'s open report.
    pub fn report_withdraw(&mut self, reporter: &Profile) -> Result<(), ReportError> {
        let n = self.conn().execute(
            "DELETE FROM report WHERE reporter_key = ?1 AND reporter_created_ms = ?2
             AND status = 'open'",
            params![reporter.key, reporter.created_ms],
        )?;
        if n == 0 {
            return Err(ReportError::NotFound);
        }
        Ok(())
    }

    /// `fi-lobby reports [open|closed|all]`: oldest first. `None` for another filter.
    pub fn reports(&self, status: &str) -> Result<Option<Vec<Report>>, StoreError> {
        let filter = match status {
            "open" | "closed" => "WHERE status = ?1",
            "all" => "WHERE ?1 = ?1",
            _ => return Ok(None),
        };
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {COLS} FROM report {filter} ORDER BY created_ms, id"
        ))?;
        let list = stmt
            .query_map(params![status], row)?
            .collect::<Result<_, _>>()?;
        Ok(Some(list))
    }

    /// `fi-lobby report close <id> <outcome>`: reviewed, with the owner's note.
    pub fn report_close(&mut self, id: i64, outcome: &str, now: i64) -> Result<(), ReportError> {
        let n = self.conn().execute(
            "UPDATE report SET status = 'closed', closed_ms = ?2, outcome = ?3 WHERE id = ?1",
            params![id, now, clean_text(outcome, REPORT_DETAILS_MAX)],
        )?;
        if n == 0 {
            return Err(ReportError::NotFound);
        }
        Ok(())
    }

    /// `fi-lobby report delete <id>`.
    pub fn report_delete(&mut self, id: i64) -> Result<(), ReportError> {
        let n = self
            .conn()
            .execute("DELETE FROM report WHERE id = ?1", params![id])?;
        if n == 0 {
            return Err(ReportError::NotFound);
        }
        Ok(())
    }

    /// Deletes every report filed more than [`REPORT_KEEP_DAYS`] before `now` (at start and
    /// hourly). Answers how many.
    pub fn report_sweep(&mut self, now: i64) -> Result<usize, StoreError> {
        let keep = i64::try_from(REPORT_KEEP_DAYS).unwrap_or(90) * DAY_MS;
        Ok(self.conn().execute(
            "DELETE FROM report WHERE created_ms < ?1",
            params![now - keep],
        )?)
    }
}
