//! The section "Keyboard shortcuts" of the page "Settings": every shortcut
//! as the keys to press, each key in its cap, in the groups of
//! [`crate::shortcuts`], and beside the keys what they do.

use super::*;

/// A row with a shortcut as the keys to press, and what they do. The row
/// and its keys carry their place in [`shortcuts::all`].
fn shortcut_row(index: usize, shortcut: &Shortcut) -> Div {
    let label = shortcut.label;
    // The caps stand in the middle of the first line of the row, whatever
    // their height.
    let keys = page::cell(FIRST_COLUMN)
        .debug_selector(move || format!("settings-keys-{index}"))
        .min_h(m(ROW_HEIGHT))
        .flex()
        .items_center()
        .child(page::keys(&shortcuts::display(shortcut.keys)));
    // Where hardly a word fits beside the keys, what they do stands under them.
    div()
        .debug_selector(move || format!("settings-shortcut-{index}"))
        .w_full()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(m(COLUMN_GAP))
        .child(keys)
        .child(
            div()
                .debug_selector(move || format!("settings-shortcut-{index}-words"))
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(m(SHORTCUT_WORDS_MIN))
                .max_w_full()
                .py(m(ROW_INSET))
                .child(t!(label).into_owned()),
        )
}

/// The name of a group of shortcuts.
fn scope_name(scope: Scope) -> String {
    match scope {
        Scope::Window => t!("settings.scope_window").into_owned(),
        Scope::Pane => t!("settings.scope_pane").into_owned(),
        Scope::Sidebar => t!("settings.scope_sidebar").into_owned(),
        Scope::AgentPanel => t!("settings.scope_agent_panel").into_owned(),
    }
}

/// The shortcuts in their groups, each under its name on a hairline
/// ([`page_parts::group`]). The rows of a group have no line between them:
/// the caps of their keys set them apart already.
pub(super) fn shortcut_groups() -> Vec<Div> {
    let mut children = Vec::new();
    for scope in Scope::ALL {
        let rows: Vec<Div> = shortcuts::all()
            .iter()
            .enumerate()
            .filter(|(_, shortcut)| shortcut.scope == scope)
            .map(|(index, shortcut)| shortcut_row(index, shortcut))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let name = page_parts::group(scope_name(scope));
        // The first group stands right under the head of the section. The
        // others keep the room a group has above it.
        let name = if children.is_empty() {
            name.mt(m(0.))
        } else {
            name
        };
        children.push(name);
        children.extend(rows);
    }
    children
}
