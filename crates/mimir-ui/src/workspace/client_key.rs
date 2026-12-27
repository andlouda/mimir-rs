//! An AI client the user has just made, on its way from the gate to the page
//! "AI" (`docs/SPEC.md`, "Schlüssel je KI-Client"). Its key is in the file
//! Mimir wrote; the window keeps it nowhere, and the page only until it goes.

use gpui::Context;
use mimir_core::access::{ClientNotMade, MadeClient};
use rust_i18n::t;

use super::Workspace;

impl Workspace {
    /// What came of making a client: the page shows the file with its key, or
    /// the window says why there is none. Where the page is gone by then, its
    /// row there has the command as well.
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
                None => return,
            },
            Err(ClientNotMade::Name) => t!("notice.client_name"),
            Err(ClientNotMade::NameTaken) => t!("notice.client_name_taken"),
            Err(ClientNotMade::Full) => t!("notice.client_full"),
            Err(ClientNotMade::VaultLocked) => t!("notice.client_needs_vault"),
            Err(ClientNotMade::NotConfirmed) => t!("notice.client_not_confirmed"),
            Err(ClientNotMade::NotKept) => t!("notice.client_not_kept"),
            Err(ClientNotMade::KeyFile) => t!("notice.client_key_file"),
        };
        self.show_notice(said.into_owned(), cx);
    }
}
