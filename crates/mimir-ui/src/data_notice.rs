//! The words for a data directory that does not open
//! (`mimir_core::data_place`): where it is, why it is refused, what holds
//! for this run because of it, and the line that mends it.

use mimir_core::data_place::{Damage, Unusable};
use rust_i18n::t;

/// What the window says for as long as it runs.
pub fn standing(unusable: &Unusable) -> String {
    // No directory at all: there is no path to name, and the mend is in
    // how Mimir is started.
    if unusable.damage == Damage::NoDirectory {
        return t!("notice.data_unnamed").into_owned();
    }
    let directory = unusable.directory.display().to_string();
    let mend = match unusable.damage {
        Damage::Directory => t!("notice.data_unusable_mend_directory", directory = directory),
        Damage::Device => t!(
            "notice.data_unusable_mend_device",
            file = unusable.device_file().display().to_string()
        ),
        Damage::Other | Damage::NoDirectory => t!("notice.data_unusable_mend_other"),
    };
    t!(
        "notice.data_unusable",
        directory = directory,
        reason = unusable.reason,
        mend = mend
    )
    .into_owned()
}
