//! The words for what a pane runs in, as they stand in settings, messages
//! and the log.

use mimir_proto::reach::Reach;
use mimir_proto::{PaneId, PaneRunsIn, PaneRuntime, PlainWhy, Request, Response, WhyNoBox};
use serde_json::json;

/// Fails if the form of a message changes, or if one that opens a pane
/// without a box, or sets that for all, is anybody's but the window's.
#[test]
fn the_messages_about_what_panes_run_in() {
    let open = json!({"type": "open_pane_in", "runtime": "plain", "columns": 80, "rows": 24});
    let open: Request = serde_json::from_value(open).unwrap();
    assert!(matches!(
        &open,
        Request::OpenPaneIn {
            runtime: PaneRuntime::Plain,
            session: None,
            ..
        }
    ));
    let set: Request =
        serde_json::from_value(json!({"type": "set_pane_runtime", "runtime": "box"})).unwrap();
    assert!(matches!(open.reach(), Reach::WindowOnly));
    assert!(matches!(set.reach(), Reach::WindowOnly));
    // Without saying in what, it is no such request.
    let without = json!({"type": "open_pane_in", "columns": 80, "rows": 24});
    assert!(serde_json::from_value::<Request>(without).is_err());

    let said = Response::PaneRuntimes {
        set: PaneRuntime::Box,
        no_box: None,
        link: None,
        panes: vec![
            PaneRunsIn::boxed(PaneId(1)),
            PaneRunsIn::plain(PaneId(2), PlainWhy::NoBox(WhyNoBox::Host)),
            PaneRunsIn::plain(PaneId(3), PlainWhy::StartedSo),
        ],
    };
    let written = json!({"type": "pane_runtimes", "set": "box", "panes": [
        {"pane": 1, "runtime": "box"},
        {"pane": 2, "runtime": "plain", "why": {"no_box": "host"}},
        {"pane": 3, "runtime": "plain", "why": "started_so"},
    ]});
    assert_eq!(serde_json::to_value(&said).unwrap(), written);
    assert_eq!(serde_json::from_value::<Response>(written).unwrap(), said);
    let refused = Response::NoBox {
        why: WhyNoBox::Policy,
        link: None,
    };
    assert_eq!(
        serde_json::to_value(refused).unwrap(),
        json!({"type": "no_box", "why": "policy"})
    );
    // The one reason that names something.
    let refused = Response::NoBox {
        why: WhyNoBox::LinkOnTheWay,
        link: Some("/a/link".to_owned()),
    };
    let written = json!({"type": "no_box", "why": "link_on_the_way", "link": "/a/link"});
    assert_eq!(serde_json::to_value(&refused).unwrap(), written);
    assert_eq!(
        serde_json::from_value::<Response>(written).unwrap(),
        refused
    );
}

/// Fails if a word changes, or if what is written is not what `word` says.
#[test]
fn a_runtime_and_a_reason_travel_as_their_words() {
    let words = PaneRuntime::ALL.map(|one| (serde_json::to_value(one).unwrap(), one.word()));
    for (written, word) in &words {
        assert_eq!(written, word);
    }
    assert_eq!(words.map(|(_, word)| word), ["plain", "box"]);
    let reasons = WhyNoBox::ALL.map(|one| (serde_json::to_value(one).unwrap(), one.word()));
    for (written, word) in &reasons {
        assert_eq!(written, word);
    }
}

/// Fails if the default is the open one, or if a word nobody knows (a
/// runtime of a later Mimir) is taken for one of these.
#[test]
fn the_default_is_the_box_and_an_unknown_word_is_no_runtime() {
    assert_eq!(PaneRuntime::default(), PaneRuntime::Plain);
    assert!(serde_json::from_str::<PaneRuntime>("\"container\"").is_err());
    assert!(serde_json::from_str::<PaneRuntime>("\"\"").is_err());
}
