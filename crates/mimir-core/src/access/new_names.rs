//! The name a call gives: as it will stand, and which tools may give a
//! pane one when they open it.

use mimir_proto::control::Tool;

use crate::pane_name;

/// The call with the name it gives as it will stand: without what a name
/// may not hold and without space at its edges. Empty for `NamePane` takes
/// the name away; for `OpenPane`, `ConnectProfile` and `OpenHostSession`
/// it is no name. Called after `valid`.
pub(super) fn with_clean_name(tool: Tool) -> Tool {
    match tool {
        Tool::CreateFolder { name } => Tool::CreateFolder {
            name: pane_name::cleaned(&name).ok().flatten().unwrap_or_default(),
        },
        Tool::RenameFolder { folder, name } => Tool::RenameFolder {
            folder,
            name: pane_name::cleaned(&name).ok().flatten().unwrap_or_default(),
        },
        Tool::NamePane { pane, name } => Tool::NamePane {
            pane,
            name: pane_name::cleaned(&name).ok().flatten().unwrap_or_default(),
        },
        Tool::OpenPane { beside, side, name } => Tool::OpenPane {
            beside,
            side,
            name: clean_new_name(name),
        },
        Tool::ConnectProfile { profile, name } => Tool::ConnectProfile {
            profile,
            name: clean_new_name(name),
        },
        Tool::OpenHostSession {
            profile,
            session,
            name,
        } => Tool::OpenHostSession {
            profile,
            session,
            name: clean_new_name(name),
        },
        Tool::ResumeAgentSession {
            profile,
            project,
            session,
            name,
        } => Tool::ResumeAgentSession {
            profile,
            project,
            session,
            name: clean_new_name(name),
        },
        other => other,
    }
}

/// The name a new pane gets: cleaned, and none if nothing is left of it.
fn clean_new_name(name: Option<String>) -> Option<String> {
    name.and_then(|name| pane_name::cleaned(&name).ok().flatten())
}

/// Whether a call, as it will be carried out, gives the pane it opens a
/// name. The one place that says which tools may do so: the audit log
/// takes the mark from these four and no other.
pub fn names_at_creation(tool: &Tool) -> bool {
    matches!(
        tool,
        Tool::OpenPane { name: Some(_), .. }
            | Tool::ConnectProfile { name: Some(_), .. }
            | Tool::OpenHostSession { name: Some(_), .. }
            | Tool::ResumeAgentSession { name: Some(_), .. }
    )
}
