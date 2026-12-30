//! What the user does with settings presets, handed to the gate
//! (docs/SPEC.md, "Einstellungsvorlagen"; `mimir_core::access`,
//! `begin_preset`).
//!
//! What a preset restricts holds when [`change_presets`] returns, on the
//! window's thread; the rest has its turn on the thread that may wait for the
//! log ([`GateWork`]), in the order of the clicks. The window hears what came
//! of each.

use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Entity};
use mimir_core::access::{AnswerWay, CoreSide, Gate, PresetNarrowed, Ticket};
use mimir_core::Core;
use mimir_proto::{RecordLevel, Request, Response, VaultAutoLock};
use rust_i18n::t;
use tokio::sync::oneshot;

use crate::access::GateWork;
use crate::hooks_page::HooksSetup;
use crate::preset_view::{hook_entry, not_saved_text};
use crate::settings_page::PresetRequest;
use crate::workspace::Workspace;

/// How long the core has for one of its switches: two small writes and an
/// entry in the log. Longer, and the switch counts as not made.
const CORE_PATIENCE: Duration = Duration::from_secs(30);

/// The two switches the core of the sessions keeps, asked from the thread that
/// may wait.
pub struct SwitchesOfCore(pub Core);

impl SwitchesOfCore {
    /// The core's answer; `None` if there is none in time.
    fn ask(&self, request: Request) -> Option<Response> {
        let answer = self.0.send(request);
        let clock = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .ok()?;
        clock.block_on(async { tokio::time::timeout(CORE_PATIENCE, answer).await.ok() })
    }
}

impl CoreSide for SwitchesOfCore {
    fn record_on(&self) -> bool {
        let level = RecordLevel::Actions;
        matches!(
            self.ask(Request::SetLocalRecordLevel { level }),
            Some(Response::RecordStatus { .. })
        )
    }

    fn vault_locks_within(&self, time: VaultAutoLock) -> bool {
        matches!(
            self.ask(Request::SetVaultAutoLock { auto_lock: time }),
            Some(Response::VaultLocking { .. })
        )
    }
}

/// What came of a request, for the window.
enum Told {
    Narrowed(PresetNarrowed),
    Lines(Vec<String>),
}

/// Who carries it out.
pub struct Owners<'a> {
    pub work: &'a GateWork,
    pub gate: &'a Arc<Gate>,
    pub core: &'a Core,
    /// Where the settings of Claude Code are, for the entry of the checking
    /// hook.
    pub setup: &'a HooksSetup,
}

/// Carries out what the page asked. `after` is called on the thread once it is
/// done.
pub fn change_presets(
    owners: Owners<'_>,
    request: &PresetRequest,
    workspace: &Entity<Workspace>,
    after: impl FnOnce() + Send + 'static,
    cx: &mut App,
) {
    let Owners {
        work,
        gate,
        core,
        setup,
    } = owners;
    let (tell, told) = oneshot::channel();
    match request.clone() {
        PresetRequest::Apply(shown) => match gate.begin_preset(*shown) {
            Err(_) => {
                let said = vec![t!("preset.overtaken_whole").into_owned()];
                let _ = tell.send(Told::Lines(said));
                after();
            }
            Ok(begun) => {
                let (gate, core) = (Arc::clone(gate), SwitchesOfCore(core.clone()));
                work.push(move || {
                    let _ = tell.send(Told::Narrowed(gate.finish_preset(begun, &core)));
                    after();
                });
            }
        },
        PresetRequest::Save { name, note, shown } => {
            let setup = setup.clone();
            work.give(gate, move |gate, clicked| {
                let entry = hook_entry(&setup);
                let saved = gate.save_preset(clicked, &name, &note, entry, &shown);
                let said = match saved {
                    Ok(_) => t!("preset.saved").into_owned(),
                    Err(why) => not_saved_text(why),
                };
                let _ = tell.send(Told::Lines(vec![said]));
                after();
            });
        }
        PresetRequest::Rename { id, name, note } => work.give(gate, move |gate, clicked| {
            let said = match gate.rename_preset(clicked, &id, &name, &note) {
                Ok(()) => t!("preset.saved").into_owned(),
                Err(why) => not_saved_text(why),
            };
            let _ = tell.send(Told::Lines(vec![said]));
            after();
        }),
        PresetRequest::Delete { id } => {
            // From this moment on a yes that still waits is void: it may be
            // about this very preset.
            gate.taken_away();
            let gate = Arc::clone(gate);
            work.push(move || {
                let said = if gate.remove_preset(&id) {
                    t!("preset.deleted")
                } else {
                    t!("preset.not_deleted")
                };
                let _ = tell.send(Told::Lines(vec![said.into_owned()]));
                after();
            });
        }
    }
    let workspace = workspace.downgrade();
    cx.spawn(async move |cx| {
        let Ok(told) = told.await else {
            return;
        };
        let _ = workspace.update(cx, |workspace, cx| match told {
            Told::Narrowed(narrowed) => workspace.preset_narrowed(narrowed, cx),
            Told::Lines(lines) => workspace.say_of_presets(lines, cx),
        });
    })
    .detach();
}

/// The user said yes to the list under this ticket: the gate opens all of it
/// or nothing, and the window hears which.
pub fn open_preset(
    work: &GateWork,
    gate: &Arc<Gate>,
    (ticket, way): (u64, AnswerWay),
    workspace: &Entity<Workspace>,
    after: impl FnOnce() + Send + 'static,
    cx: &mut App,
) {
    let (tell, told) = oneshot::channel();
    work.give_and_say(
        gate,
        move |gate, clicked| gate.open_preset(Ticket(ticket), way, clicked),
        // Said with the rest of the answer, and not as a notice beside it.
        move |opened, why| {
            let _ = tell.send((opened, why.cloned()));
            after();
        },
    );
    let workspace = workspace.downgrade();
    cx.spawn(async move |cx| {
        if let Ok((opened, why)) = told.await {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.preset_opened(&opened, why.as_ref(), cx);
            });
        }
    })
    .detach();
}
