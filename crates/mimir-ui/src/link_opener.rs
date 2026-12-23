//! Who opens an address the user chose. The program sets the one that
//! starts the user's browser ([`SystemLinkOpener`]); a test has one that
//! writes down what it was given, so that no test opens a page on the
//! desktop of the machine it runs on.
//!
//! GPUI's own function for this is never called: see
//! `mimir_core::open_link` for why.

/// Whoever opens an address on the web.
pub trait LinkOpener {
    fn open(&self, url: &str);
}

/// Opens nothing: what the window has until the program sets the real one.
pub struct NoLinkOpener;

impl LinkOpener for NoLinkOpener {
    fn open(&self, _url: &str) {}
}

/// Hands the address to the program the user has for the web, through the
/// core.
pub struct SystemLinkOpener {
    environment: Vec<(String, Option<String>)>,
}

impl SystemLinkOpener {
    /// `environment` as for the programs in the panes: what Mimir set for
    /// its own window only (`VK_ICD_FILENAMES`) is not for the browser.
    pub fn new(environment: Vec<(String, Option<String>)>) -> Self {
        Self { environment }
    }
}

impl LinkOpener for SystemLinkOpener {
    fn open(&self, url: &str) {
        // Whoever hands an address here has judged it by the same rule;
        // what is refused now was never shown as a link.
        let _ = mimir_core::open_link::open_link(url, &self.environment);
    }
}
