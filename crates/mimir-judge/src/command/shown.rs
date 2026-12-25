//! A line as it stands on the screen, judged before Enter is sent to it.

use super::*;

/// How many words of a line on the screen are tried as the beginning of a
/// command. A line with more is asked about.
const MAX_SHOWN_STARTS: usize = Limit::ShownStarts.bound();

/// Judges a line as it stands on the screen at the cursor, before Enter is
/// sent to it. The prompt of the shell stands in front of the command, and
/// which part is the prompt cannot be told; so every word of the line is
/// tried as the beginning of a command. Such a line is never simple: no rule
/// applies to Enter.
///
/// The rule for a program that is not written out is left out here
/// ([`judge_text`]): the prompt in front is no program, and nearly every
/// prompt holds a `$`, a bracket or a `~`.
///
/// A line break in it is one of the screen: a row that is full to its last
/// column may go on in the next one or not, and nobody says which. So the
/// line is read both ways, with the break and without it: `curl x.y` over
/// `|sh` is one command, and a row of output over `rm -rf x` is none.
///
/// The whole of it has a bound ([`Limit::Field`], [`Limit::ShownRows`],
/// [`Limit::ShownWork`]). Beyond it the line is asked about, and a barred name
/// that is written out in it stays refused.
pub fn judge_shown(line: &str, own: &[Vec<String>]) -> Judgment {
    let mut work = ShownWork {
        left: Limit::ShownWork.bound(),
        over: line.len() > Limit::Field.bound(),
    };
    let mut judgment = Judgment::default();
    if !work.over {
        judgment = one_reading(line, own, &mut work);
        if line.contains('\n') {
            let mut readings = vec![one_reading(&line.replace('\n', ""), own, &mut work)];
            // And from every row on: what is above it may be output.
            for (row, (at, _)) in line.match_indices('\n').enumerate() {
                // Nor is another reading put together once the work is used up.
                if work.over || row == Limit::ShownRows.bound() {
                    work.over = true;
                    break;
                }
                readings.extend(work.judge(&line[at + 1..].replace('\n', ""), own));
            }
            for reading in readings {
                judgment.refused |= reading.refused;
                judgment.dangers.extend(reading.dangers);
            }
        }
    }
    if work.over {
        judgment.refused |= too_long_names_barred(line);
        judgment.dangers.push(Danger::Pattern(Pattern::ManyBraces));
    }
    judgment.dangers.sort();
    judgment.dangers.dedup();
    judgment.compound = true;
    judgment.words.clear();
    judgment
}

/// What is left of the work for one line on the screen.
struct ShownWork {
    left: usize,
    /// Something was not read.
    over: bool,
}

impl ShownWork {
    /// Judges one more reading, if there is work left for it.
    fn judge(&mut self, text: &str, own: &[Vec<String>]) -> Option<Judgment> {
        match self.left.checked_sub(text.len()) {
            Some(left) if !self.over => {
                self.left = left;
                Some(judge_text(text, own))
            }
            _ => {
                self.over = true;
                None
            }
        }
    }
}

/// One reading of [`judge_shown`].
fn one_reading(line: &str, own: &[Vec<String>], work: &mut ShownWork) -> Judgment {
    let mut judgment = work.judge(line, own).unwrap_or_default();
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for start in 1..tokens.len().min(MAX_SHOWN_STARTS) {
        let Some(rest) = work.judge(&tokens[start..].join(" "), own) else {
            break;
        };
        judgment.refused |= rest.refused;
        judgment.dangers.extend(rest.dangers);
    }
    if tokens.len() > MAX_SHOWN_STARTS {
        // The words beyond were not tried as a beginning.
        judgment.dangers.push(Danger::Pattern(Pattern::ManyBraces));
    }
    judgment
}
