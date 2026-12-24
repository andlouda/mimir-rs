//! The records that panes run or ran isolated, asked of the core for the
//! page "Sessions" (docs/SPEC.md, "Seite Sitzungen", "Isolierte Panes").
//! The window asks as the user, names the machine of each record and
//! keeps nothing: the page shows what the core said.

use gpui::{Context, Entity};
use mimir_proto::{IsolatedPaneRecord, Request, Response};

use super::super::Workspace;
use super::now_ms;
use crate::sessions_page::{RecordLine, Records};

impl Workspace {
    /// A record as the page shows it: the machine by the name of its
    /// profile, or by the id where the profile is gone.
    fn record_line(&self, record: IsolatedPaneRecord) -> RecordLine {
        let machine = record.profile.map(|id| {
            if self.profiles.iter().any(|known| known.id == id) {
                self.host_label(&id)
            } else {
                id
            }
        });
        RecordLine {
            pane: record.pane,
            machine,
            since_ms: record.since_ms,
            until_ms: record.until_ms,
            lifted_ms: record.lifted_ms,
            sealed: record.sealed,
        }
    }

    /// Asks the core which panes run or ran isolated and hands the answer
    /// to the page, if it still stands. Asked when the page opens and when
    /// it reads again; the core answers with a locked vault too.
    pub(super) fn ask_for_isolated_panes(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.sessions_page().map(Entity::downgrade) else {
            return;
        };
        let answer = self.client.send(Request::IsolatedPaneRecords {});
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let records = match answer {
                    Response::IsolatedPaneRecords { records, more } => Records::Answered {
                        lines: records
                            .into_iter()
                            .map(|record| this.record_line(record))
                            .collect(),
                        more,
                        now_ms: now_ms(),
                    },
                    Response::Error { code, message } => {
                        Records::Refused(crate::refusal::reason(code, &message))
                    }
                    // Not an answer to this question: none is known.
                    _ => Records::Answered {
                        lines: Vec::new(),
                        more: false,
                        now_ms: now_ms(),
                    },
                };
                let _ = page.update(cx, |page, cx| page.set_records(records, cx));
            });
        })
        .detach();
    }
}
