//! The key of an AI client the user has just made, on its way from the gate
//! to the page "AI" and from there into the clipboard (`docs/SPEC.md`,
//! "Schlüssel je KI-Client"). The window keeps it nowhere: it is in the page
//! that shows it, and goes with it.

use gpui::{ClipboardItem, Context};
use mimir_core::access::{ClientNotMade, MadeClient};
use rust_i18n::t;

use super::Workspace;

impl Workspace {
    /// What came of making a client: the page shows its key, or the window
    /// says why there is none. A key that comes when the page is gone is
    /// dropped, and the window says that: a client without its key is only
    /// to be removed.
    pub fn show_made_client(
        &mut self,
        made: Result<MadeClient, ClientNotMade>,
        cx: &mut Context<Self>,
    ) {
        let said = match made {
            Ok(made) => match &self.ai {
                Some((page, _)) => {
                    page.update(cx, |page, cx| page.show_made(made, cx));
                    return;
                }
                None => t!("notice.client_key_not_shown"),
            },
            Err(ClientNotMade::Name) => t!("notice.client_name"),
            Err(ClientNotMade::NameTaken) => t!("notice.client_name_taken"),
            Err(ClientNotMade::Full) => t!("notice.client_full"),
            Err(ClientNotMade::VaultLocked) => t!("notice.client_needs_vault"),
            Err(ClientNotMade::NotConfirmed) => t!("notice.client_not_confirmed"),
            Err(ClientNotMade::NotKept) => t!("notice.client_not_kept"),
        };
        self.show_notice(said.into_owned(), cx);
    }

    /// Puts the key the page shows into the clipboard, as the user asked
    /// there.
    pub(super) fn copy_client_key(&mut self, cx: &mut Context<Self>) {
        let key = self.ai.as_ref().and_then(|(page, _)| {
            let made = page.read(cx).made()?;
            Some(made.key.reveal().to_owned())
        });
        if let Some(key) = key {
            cx.write_to_clipboard(ClipboardItem::new_string(key));
        }
    }
}
