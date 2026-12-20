//! A Markdown answer as a list of text blocks.
//!
//! Each block holds the text that is shown, without markup, and the styled
//! ranges in it. Selection and copying work on this text, never on what was
//! painted, so a copy does not depend on fonts, width or wrapping. The text
//! of a code block is the code, byte for byte.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    /// Level 1 to 6.
    Heading(u8),
    /// Fenced or indented code.
    Code {
        language: Option<String>,
    },
    /// The text starts with the marker of the item (`- ` or `1. `).
    ListItem {
        depth: usize,
    },
    /// A paragraph inside a block quote.
    Quote,
    /// The cells of one table row, separated by ` | `.
    TableRow {
        header: bool,
    },
    /// A horizontal rule; it has no text.
    Rule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineStyle {
    Strong,
    Emphasis,
    Strikethrough,
    Code,
    Link,
}

/// A styled byte range of a block's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: InlineStyle,
}

/// A Markdown link: the bytes of a block's text that show it, and the
/// address behind them as the answer wrote it. Whether that address may be
/// opened is not decided here: the text is data, and so is the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub text: String,
    pub spans: Vec<Span>,
    /// The links of the block, each with the same range as its
    /// `InlineStyle::Link` span.
    pub links: Vec<Link>,
}

/// A position between two characters: block number and byte offset in its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocPoint {
    pub block: usize,
    pub index: usize,
}

impl DocPoint {
    pub fn new(block: usize, index: usize) -> Self {
        Self { block, index }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    blocks: Vec<Block>,
}

impl Document {
    pub fn parse(markdown: &str) -> Self {
        let options =
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        let mut builder = Builder::default();
        for event in Parser::new_ext(markdown, options) {
            builder.event(event);
        }
        builder.flush();
        Self {
            blocks: builder.blocks,
        }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The whole text as it is copied: every block, see `text_between`.
    pub fn text(&self) -> String {
        self.text_between(DocPoint::new(0, 0), DocPoint::new(usize::MAX, usize::MAX))
    }

    /// The text from `a` to `b` (any order) as it is copied. Blocks are
    /// separated by an empty line; list items and table rows follow each
    /// other directly.
    pub fn text_between(&self, a: DocPoint, b: DocPoint) -> String {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let mut text = String::new();
        for (number, block) in self.blocks.iter().enumerate() {
            if number < start.block || number > end.block {
                continue;
            }
            let from = if number == start.block {
                start.index.min(block.text.len())
            } else {
                0
            };
            let to = if number == end.block {
                end.index.min(block.text.len())
            } else {
                block.text.len()
            };
            if number > start.block {
                text.push_str(separator(&self.blocks[number - 1].kind, &block.kind));
            }
            text.push_str(&block.text[from..to.max(from)]);
        }
        text
    }
}

fn separator(before: &BlockKind, after: &BlockKind) -> &'static str {
    match (before, after) {
        (BlockKind::ListItem { .. }, BlockKind::ListItem { .. })
        | (BlockKind::TableRow { .. }, BlockKind::TableRow { .. }) => "\n",
        _ => "\n\n",
    }
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    current: Option<Block>,
    /// Open inline styles and where they began in the current block.
    open: Vec<(InlineStyle, usize)>,
    /// The addresses of the open links, the innermost last.
    targets: Vec<String>,
    /// One entry per open list: the next number of an ordered list.
    lists: Vec<Option<u64>>,
    quotes: usize,
    cells_in_row: usize,
}

impl Builder {
    fn start(&mut self, kind: BlockKind) {
        self.flush();
        self.current = Some(Block {
            kind,
            text: String::new(),
            spans: Vec::new(),
            links: Vec::new(),
        });
    }

    /// The block that takes inline content; a paragraph if none is open.
    fn block(&mut self) -> &mut Block {
        let quotes = self.quotes;
        self.current.get_or_insert_with(|| Block {
            kind: if quotes > 0 {
                BlockKind::Quote
            } else {
                BlockKind::Paragraph
            },
            text: String::new(),
            spans: Vec::new(),
            links: Vec::new(),
        })
    }

    fn flush(&mut self) {
        self.open.clear();
        self.targets.clear();
        if let Some(block) = self.current.take() {
            if !block.text.is_empty() || block.kind == BlockKind::Rule {
                self.blocks.push(block);
            }
        }
    }

    fn begin(&mut self, style: InlineStyle) {
        let at = self.block().text.len();
        self.open.push((style, at));
    }

    fn end(&mut self, style: InlineStyle) {
        let Some(position) = self.open.iter().rposition(|(open, _)| *open == style) else {
            return;
        };
        let (_, from) = self.open.remove(position);
        let block = self.block();
        if from < block.text.len() {
            let range = from..block.text.len();
            block.spans.push(Span { range, style });
        }
    }

    /// Ends the innermost link: its text gets the style and the address.
    fn end_link(&mut self) {
        let url = self.targets.pop();
        let Some(position) = self
            .open
            .iter()
            .rposition(|(open, _)| *open == InlineStyle::Link)
        else {
            return;
        };
        let (_, from) = self.open.remove(position);
        let block = self.block();
        if from < block.text.len() {
            let range = from..block.text.len();
            if let Some(url) = url {
                block.links.push(Link {
                    range: range.clone(),
                    url,
                });
            }
            block.spans.push(Span {
                range,
                style: InlineStyle::Link,
            });
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(text) => self.block().text.push_str(&text),
            Event::Code(code) => {
                let block = self.block();
                let from = block.text.len();
                block.text.push_str(&code);
                block.spans.push(Span {
                    range: from..block.text.len(),
                    style: InlineStyle::Code,
                });
            }
            // Raw HTML and math are shown as they were written.
            Event::Html(text)
            | Event::InlineHtml(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text)
            | Event::FootnoteReference(text) => self.block().text.push_str(&text),
            // A line break in the source of a paragraph is a space.
            Event::SoftBreak => self.block().text.push(' '),
            Event::HardBreak => self.block().text.push('\n'),
            Event::Rule => {
                self.start(BlockKind::Rule);
                self.flush();
            }
            Event::TaskListMarker(done) => {
                self.block()
                    .text
                    .push_str(if done { "[x] " } else { "[ ] " });
            }
        }
    }

    fn start_tag(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                // The first paragraph of a list item continues behind its marker.
                let continues_item = matches!(
                    &self.current,
                    Some(Block { kind: BlockKind::ListItem { .. }, spans, .. }) if spans.is_empty()
                ) && self.open.is_empty();
                if !continues_item {
                    let kind = if self.quotes > 0 {
                        BlockKind::Quote
                    } else {
                        BlockKind::Paragraph
                    };
                    self.start(kind);
                }
            }
            Tag::Heading { level, .. } => self.start(BlockKind::Heading(level as u8)),
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .map(|language| language.to_owned()),
                    CodeBlockKind::Indented => None,
                };
                self.start(BlockKind::Code { language });
            }
            Tag::List(first) => {
                self.flush();
                self.lists.push(first);
            }
            Tag::Item => {
                let depth = self.lists.len().saturating_sub(1);
                self.start(BlockKind::ListItem { depth });
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let marker = format!("{number}. ");
                        *number += 1;
                        marker
                    }
                    _ => "- ".to_owned(),
                };
                self.block().text.push_str(&marker);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quotes += 1;
            }
            Tag::TableHead => {
                self.cells_in_row = 0;
                self.start(BlockKind::TableRow { header: true });
            }
            Tag::TableRow => {
                self.cells_in_row = 0;
                self.start(BlockKind::TableRow { header: false });
            }
            Tag::TableCell => {
                if self.cells_in_row > 0 {
                    self.block().text.push_str(" | ");
                }
                self.cells_in_row += 1;
            }
            Tag::Emphasis => self.begin(InlineStyle::Emphasis),
            Tag::Strong => self.begin(InlineStyle::Strong),
            Tag::Strikethrough => self.begin(InlineStyle::Strikethrough),
            Tag::Link { dest_url, .. } => {
                self.begin(InlineStyle::Link);
                self.targets.push(dest_url.to_string());
            }
            // Shown as their text content: images, footnotes, HTML blocks and
            // everything this parser configuration does not produce.
            _ => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item => self.flush(),
            TagEnd::CodeBlock => {
                // The parser hands over the line break before the closing fence.
                if let Some(block) = self.current.as_mut() {
                    if block.text.ends_with('\n') {
                        block.text.pop();
                    }
                }
                self.flush();
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::TableHead | TagEnd::TableRow => self.flush(),
            TagEnd::Emphasis => self.end(InlineStyle::Emphasis),
            TagEnd::Strong => self.end(InlineStyle::Strong),
            TagEnd::Strikethrough => self.end(InlineStyle::Strikethrough),
            TagEnd::Link => self.end_link(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "\
# Fix for the parser

The bug is in `advance`: it reports **all** bytes as *consumed*,
even the ones it did not print. See [the docs](https://example.org/vte).

```rust
fn feed(&mut self, bytes: &[u8]) {
    if self.partial.is_empty() {

        let complete = len(bytes);
\tself.advance(&bytes[..complete]);
    }
}
```

1. Run the tests
2. Commit

- [x] done
- [ ] open
";

    const CODE: &str = "fn feed(&mut self, bytes: &[u8]) {\n    if self.partial.is_empty() {\n\n        let complete = len(bytes);\n\tself.advance(&bytes[..complete]);\n    }\n}";

    fn texts(document: &Document) -> Vec<(&BlockKind, &str)> {
        document
            .blocks()
            .iter()
            .map(|block| (&block.kind, block.text.as_str()))
            .collect()
    }

    #[test]
    fn blocks_hold_the_shown_text_without_markup() {
        let document = Document::parse(ANSWER);
        let rust = BlockKind::Code {
            language: Some("rust".to_owned()),
        };
        let item = BlockKind::ListItem { depth: 0 };
        assert_eq!(
            texts(&document),
            vec![
                (&BlockKind::Heading(1), "Fix for the parser"),
                (
                    &BlockKind::Paragraph,
                    "The bug is in advance: it reports all bytes as consumed, \
                     even the ones it did not print. See the docs."
                ),
                (&rust, CODE),
                (&item, "1. Run the tests"),
                (&item, "2. Commit"),
                (&item, "- [x] done"),
                (&item, "- [ ] open"),
            ]
        );
    }

    #[test]
    fn a_code_block_is_the_source_byte_for_byte() {
        let document = Document::parse(ANSWER);
        let code = &document.blocks()[2];
        // Indentation, the empty line and the tab are untouched.
        let from = ANSWER.find("fn feed").unwrap();
        let to = ANSWER.find("\n```\n\n1.").unwrap();
        assert_eq!(code.text, ANSWER[from..to]);
        assert!(code.spans.is_empty());
    }

    #[test]
    fn inline_styles_are_ranges_of_the_shown_text() {
        let document = Document::parse(ANSWER);
        let paragraph = &document.blocks()[1];
        let styled: Vec<(&str, InlineStyle)> = paragraph
            .spans
            .iter()
            .map(|span| (&paragraph.text[span.range.clone()], span.style))
            .collect();
        assert_eq!(
            styled,
            vec![
                ("advance", InlineStyle::Code),
                ("all", InlineStyle::Strong),
                ("consumed", InlineStyle::Emphasis),
                ("the docs", InlineStyle::Link),
            ]
        );
    }

    #[test]
    fn a_link_keeps_the_address_it_leads_to() {
        let document = Document::parse(
            "See [the docs](https://example.org/vte), <https://example.org/b> \
             and [this](file:///etc/passwd).",
        );
        let paragraph = &document.blocks()[0];
        let links: Vec<(&str, &str)> = paragraph
            .links
            .iter()
            .map(|link| (&paragraph.text[link.range.clone()], link.url.as_str()))
            .collect();
        // The address is kept as written; nothing is judged here.
        assert_eq!(
            links,
            vec![
                ("the docs", "https://example.org/vte"),
                ("https://example.org/b", "https://example.org/b"),
                ("this", "file:///etc/passwd"),
            ]
        );
        // Every link is also a styled range, as before.
        let styled = paragraph
            .spans
            .iter()
            .filter(|span| span.style == InlineStyle::Link)
            .count();
        assert_eq!(styled, 3);
    }

    #[test]
    fn the_words_of_a_link_do_not_decide_where_it_leads() {
        // The words name one address, the link another. The document keeps
        // both apart: the words are text, the address is the address.
        let document =
            Document::parse("Open [https://example.org/safe](https://example.net/other) now.");
        let paragraph = &document.blocks()[0];
        assert_eq!(paragraph.text, "Open https://example.org/safe now.");
        assert_eq!(paragraph.links.len(), 1);
        let link = &paragraph.links[0];
        assert_eq!(
            &paragraph.text[link.range.clone()],
            "https://example.org/safe"
        );
        assert_eq!(link.url, "https://example.net/other");
    }

    #[test]
    fn code_keeps_no_links() {
        let document =
            Document::parse("```\n[a](https://example.org)\n```\n\n`[b](https://example.org)`\n");
        for block in document.blocks() {
            assert!(block.links.is_empty(), "{block:?}");
        }
    }

    #[test]
    fn the_whole_text_is_every_block_as_it_is_copied() {
        let document = Document::parse(ANSWER);
        assert_eq!(
            document.text(),
            document.text_between(DocPoint::new(0, 0), DocPoint::new(6, usize::MAX))
        );
        assert!(document.text().starts_with("Fix for the parser\n\nThe bug"));
        assert!(document.text().ends_with("- [x] done\n- [ ] open"));
        assert_eq!(Document::parse("").text(), "");
    }

    #[test]
    fn copied_text_separates_blocks_and_keeps_list_items_together() {
        let document = Document::parse(ANSWER);
        let all = document.text_between(DocPoint::new(0, 0), DocPoint::new(6, usize::MAX));
        assert_eq!(
            all,
            format!(
                "Fix for the parser\n\nThe bug is in advance: it reports all bytes as consumed, \
                 even the ones it did not print. See the docs.\n\n{CODE}\n\n\
                 1. Run the tests\n2. Commit\n- [x] done\n- [ ] open"
            )
        );
        // Either order, and a range inside one block.
        assert_eq!(
            document.text_between(DocPoint::new(0, 7), DocPoint::new(0, 4)),
            "for"
        );
        assert_eq!(
            document.text_between(DocPoint::new(0, 12), DocPoint::new(1, 7)),
            "parser\n\nThe bug"
        );
    }

    #[test]
    fn nested_lists_quotes_tables_and_rules() {
        let document = Document::parse(
            "- outer\n  - inner **bold**\n\n> quoted\n> text\n\n---\n\n| a | b |\n|---|---|\n| 1 | `2` |\n",
        );
        assert_eq!(
            texts(&document),
            vec![
                (&BlockKind::ListItem { depth: 0 }, "- outer"),
                (&BlockKind::ListItem { depth: 1 }, "- inner bold"),
                (&BlockKind::Quote, "quoted text"),
                (&BlockKind::Rule, ""),
                (&BlockKind::TableRow { header: true }, "a | b"),
                (&BlockKind::TableRow { header: false }, "1 | 2"),
            ]
        );
    }

    #[test]
    fn a_loose_list_item_keeps_its_marker_on_the_first_paragraph() {
        let document = Document::parse("1. first\n\n   second paragraph\n\n2. next\n");
        assert_eq!(
            texts(&document),
            vec![
                (&BlockKind::ListItem { depth: 0 }, "1. first"),
                (&BlockKind::Paragraph, "second paragraph"),
                (&BlockKind::ListItem { depth: 0 }, "2. next"),
            ]
        );
    }
}
