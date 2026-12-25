//! References to merge requests and issues become links of the forge.

use super::*;

// Merge requests and issues named by their number (docs/SPEC.md, "MR- und
// Issue-Verweise"): links like any other, to the address made from the
// remote of the pane the panel shows.

const GITLAB: &str = "https://gitlab.example.org/group/project";
const GITHUB: &str = "https://github.com/owner/repo";
const GITLAB_MR: &str = "https://gitlab.example.org/group/project/-/merge_requests/243";
const GITLAB_ISSUE: &str = "https://gitlab.example.org/group/project/-/issues/17";

/// The links of an answer with a remote, as (block, shown words, where it
/// leads).
fn links_with(markdown: &str, remote: Option<&str>) -> Vec<(usize, String, String)> {
    let document = Document::parse(markdown);
    answer_links_with_remote(&document, remote)
        .into_iter()
        .map(|link| {
            let words = &document.blocks()[link.block].text;
            (link.block, words[link.range].to_owned(), link.url)
        })
        .collect()
}

#[test]
fn a_reference_leads_to_the_address_its_forge_has_for_it() {
    let merge_request = Reference {
        sign: ReferenceSign::Bang,
        number: 243,
    };
    let issue = Reference {
        sign: ReferenceSign::Hash,
        number: 17,
    };
    assert_eq!(
        reference_address(GITLAB, merge_request).as_deref(),
        Some(GITLAB_MR)
    );
    assert_eq!(
        reference_address(GITLAB, issue).as_deref(),
        Some(GITLAB_ISSUE)
    );
    assert_eq!(
        reference_address(GITHUB, issue).as_deref(),
        Some("https://github.com/owner/repo/issues/17")
    );
    // GitHub has no merge requests, and an unknown forge has no addresses.
    assert_eq!(reference_address(GITHUB, merge_request), None);
    assert_eq!(
        reference_address("https://git.example.org/group/project", issue),
        None
    );
    assert_eq!(reference_address("not a remote", issue), None);
}

#[test]
fn with_a_remote_the_references_of_an_answer_are_links_in_reading_order() {
    let markdown = "Opened !243 for #17, see https://ci.example.org/run/7.\n";
    assert_eq!(
        links_with(markdown, Some(GITLAB)),
        vec![
            link(0, "!243", GITLAB_MR),
            link(0, "#17", GITLAB_ISSUE),
            link(0, RUN, RUN),
        ]
    );
    // Without a remote they are text, and what is no reference stays text.
    assert_eq!(links_with(markdown, None), vec![link(0, RUN, RUN)]);
    assert_eq!(links_of(markdown), vec![link(0, RUN, RUN)]);
    assert!(links_with("a#17 and # 17 and #fff", Some(GITLAB)).is_empty());
}

#[test]
fn a_reference_in_a_link_an_address_or_a_code_block_is_none() {
    let markdown = "See [!243](https://example.org/vte) and [#17](file:///etc/passwd), \
                    https://example.org/(#18)\n\n\
                    ```\n#19 !20\n```\n";
    assert_eq!(
        links_with(markdown, Some(GITLAB)),
        vec![
            link(0, "!243", DOCS),
            link(0, "https://example.org/(#18)", "https://example.org/(#18)"),
        ]
    );
}

#[test]
fn only_an_answer_of_the_agent_that_names_a_reference_needs_the_remote() {
    assert!(names_references(&answer("Opened !243.")));
    assert!(!names_references(&answer("Nothing to open here, #fff.")));
    // What the user typed is not looked at, nor the tools.
    let content = session(vec![
        user("look at !243"),
        agent(vec![tool("Bash", "glab mr view !243"), text("Done.")]),
    ]);
    assert!(!names_references(&content));
}

#[gpui::test]
fn a_reference_in_an_answer_shows_its_address_and_opens_it(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    panel.update(cx, |panel, cx| {
        panel.set_remote(Some(GITLAB.to_owned()), cx)
    });
    show(&panel, cx, answer("Opened !243 for #17."));
    assert_eq!(links(&panel, cx), [GITLAB_MR, GITLAB_ISSUE]);

    point_at(cx, "agent-panel-link-0");
    assert_eq!(target(&panel, cx).as_deref(), Some(GITLAB_MR));
    assert!(shown(cx, "agent-panel-target"));
    assert!(!shown(cx, "agent-panel-target-differs"));
    // Nothing was opened by pointing.
    assert!(events.borrow().is_empty());

    click(cx, "agent-panel-link-1");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(GITLAB_ISSUE.to_owned())]
    );
}

#[gpui::test]
fn the_references_follow_the_remote_the_owner_tells(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(&panel, cx, answer("Opened !243 for #17."));
    // Without a remote: text, and nothing to click.
    assert_eq!(links(&panel, cx), Vec::<String>::new());
    assert!(!shown(cx, "agent-panel-link-0"));

    // The remote arrives after the answer.
    panel.update(cx, |panel, cx| {
        panel.set_remote(Some(GITLAB.to_owned()), cx)
    });
    cx.run_until_parked();
    assert_eq!(links(&panel, cx), [GITLAB_MR, GITLAB_ISSUE]);
    assert!(shown(cx, "agent-panel-link-0"));

    // Another remote: GitHub has no merge requests.
    panel.update(cx, |panel, cx| {
        panel.set_remote(Some(GITHUB.to_owned()), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        links(&panel, cx),
        ["https://github.com/owner/repo/issues/17"]
    );

    // And none again.
    panel.update(cx, |panel, cx| panel.set_remote(None, cx));
    cx.run_until_parked();
    assert_eq!(links(&panel, cx), Vec::<String>::new());
    assert!(events.borrow().is_empty());
}
