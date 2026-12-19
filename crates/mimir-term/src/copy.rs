//! Transformations of text on its way to the clipboard (docs/SPEC.md,
//! "Kopieren"). They work on text and not on the grid: by then soft wraps
//! are joined and the spaces at the end of lines are gone
//! (`Terminal::text_between`).

/// The sides of a box.
const VERTICAL: &[char] = &['│', '┃', '║', '╎', '╏', '┆', '┇', '┊', '┋'];
/// What the borders at the top and the bottom of a box are drawn with.
const HORIZONTAL: &[char] = &['─', '━', '═', '╌', '╍', '┄', '┅', '┈', '┉'];
/// Where a border begins: a corner, or the joint of a line that divides a box.
const LEFT_ENDS: &[char] = &['┌', '└', '├', '╭', '╰', '┏', '┗', '┣', '╔', '╚', '╠'];
/// Where a border ends.
const RIGHT_ENDS: &[char] = &['┐', '┘', '┤', '╮', '╯', '┓', '┛', '┫', '╗', '╝', '╣'];

/// "Als eine Zeile kopieren": text that a program wrapped by itself, as one
/// line.
///
/// Every line break goes, together with the blanks before it and the
/// indentation after it; blank lines go completely. What stands in its
/// place:
///
/// - nothing, if every line is a single word: a URL or a path was cut
///   inside the word;
/// - one space otherwise: a command was wrapped between its words.
///
/// A backslash that ends a line and continues a shell command on the next
/// one goes as well and leaves that one space, also between single words.
/// It stays where it continues nothing: on the last line, and when it is
/// itself escaped by a backslash before it.
pub fn as_one_line(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();

    let mut parts = Vec::with_capacity(lines.len());
    // Lines of one word each are still a command if a backslash joins them.
    let mut command = false;
    for (index, &line) in lines.iter().enumerate() {
        let followed = index + 1 < lines.len();
        let part = match line.strip_suffix('\\') {
            Some(rest) if followed && is_continued(line) => {
                command = true;
                rest.trim_end()
            }
            _ => line,
        };
        command |= part.contains(char::is_whitespace);
        if !part.is_empty() {
            parts.push(part);
        }
    }
    parts.join(if command { " " } else { "" })
}

/// Whether the backslash at the end of the line continues it on the next
/// one. An even number of them are backslashes that the shell takes as text.
fn is_continued(line: &str) -> bool {
    let backslashes = line.len() - line.trim_end_matches('\\').len();
    backslashes % 2 == 1
}

/// Copied text without the frame of an agent's box.
///
/// Agents draw boxes around their prompt and their questions. Two kinds of
/// lines belong to such a frame, and each line is judged by itself, so that
/// a selection of some lines of a box loses the frame as well:
///
/// - A border: a corner or joint at both ends and between them nothing but
///   the line it is drawn with, or that line and a title (`╭────╮`,
///   `├────┤`, `╰─ title ─╯`). It is dropped, title and line break included.
/// - A line between the two sides of a box (`│ text │`). It loses the left
///   side with one blank after it, and the right side with all blanks
///   before and after it. Blanks before the left side stay, as the
///   indentation of the content.
///
/// Everything else stays byte for byte, because the same characters occur
/// in ordinary output. In doubt a frame stays:
///
/// - A side at one end only is none: the output of `tree` begins with
///   bars, and some agents mark a message with a bar on the left. This is
///   also what is left of the first and the last line when a selection
///   starts or ends in the middle of them.
/// - A line with a third bar between the sides is the row of a table, and
///   a border with a joint or a corner between its ends belongs to a table
///   or a drawing.
/// - A border without one of its ends, or a rule without corners, is a
///   line that someone drew.
pub fn without_box_frame(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut first = true;
    for line in text.split('\n') {
        if is_border(line) {
            continue;
        }
        if !first {
            result.push('\n');
        }
        first = false;
        match between_sides(line) {
            // An empty line of a box is an empty line and not indentation.
            Some((_, "")) => {}
            Some((indentation, content)) => {
                result.push_str(indentation);
                result.push_str(content);
            }
            None => result.push_str(line),
        }
    }
    result
}

/// Whether the line is the top or the bottom of a box or divides one.
fn is_border(line: &str) -> bool {
    let mut characters = line.trim().chars();
    let (Some(left), Some(right)) = (characters.next(), characters.next_back()) else {
        return false;
    };
    let between = characters.as_str();
    // A title may touch one of the ends, the line of the border the other.
    let drawn = between.starts_with(HORIZONTAL) || between.ends_with(HORIZONTAL);
    LEFT_ENDS.contains(&left)
        && RIGHT_ENDS.contains(&right)
        && drawn
        && between.chars().all(fits_in_border)
}

/// Whether the character can stand between the ends of a border: the line
/// itself or the text of a title, but no other piece of a frame.
fn fits_in_border(character: char) -> bool {
    // The Unicode block "Box Drawing".
    let frame = ('\u{2500}'..='\u{257f}').contains(&character);
    !frame || HORIZONTAL.contains(&character)
}

/// The indentation and the content of a line that has a side of a box at
/// both ends and no further one between them.
fn between_sides(line: &str) -> Option<(&str, &str)> {
    let indentation = &line[..line.len() - line.trim_start().len()];
    let mut characters = line.trim().chars();
    let (Some(left), Some(right)) = (characters.next(), characters.next_back()) else {
        return None;
    };
    let between = characters.as_str();
    if !VERTICAL.contains(&left) || !VERTICAL.contains(&right) || between.contains(VERTICAL) {
        return None;
    }
    let content = between.strip_prefix(' ').unwrap_or(between).trim_end();
    Some((indentation, content))
}
