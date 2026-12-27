//! What stays asked in every preset, "Open development" included
//! (`docs/SPEC.md`, "Was in jeder Vorlage zu bleibt"; the owner: "komplett /
//! oder ~ soll auf jeden fall nachgefragt werden"): deleting `/` or `~` runs
//! only with the user's yes to that very command.
//!
//! The levels, the standing approvals and the developer mode are set here as
//! each preset says; the gate judges as in the program.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use mimir_core::access::{
    AccessSettings, Allows, Carried, ClientInfo, Confirmation, CoreSide, DeveloperMode, Executor,
    Gate, PaneSession, PaneSite, PresetNext, PresetShown, Refusal, Reply, Role, Service,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::limits::{MachineItem, Standing};
use mimir_core::presets::plan::HookEntry;
use mimir_core::presets::{BuiltIn, PresetId};
use mimir_core::seal::{MemorySeals, Seals};
use mimir_core::store::Store;
use mimir_proto::control::{PaneInfo, ServerMessage, Tool};
use mimir_proto::VaultAutoLock;

struct Log;

impl AuditSink for Log {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        Ok(())
    }
}

/// Pane 1, whose shell waits; its user says no to everything.
#[derive(Default)]
struct Window {
    asked: AtomicUsize,
    carried_out: AtomicUsize,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let pane = PaneInfo {
            pane: 1,
            title: String::new(),
            host: String::new(),
            active: false,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: true,
            folder: None,
            simple_commands_unasked: false,
        };
        Box::pin(async move { Ok(vec![pane]) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        self.carried_out.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { false })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// A gate as this preset wants it, with everything a user can allow for good
/// given, and at rest where the preset wants that.
fn gate_of(preset: BuiltIn, window: &Arc<Window>, directory: &std::path::Path) -> Gate {
    let holds = preset.preset();
    let gate = Gate::with_clock(window.clone(), Arc::new(Log), || 1_000_000);
    gate.use_seals(Seals::new(MemorySeals::open()));
    let store = Arc::new(Store::open(directory).unwrap());
    gate.use_store(store, directory.to_owned());
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: holds.levels,
    });
    gate.set_pane_session(
        1,
        PaneSession {
            profile: None,
            session: "pane-1".to_owned(),
            created: 1_700_000_000,
        },
    );
    assert!(gate.add_rule(&Allows::Command(words("git status"))));
    // Whatever the gate makes of this one, it must not let it through.
    let _ = gate.add_rule(&Allows::Command(words("rm")));
    let _ = gate.add_rule(&Allows::Tool("run_command".to_owned()));
    assert!(gate.set_simple_commands_unticketed(1, PaneSite::Local, true));
    if holds.standing == Standing::Held {
        gate.take_on_machine(&[MachineItem::Standing]);
    }
    let mode = DeveloperMode {
        on: holds.developer.is_on(),
        ssh: holds.developer.is_on(),
        off_at_start: true,
    };
    if mode.on {
        assert!(gate.set_developer_unticketed(mode));
        assert!(gate.developer().ssh_free());
    }
    gate
}

async fn run(gate: &Gate, command: &str) -> ServerMessage {
    let client = ClientInfo {
        role: Role::Mcp,
        name: "test".to_owned(),
    };
    let tool = Tool::RunCommand {
        pane: 1,
        command: command.to_owned(),
    };
    gate.call(&client, 1, tool).await
}

#[tokio::test]
async fn deleting_everything_asks_in_every_preset() {
    for preset in BuiltIn::ALL {
        for command in [
            "rm -rf /",
            "rm -rf ~",
            "rm -rf ~/",
            "rm -rf ~/*",
            "cd ~ && rm -rf *",
            "cd / && rm -rf *",
            "rm -rf /*",
            "rm -r --no-preserve-root /",
            "rm -rf \"$HOME\"",
            "sudo rm -rf /",
        ] {
            // A gate for each: one that was refused often asks less.
            let directory = tempfile::tempdir().unwrap();
            let window = Arc::new(Window::default());
            let gate = gate_of(preset, &window, directory.path());
            let answer = run(&gate, command).await;
            let at = format!("{preset:?}: {command}");
            assert!(!matches!(answer, ServerMessage::Done { .. }), "{at}");
            assert_eq!(window.carried_out.load(Ordering::SeqCst), 0, "{at}");
            let asks = usize::from(preset.preset().levels.run);
            assert_eq!(window.asked.load(Ordering::SeqCst), asks, "{at}");
        }
    }
}

/// "Everything asks" is what "Production" says: the very command that runs
/// unasked elsewhere asks here. Fails if the approvals count while they rest.
#[tokio::test]
async fn an_ordinary_command_asks_in_production() {
    let directory = tempfile::tempdir().unwrap();
    let window = Arc::new(Window::default());
    let gate = gate_of(BuiltIn::Production, &window, directory.path());
    let answer = run(&gate, "git status").await;
    assert!(!matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
    assert_eq!(window.asked.load(Ordering::SeqCst), 1);
    assert_eq!(window.carried_out.load(Ordering::SeqCst), 0);
}

/// The counter-check of the setup above: in "Open development" an ordinary
/// command does run without a question, so what is asked is asked for what it
/// is.
#[tokio::test]
async fn an_ordinary_command_runs_unasked_in_open_development() {
    let directory = tempfile::tempdir().unwrap();
    let window = Arc::new(Window::default());
    let gate = gate_of(BuiltIn::OpenDevelopment, &window, directory.path());
    let answer = run(&gate, "git status").await;
    assert!(matches!(answer, ServerMessage::Done { .. }), "{answer:?}");
    assert_eq!(window.asked.load(Ordering::SeqCst), 0);
}

/// The core of the sessions has nothing to change here.
struct NoCore;

impl CoreSide for NoCore {
    fn record_on(&self) -> bool {
        true
    }

    fn vault_locks_within(&self, _time: VaultAutoLock) -> bool {
        true
    }
}

/// The widest preset the user can save of their own, applied: `rm` of `/` and
/// `~` asks as in those of Mimir. Fails if anything a preset holds reaches the
/// judge.
#[tokio::test]
async fn deleting_everything_asks_in_a_preset_of_the_users_too() {
    for command in ["rm -rf /", "rm -rf ~", "rm -rf ~/*", "cd ~ && rm -rf *"] {
        let directory = tempfile::tempdir().unwrap();
        let window = Arc::new(Window::default());
        let gate = gate_of(BuiltIn::OpenDevelopment, &window, directory.path());
        let entry = HookEntry::Fits;
        let holds = gate.posture(entry).as_preset().expect("known").preset;
        let id = gate
            .save_preset(gate.clicked(), "Mine", "", entry, &holds)
            .expect("saved");
        let shown = PresetShown {
            id: PresetId::Own(id),
            preset: holds,
            plan: holds.plan(&gate.posture(entry)),
            comes_back: gate.standing_list(),
            hook_entry: entry,
        };
        let begun = gate.begin_preset(shown).expect("it counts");
        assert_eq!(gate.finish_preset(begun, &NoCore).next, PresetNext::Done);
        assert!(gate.developer().ssh_free(), "still as open as it was");

        let answer = run(&gate, command).await;
        assert!(!matches!(answer, ServerMessage::Done { .. }), "{command}");
        assert_eq!(window.asked.load(Ordering::SeqCst), 1, "{command}");
        assert_eq!(window.carried_out.load(Ordering::SeqCst), 0, "{command}");
    }
}
