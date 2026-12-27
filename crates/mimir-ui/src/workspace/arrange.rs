//! Arranging the window for an AI client: the sidebar, the pages Settings,
//! SSH and Log, the groups of the sidebar, the borders between panes, the
//! widths of the sidebar and the agent panel, and the place of a pane
//! (`docs/SPEC.md`, "Werkzeuge zum Anordnen des Fensters").
//!
//! Each does what the key, the click or the drag of the user does, with
//! two differences: a client never takes the keyboard (a page it brings
//! out comes without it, and one the user has open stays until they leave
//! it), and a client never learns of an isolated pane (a group of the
//! sidebar that only isolated panes make is refused as one that is not
//! there). The gate has checked the level and every pane the call names;
//! nothing here reads anything out to the client but fixed words and
//! numbers.

use gpui::{Context, Focusable, Window};
use mimir_core::access::Refusal;
use mimir_proto::control::{Change, Page, PaneSide, Side, Tool, WindowPart};
use mimir_proto::PaneId;

use super::{held_agent_width, no_such, Workspace};
use crate::pane_names;
use crate::sidebar::Target;
use crate::split::{Edge, Rect, SplitTree};

/// What a call is told that names no group a client may know of.
const NO_GROUP: &str = "There is no such group in the sidebar.";

/// What `resize_split` is told for a pane without that border.
const NO_BORDER: &str = "This pane has no border on that side to move.";

/// What `move_pane` is told when a pane cannot be put there.
const NOT_MOVED: &str = "The pane cannot be put there: both panes have to stand in the \
     arrangement, not minimised.";

impl Workspace {
    /// Whether a folder holds an isolated pane. Such a folder is not a
    /// client's to fold, move, rename or remove: "no AI access at all"
    /// includes the group the pane stands in (finding L7 of the audit of
    /// 24 December 2026). `list_folders` still tells the folder, without
    /// that pane.
    fn folder_holds_isolated(&self, folder: &str) -> bool {
        self.pane_folder
            .iter()
            .any(|(pane, id)| id == folder && self.kept_from_clients(*pane))
    }

    /// Whether a pane is one no AI client reaches, for any of the reasons
    /// the gate knows: the user isolated it, a seal holds it back until
    /// the vault is open, or it is a pane of a server. The arranging tools
    /// keep away from all three alike (finding GF-L1: they looked at the
    /// user's isolation only).
    pub(super) fn kept_from_clients(&self, pane: PaneId) -> bool {
        self.isolated.contains(&pane) || self.is_withheld(pane) || self.is_server_pane(pane)
    }

    /// Whether a tool arranges a folder that holds an isolated pane
    /// (`remove_folder`, `rename_folder`, `move_folder`): refused as a
    /// folder that is not there.
    pub(super) fn arranges_a_folder_kept_from_clients(&self, tool: &Tool) -> bool {
        match tool {
            Tool::RemoveFolder { folder }
            | Tool::RenameFolder { folder, .. }
            | Tool::MoveFolder { folder, .. } => self.folder_holds_isolated(folder),
            _ => false,
        }
    }

    /// Whether another arrangement of the panes would move or resize an
    /// isolated pane: its place in the room of the panes is not the same.
    /// A client moves no border an isolated pane stands at and no pane
    /// whose going or coming reshapes one (finding L7).
    fn reshapes_an_isolated_pane(&self, after: &SplitTree<PaneId>) -> bool {
        let kept: Vec<PaneId> = self
            .panes
            .keys()
            .copied()
            .filter(|pane| self.kept_from_clients(*pane))
            .collect();
        if kept.is_empty() {
            return false;
        }
        // Any room does: only whether the shares differ matters.
        let room = Rect {
            x: 0.,
            y: 0.,
            width: 1000.,
            height: 1000.,
        };
        let before = self.tree.layout(room, 0.);
        let after = after.layout(room, 0.);
        let place = |layout: &[(PaneId, Rect)], pane: PaneId| {
            layout
                .iter()
                .find(|(shown, _)| *shown == pane)
                .map(|(_, rect)| *rect)
        };
        kept.iter()
            .any(|pane| place(&before, *pane) != place(&after, *pane))
    }

    /// `Tool::ShowSidebar` and `Tool::HideSidebar`: as Ctrl+Shift+B does.
    pub(super) fn sidebar_for_client(
        &mut self,
        shown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Change {
        if self.sidebar_shown == shown {
            return Change::Nothing {};
        }
        self.set_sidebar_shown(shown, window, cx);
        if shown {
            Change::SidebarShown {}
        } else {
            Change::SidebarHidden {}
        }
    }

    /// Whether this page stands in the place of the panes now.
    fn page_is_shown(&self, page: Page) -> bool {
        match page {
            Page::Settings => self.settings.is_some(),
            Page::Ssh => self.ssh_shown,
            Page::Log => self.audit_shown,
            Page::Sessions => self.past.page.is_some(),
        }
    }

    /// `Tool::ShowPage`: the page without the keyboard. Where another page
    /// is open, this one comes when the user leaves that page, as the
    /// overview does for `show_terminal_overview`.
    pub(super) fn show_page_for_client(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Change {
        if self.page_is_shown(page) {
            return Change::Nothing {};
        }
        if self.page_open() {
            // The last wish of a client counts, as for the overview.
            self.page_pending = Some(page);
            self.overview_pending = None;
            return Change::PageShown { page };
        }
        self.show_page_without_keyboard(page, window, cx);
        Change::PageShown { page }
    }

    /// Shows a page as its shortcut does and gives the keyboard back to
    /// where it was: a client does not give it to the page. Where it was in
    /// a pane, which the page now covers, the window keeps it, so that the
    /// Escape of the user still takes them back.
    pub(super) fn show_page_without_keyboard(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = window.focused(cx);
        let in_a_pane = self
            .panes
            .values()
            .any(|pane| pane.view.focus_handle(cx).contains_focused(window, cx));
        match page {
            Page::Settings => self.show_settings(window, cx),
            Page::Ssh => self.show_ssh(window, cx),
            Page::Log => self.show_audit(window, cx),
            Page::Sessions => self.show_sessions(window, cx),
        }
        match before {
            Some(handle) if !in_a_pane => handle.focus(window, cx),
            _ => self.focus_handle.focus(window, cx),
        }
        cx.notify();
    }

    /// Whether a page Settings, SSH or Log stands in the place of the
    /// panes while the window itself keeps the keyboard, as after
    /// `show_page`: the Escape of the user then takes them back.
    pub(super) fn client_page_without_keyboard(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
            && (self.settings.is_some()
                || self.ssh_shown
                || self.audit_shown
                || self.past.page.is_some())
    }

    /// Whether a client may fold the group of this host in the sidebar:
    /// this machine, which always stands there, or a host with a pane in
    /// no folder, and in both cases only while no pane of the group is
    /// isolated. A host that stands there only for sessions without a pane
    /// is none. Until 24 December 2026 one pane that was not isolated was
    /// enough, and folding the group took the rows of the isolated ones
    /// out of sight with it (finding L7).
    fn host_group_told(&self, host: &str) -> bool {
        let (_, hosts) = self.panes_by_folder_and_host();
        hosts.iter().enumerate().any(|(place, (name, panes))| {
            name == host
                && (place == 0 || !panes.is_empty())
                && !panes.iter().any(|pane| self.kept_from_clients(*pane))
        })
    }

    /// `Tool::FoldGroup`: a folder by its id, a host by its name, or the
    /// Git directory a pane stands in. The gate has refused an isolated
    /// pane already; a group that only isolated panes make is refused here
    /// in the same words as one that is not there.
    pub(super) fn fold_group_for_client(
        &mut self,
        folder: Option<String>,
        host: Option<String>,
        pane: Option<u64>,
        folded: bool,
        cx: &mut Context<Self>,
    ) -> Result<Change, Refusal> {
        let group = match (folder, host, pane) {
            (Some(folder), None, None) => {
                // A folder `list_folders` tells, whatever is in it.
                let told = self.folders.iter().any(|known| {
                    known.id == folder
                        && pane_names::normalized(&known.name) == Ok(Some(known.name.clone()))
                });
                // Not one that holds an isolated pane.
                if !told || self.folder_holds_isolated(&folder) {
                    return Err(no_such(NO_GROUP));
                }
                Target::Folder(folder)
            }
            (None, Some(host), None) => {
                if !self.host_group_told(&host) {
                    return Err(no_such(NO_GROUP));
                }
                Target::Host(host)
            }
            (None, None, Some(pane)) => {
                let pane = PaneId(pane);
                // A pane in a folder stands in no directory of a host.
                let (_, hosts) = self.panes_by_folder_and_host();
                let Some(host) = hosts
                    .iter()
                    .find(|(_, panes)| panes.contains(&pane))
                    .map(|(host, _)| host.clone())
                else {
                    return Err(no_such(NO_GROUP));
                };
                let path = self.git_tops.get(&pane).cloned().unwrap_or_default();
                // Panes whose directory is not known stand under the host
                // without a group of their own.
                if path.is_empty() {
                    return Err(no_such(NO_GROUP));
                }
                // Not a directory an isolated pane of that host stands in
                // as well.
                let shared_with_isolated = hosts
                    .iter()
                    .filter(|(name, _)| *name == host)
                    .flat_map(|(_, panes)| panes)
                    .any(|other| {
                        self.kept_from_clients(*other) && self.git_tops.get(other) == Some(&path)
                    });
                if shared_with_isolated {
                    return Err(no_such(NO_GROUP));
                }
                Target::Directory { host, path }
            }
            // The gate lets no other form through.
            _ => return Err(no_such(NO_GROUP)),
        };
        let changed = self
            .sidebar
            .update(cx, |sidebar, cx| sidebar.fold_group(&group, folded, cx));
        cx.notify();
        Ok(if changed {
            Change::GroupFolded { folded }
        } else {
            Change::Nothing {}
        })
    }

    /// `Tool::ResizeSplit`: the border on that side of the pane moves as
    /// far as a drag would move it, and every pane keeps its least share.
    pub(super) fn resize_split_for_client(
        &mut self,
        pane: u64,
        side: Side,
        percent: i32,
        cx: &mut Context<Self>,
    ) -> Result<Change, Refusal> {
        let edge = match side {
            Side::Right => Edge::Right,
            Side::Below => Edge::Bottom,
        };
        let amount = percent as f32 / 100.;
        let mut tree = self.tree.clone();
        // A border an isolated pane stands at is refused as one that is
        // not there, and nothing moves.
        if !tree.move_divider(PaneId(pane), edge, amount) || self.reshapes_an_isolated_pane(&tree) {
            return Err(no_such(NO_BORDER));
        }
        self.tree = tree;
        // A border the pointer holds is no longer where it was.
        self.drag = None;
        cx.notify();
        Ok(Change::SplitResized { pane })
    }

    /// `Tool::SetWidth`: the sidebar or the agent panel as wide as its
    /// limits allow, as a drag of its edge leaves it. The answer says the
    /// width it got.
    pub(super) fn set_width_for_client(
        &mut self,
        part: WindowPart,
        width: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Change {
        let wanted = width as f32;
        let viewport = f32::from(window.viewport_size().width);
        let got = match part {
            WindowPart::Sidebar => {
                // What the sidebar and the panes share, as a drag takes it:
                // from the last frame where there is one, else from the
                // window without the agent panel.
                let start = self.sidebar.read(cx).width();
                let panel = if self.agent_shown {
                    self.agent_width_in(viewport)
                } else {
                    0.
                };
                let shared = self
                    .room
                    .filter(|_| self.sidebar_shown)
                    .map(|room| start + f32::from(room.size.width))
                    .unwrap_or(viewport - panel);
                self.set_sidebar_width(wanted, shared / 2., cx);
                self.sidebar.read(cx).width()
            }
            WindowPart::AgentPanel => {
                let held = held_agent_width(wanted, viewport);
                self.agent_wanted = Some(held);
                held
            }
        };
        // A border or an edge the pointer holds is no longer where it was.
        self.drag = None;
        cx.notify();
        Change::WidthSet {
            part,
            width: got.round().max(0.) as u32,
        }
    }

    /// `Tool::MovePane`: the pane goes to that side of the other one, as a
    /// drop of its header puts it. Both stay open; the keyboard stays
    /// where it is.
    pub(super) fn move_pane_for_client(
        &mut self,
        pane: u64,
        beside: u64,
        side: PaneSide,
        cx: &mut Context<Self>,
    ) -> Result<Change, Refusal> {
        let edge = match side {
            PaneSide::Left => Edge::Left,
            PaneSide::Right => Edge::Right,
            PaneSide::Above => Edge::Top,
            PaneSide::Below => Edge::Bottom,
        };
        let mut tree = self.tree.clone();
        // A move that would reshape an isolated pane (the room the pane
        // leaves goes to its neighbours) is refused as one that cannot be
        // made.
        if !tree.move_to(PaneId(pane), PaneId(beside), edge)
            || self.reshapes_an_isolated_pane(&tree)
        {
            return Err(no_such(NOT_MOVED));
        }
        self.tree = tree;
        self.drag = None;
        cx.notify();
        Ok(Change::PaneMoved { pane })
    }
}
