//! The words the window says at its start about what Mimir keeps and
//! cannot follow: for a data directory that does not open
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

/// What the window says at its start where the store names another level
/// of the record for this machine than the one that holds
/// (`RecordStatus::local_stored`): which one, which holds, and what the
/// user can do. `None` where the stored level is the one that holds.
pub fn record_not_followed(status: &mimir_proto::RecordStatus) -> Option<String> {
    let word = |level: mimir_proto::RecordLevel| match level {
        mimir_proto::RecordLevel::Off => t!("hooks.record_off"),
        mimir_proto::RecordLevel::Actions => t!("hooks.record_actions"),
        mimir_proto::RecordLevel::Prompts => t!("hooks.record_prompts"),
    };
    let stored = status.local_stored?;
    Some(
        t!(
            "notice.record_level_not_followed",
            stored = word(stored),
            holds = word(status.local)
        )
        .into_owned(),
    )
}

/// The settings file of before as this run may read and write it: not at
/// all while the data directory does not open (finding SO-15 of the review
/// of 25 December 2026). The settings are entries in that directory; a
/// file such a run wrote would be taken over above them at the next start,
/// and anybody of the user's can put one there. The run has the defaults
/// and keeps no setting.
pub fn settings_file_of_before(
    place: &mimir_core::data_place::DataPlace,
    file: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    match place {
        mimir_core::data_place::DataPlace::Unusable(_) => None,
        mimir_core::data_place::DataPlace::Open(_)
        | mimir_core::data_place::DataPlace::NoPlace(_) => file,
    }
}
