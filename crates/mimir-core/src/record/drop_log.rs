//! The [`DropLog`] of a run: what is pushed out of the record by a size is
//! written into the log of hooks before it goes
//! ([`crate::audit::AuditLog::record_dropped`]): the word
//! [`super::DROPPED_WORD`], the pane where it can be told, the number of
//! entries. Nothing of what the entries said, and nothing a host sent.

use std::sync::Arc;

use super::budget::DropLog;
use crate::audit::AuditLog;

/// Writes into the log of hooks. Without a log nothing is written, and so
/// nothing is pushed out: the store counts the line that needed the room
/// instead of storing it.
pub struct AuditDrops {
    log: Option<Arc<AuditLog>>,
}

impl AuditDrops {
    /// The one for a run with this log of hooks, as the store takes it
    /// ([`super::RecordStore::with_drop_log`]).
    pub fn into_log(log: Option<Arc<AuditLog>>) -> Arc<dyn DropLog> {
        Arc::new(Self { log })
    }
}

impl DropLog for AuditDrops {
    fn dropped(&self, pane: Option<u64>, entries: u64, now_ms: u64) -> bool {
        self.log
            .as_ref()
            .is_some_and(|log| log.record_dropped(now_ms, pane, entries).is_ok())
    }
}
