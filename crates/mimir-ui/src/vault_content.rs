//! What the window holds that came out of the vault, or was typed to go
//! into it, and the one way it goes when the vault is locked
//! (`docs/SPEC.md`, "Selbstsperre des Tresors"; finding M9 of the third
//! review).
//!
//! A lock takes effect in the core at once. What the window was given
//! before is the window's to let go of, and each page used to have a way of
//! its own to do so, or none. Now whatever holds such content implements
//! [`HoldsVaultContent`] and stands in the one list
//! (`Workspace::vault_holders`), and the one place that hears of a lock
//! (`Workspace::forget_what_the_vault_gave`) goes through that list.
//! `tests/vault_holders.rs` fails for a view that is in neither that list
//! nor the list of those that hold nothing of the vault, and says what it
//! cannot see.

use gpui::{App, ClipboardItem, Context, Entity};
use zeroize::Zeroizing;

/// Something in the window that holds content of the vault.
pub trait HoldsVaultContent: Sized + 'static {
    /// What it is called where the holders are listed.
    const NAME: &'static str;

    /// The vault was locked: everything that came out of it, and every
    /// secret typed to go into it, goes now, before the core is asked for
    /// anything. `true` if a secret the user had typed went with it that
    /// they have to type again without having been told so by the page.
    fn vault_locked(&mut self, cx: &mut Context<Self>) -> bool;

    /// Whether it holds any of that right now.
    fn holds_vault_content(&self, cx: &App) -> bool;
}

/// A holder in the list, whatever it is.
pub(crate) trait Holder {
    fn name(&self) -> &'static str;
    fn tell_locked(&self, cx: &mut App) -> bool;
    fn holds(&self, cx: &App) -> bool;
}

impl<P: HoldsVaultContent> Holder for Entity<P> {
    fn name(&self) -> &'static str {
        P::NAME
    }

    fn tell_locked(&self, cx: &mut App) -> bool {
        self.update(cx, |holder, cx| holder.vault_locked(cx))
    }

    fn holds(&self, cx: &App) -> bool {
        self.read(cx).holds_vault_content(cx)
    }
}

/// What the window put on the clipboard out of the vault: at a lock the
/// clipboard is emptied if it still holds exactly that. What the user
/// copied since is theirs and stays.
#[derive(Default)]
pub struct VaultClipboard {
    copied: Option<Zeroizing<String>>,
}

impl VaultClipboard {
    /// Something was put on the clipboard: `copied` if it came out of the
    /// vault, `None` if it did not.
    pub fn remember(&mut self, copied: Option<String>) {
        self.copied = copied.map(Zeroizing::new);
    }
}

impl HoldsVaultContent for VaultClipboard {
    const NAME: &'static str = "clipboard";

    fn vault_locked(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(copied) = self.copied.take() {
            let still = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .is_some_and(|text| text.as_str() == copied.as_str());
            if still {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
            }
        }
        false
    }

    fn holds_vault_content(&self, _cx: &App) -> bool {
        self.copied.is_some()
    }
}
