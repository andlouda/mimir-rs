//! The notes of the page "Settings": the sentences that explain. In a wide
//! window they stand in the rail beside the content, where scrolling does
//! not take them away; in a narrow one they are the last block of the main
//! part.

use super::*;

impl SettingsPage {
    /// The notes: the sentences that explain. How the settings file is
    /// changed, and, where places are listed, what is in none of them.
    pub(super) fn notes(&self) -> Div {
        let file = titled_note(t!("settings.file").into_owned(), file_hint())
            .debug_selector(|| "settings-file-note".into());
        let text_size = titled_note(
            t!("settings.text_size").into_owned(),
            page::note(self.text_size_note()),
        )
        .debug_selector(|| "settings-text-size-note".into());
        let places = (!self.info.places.is_empty()).then(|| {
            let title = t!("settings.places_note_title").into_owned();
            let text = page::note(t!("settings.places_note").into_owned());
            titled_note(title, text).debug_selector(|| "settings-places-note".into())
        });
        div()
            .debug_selector(|| "settings-notes".into())
            .flex_none()
            .flex()
            .flex_col()
            .gap(m(2. * PAD))
            .child(text_size)
            .child(file)
            .children(places)
    }

    /// What the note about the text size says: what it changes, and where
    /// the choice is kept. Where it lasts only for this run, why.
    fn text_size_note(&self) -> String {
        let what = t!("settings.text_size_note").into_owned();
        let kept = match &self.text_size_kept {
            TextSizeKept::InFile => t!("settings.text_size_in_file").into_owned(),
            TextSizeKept::InEntry => t!("settings.text_size_in_entry").into_owned(),
            TextSizeKept::NoFile => t!("settings.text_size_no_file").into_owned(),
            TextSizeKept::FileInvalid => t!("settings.text_size_file_invalid").into_owned(),
            TextSizeKept::NotWritten(reason) => {
                t!("settings.text_size_not_written", reason = reason).into_owned()
            }
        };
        format!("{what} {kept}")
    }

    /// The rail of a wide window, with the notes in it.
    pub(super) fn rail(&self) -> Stateful<Div> {
        page::rail("settings-rail")
            .debug_selector(|| "settings-rail".into())
            // The first note starts on the line of the first section's name.
            // Inside its element: GPUI does not count a margin of the first
            // child when it says how far the rail scrolls.
            .child(
                div()
                    .pt(m(FIRST_SECTION_GAP - PAD + ROW_INSET))
                    .child(self.notes()),
            )
    }
}

/// A note with its name above it.
fn titled_note(title: String, text: Div) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(m(PAD_SMALL))
        .child(page::note_title(title))
        .child(text)
}

/// Where the given pieces stand in a text, in the order of the text. A
/// piece the text does not hold is left out.
fn ranges_of(text: &str, pieces: &[&str]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = pieces
        .iter()
        .filter_map(|&piece| {
            let start = text.find(piece)?;
            Some(start..start + piece.len())
        })
        .collect();
    ranges.sort_by_key(|range| range.start);
    ranges
}

/// The sentence about the settings file: how the file is changed, and what
/// can stand in it. It is set like [`page::note`]; its entries are literal,
/// so they are set in the terminal's typeface and as bright as text that is
/// read.
fn file_hint() -> Div {
    let rendering = RENDERING_ENTRY.to_owned();
    let persistence = PERSISTENCE_ENTRY.to_owned();
    let hint = t!(
        "settings.file_hint",
        rendering = rendering,
        persistence = persistence
    )
    .into_owned();
    let entries = ranges_of(&hint, &[RENDERING_ENTRY, PERSISTENCE_ENTRY]);
    let read = HighlightStyle {
        color: Some(rgb(TEXT).into()),
        ..HighlightStyle::default()
    };
    let literal = SharedString::from(MONO_FONT);
    // The highlights cut the text into runs at the entries; only a run that
    // lies inside an override gets the other typeface.
    let hint = StyledText::new(SharedString::from(hint))
        .with_highlights(entries.iter().cloned().map(|range| (range, read)))
        .with_font_family_overrides(entries.into_iter().map(|range| (range, literal.clone())));
    div()
        .flex_none()
        .font_family(PROSE_FONT)
        .text_size(m(PROSE_SIZE))
        .line_height(m(PROSE_LINE))
        .text_color(rgb(TEXT_MUTED))
        .child(hint)
}
