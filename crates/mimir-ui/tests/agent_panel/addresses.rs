//! Which addresses in an answer may lead out of the panel.

use super::*;

// The plain functions.

#[test]
fn only_plain_addresses_on_the_web_may_leave_the_panel() {
    for url in [
        "https://example.org",
        "http://example.org/a?b=c#d",
        "https://example.org:8443/x",
        "http://localhost:3000",
        "https://127.0.0.1/",
        "http://[::1]:8080/",
        "https://github.com/@someone",
        "https://de.wikipedia.org/wiki/M%C3%BCnchen",
        "https://de.wikipedia.org/wiki/M\u{fc}nchen",
        DOCS,
        RUN,
    ] {
        assert!(is_web_link(url), "{url}");
    }
}

#[test]
fn other_schemes_do_not_leave_the_panel() {
    for url in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "ssh://example.org",
        "data:text/html,<script>alert(1)</script>",
        "mailto:someone@example.org",
        "ftp://example.org/file",
        "vscode://file/etc/passwd",
        "x-https://example.org",
        "httpss://example.org",
        "https:example.org",
        "//example.org",
        "example.org",
        "#anchor",
        "",
    ] {
        assert!(!is_web_link(url), "{url}");
    }
}

#[test]
fn a_scheme_in_capitals_or_behind_blanks_is_refused() {
    for url in [
        "HTTPS://example.org",
        "Https://example.org",
        "JavaScript:alert(1)",
        "FILE:///etc/passwd",
        " https://example.org",
        "  javascript:alert(1)",
        "\thttps://example.org",
        "\nhttps://example.org",
        "\u{a0}https://example.org",
        "\u{feff}https://example.org",
    ] {
        assert!(!is_web_link(url), "{url:?}");
    }
}

#[test]
fn an_address_that_could_mislead_is_refused() {
    for url in [
        // No host.
        "https://",
        "https:///etc/passwd",
        "http://?query",
        // The host is what stands behind the user and the password.
        "https://example.org@evil.example",
        "https://user:secret@example.org/",
        "https://example.org\\@evil.example",
        // Blanks, line breaks and other control characters.
        "https://example.org/a b",
        "https://example.org/a\nb",
        "https://example.org/\u{7}",
        "https://example.org/\u{1b}[31m",
        // What does not show or turns the writing around, and the sign
        // the panel puts in the place of such a character.
        "https://example.org/\u{200b}",
        "https://exa\u{202e}mple.org",
        "https://example.org/\u{fffd}",
        // Letters of another script that look like these ones.
        "https://ex\u{430}mple.org",
        "https://m\u{fc}nchen.example",
    ] {
        assert!(!is_web_link(url), "{url:?}");
    }
}

#[test]
fn an_address_too_long_to_be_read_is_refused() {
    let start = "https://example.org/";
    let fits = format!("{start}{}", "a".repeat(MOST_TARGET - start.len()));
    assert_eq!(fits.len(), MOST_TARGET);
    assert!(is_web_link(&fits));
    assert!(!is_web_link(&format!("{fits}a")));
}

fn texts<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|range| &text[range.clone()]).collect()
}

#[test]
fn an_address_written_out_ends_before_the_punctuation_of_the_sentence() {
    let found = |text: &'static str| texts(text, &web_addresses(text));
    assert_eq!(
        found("See https://example.org/a."),
        ["https://example.org/a"]
    );
    assert_eq!(found("(https://example.org/a)"), ["https://example.org/a"]);
    assert_eq!(
        found("https://a.example, http://b.example; done"),
        ["https://a.example", "http://b.example"]
    );
    assert_eq!(found("<https://example.org>"), ["https://example.org"]);
    assert_eq!(
        found("\"https://example.org/x\"!"),
        ["https://example.org/x"]
    );
    // A bracket that was opened inside the address belongs to it.
    assert_eq!(
        found("https://en.wikipedia.org/wiki/Rust_(programming_language)"),
        ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
    );
    assert_eq!(
        found("(https://en.wikipedia.org/wiki/Rust_(programming_language))."),
        ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
    );
}

#[test]
fn what_is_no_address_is_not_found() {
    for text in [
        "",
        "http",
        "https://",
        "http://.",
        "the http protocol",
        "xhttps://example.org",
        "HTTPS://EXAMPLE.ORG",
        "ftp://example.org",
    ] {
        let found = web_addresses(text);
        assert!(found.is_empty(), "{text}: {found:?}");
    }
}

#[test]
fn the_links_of_an_answer_are_its_web_links_and_its_written_out_addresses() {
    let markdown = "# Notes\n\n\
        The run is at https://ci.example.org/run/7, see [the docs](https://example.org/vte)\n\
        and <https://example.org/b>.\n";
    // In the order they are read, whatever kind they are.
    assert_eq!(
        links_of(markdown),
        vec![
            link(1, RUN, RUN),
            link(1, "the docs", DOCS),
            link(1, "https://example.org/b", "https://example.org/b"),
        ]
    );
}

#[test]
fn a_link_that_does_not_lead_to_the_web_is_no_link_whatever_its_words_say() {
    let markdown = "[run](javascript:alert(1)) [open](file:///etc/passwd) \
        [shell](ssh://host.example/) <mailto:someone@example.org> \
        [up](HTTPS://example.org) [here](#anchor)";
    assert!(links_of(markdown).is_empty(), "{:?}", links_of(markdown));

    // Words that are an address on the web do not make a link of it: what
    // the answer wrote as a link is judged by where it leads.
    for markdown in [
        "[https://example.org/safe](javascript:alert(1))",
        "[https://example.org/safe](file:///etc/passwd)",
        "Open [see https://example.org/safe here](ssh://host.example/) now.",
    ] {
        assert!(links_of(markdown).is_empty(), "{markdown}");
    }
}

#[test]
fn a_code_block_keeps_its_addresses_as_text_and_code_in_a_line_does_not() {
    let markdown = "Open `http://localhost:3000` now.\n\n\
        ```\ncurl https://example.org/in-code\n```\n";
    assert_eq!(
        links_of(markdown),
        vec![link(0, "http://localhost:3000", "http://localhost:3000")]
    );
}

#[test]
fn words_that_name_another_address_are_told_apart() {
    assert!(names_another_address(
        "https://example.org/safe",
        "https://example.net/other"
    ));
    assert!(names_another_address(
        "see https://example.org/safe",
        "https://example.net/other"
    ));
    // The same address, with or without the slash at its end.
    assert!(!names_another_address(DOCS, DOCS));
    assert!(!names_another_address(
        "https://example.org",
        "https://example.org/"
    ));
    // Words that are no address say nothing about one.
    assert!(!names_another_address("the docs", DOCS));
    assert!(!names_another_address("example.org", DOCS));
    assert!(!names_another_address("", DOCS));
}

#[test]
fn a_character_that_does_not_show_never_reaches_the_text() {
    // An escape sequence, a bell, a character without width and one that
    // turns the writing around.
    let clean = cleaned("a\u{1b}[31mred\u{7} b\u{200b}c \u{202e}d");
    assert_eq!(
        clean,
        format!("a{REPLACEMENT}[31mred{REPLACEMENT} b{REPLACEMENT}c {REPLACEMENT}d")
    );
    for text in ["\u{0}", "\u{8}", "\u{7f}", "\u{9b}", "\u{feff}", "\r"] {
        assert_eq!(cleaned(text), REPLACEMENT.to_string(), "{text:?}");
    }
    // Of the kinds the list did not have: a selector that shows nothing,
    // a filler, music, the supplement of selectors.
    for text in ["\u{fe00}", "\u{34f}", "\u{1d173}", "\u{e0100}"] {
        assert_eq!(cleaned(text), REPLACEMENT.to_string(), "{text:?}");
    }
    // What only chooses the form of an emoji goes without a mark.
    assert_eq!(cleaned("\u{26a0}\u{fe0f} careful"), "\u{26a0} careful");
    // Line breaks and tabs are what code is made of: they stay.
    assert_eq!(cleaned("fn a() {\n\tb();\n}\n"), "fn a() {\n\tb();\n}\n");
    // Two characters that mean one line break are one line break.
    assert_eq!(cleaned("one\r\ntwo\r\n"), "one\ntwo\n");
    // What can be read stays as it is, whatever it says.
    let plain = "gr\u{fc}n \u{2713} \u{65e5}\u{672c} `code` **bold**";
    assert_eq!(cleaned(plain), plain);
}
