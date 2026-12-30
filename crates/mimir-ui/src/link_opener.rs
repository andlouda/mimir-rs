//! Who opens an address the user chose. The program sets the one that
//! starts the user's browser ([`SystemLinkOpener`]); a test has one that
//! writes down what it was given, so that no test opens a page on the
//! desktop of the machine it runs on.
//!
//! GPUI's own function for this is never called: see
//! `mimir_core::open_link` for why.

use crate::startup::Options;

/// Whoever opens an address on the web.
pub trait LinkOpener {
    fn open(&self, url: &str);
}

/// Opens nothing: what the window has until the program sets the real one.
pub struct NoLinkOpener;

impl LinkOpener for NoLinkOpener {
    fn open(&self, _url: &str) {}
}

/// What a run starts for an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Starts {
    /// The program the user has for the web.
    Browser,
    /// Nothing: a run that a test drives and that names no program for it.
    #[cfg(feature = "test-mode")]
    Nothing,
    /// The program a test named for its run (`--test-link-opener`).
    #[cfg(feature = "test-mode")]
    Instead(std::path::PathBuf),
}

impl Starts {
    /// Never the browser of the user in a run that a test drives: a stand-in
    /// that stands first in `PATH` is not found any more, because a helper is
    /// taken from where only the administrator writes
    /// (`mimir_core::helpers`).
    #[cfg(feature = "test-mode")]
    pub fn in_run(options: &Options) -> Self {
        if !options.is_driven_by_a_test() {
            return Self::Browser;
        }
        match options.link_opener_of_a_test() {
            Some(program) => Self::Instead(program.to_owned()),
            None => Self::Nothing,
        }
    }

    /// No test drives a program without test mode.
    #[cfg(not(feature = "test-mode"))]
    pub fn in_run(_options: &Options) -> Self {
        Self::Browser
    }
}

/// Hands the address to the program the user has for the web, through the
/// core.
pub struct SystemLinkOpener {
    starts: Starts,
    environment: Vec<(String, Option<String>)>,
}

impl SystemLinkOpener {
    /// `environment` as for the programs in the panes: what Mimir set for
    /// its own window only (`VK_ICD_FILENAMES`) is not for the browser.
    pub fn new(starts: Starts, environment: Vec<(String, Option<String>)>) -> Self {
        Self {
            starts,
            environment,
        }
    }
}

impl LinkOpener for SystemLinkOpener {
    fn open(&self, url: &str) {
        use mimir_core::open_link;
        // Whoever hands an address here has judged it by the same rule;
        // what is refused now was never shown as a link.
        let _ = match &self.starts {
            Starts::Browser => open_link::open_link(url, &self.environment),
            #[cfg(feature = "test-mode")]
            Starts::Nothing => Ok(()),
            #[cfg(feature = "test-mode")]
            Starts::Instead(program) => open_link::open_link_with(program, url, &self.environment),
        };
    }
}
