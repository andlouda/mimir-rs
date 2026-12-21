//! Where in Git a directory on a host is: the branch that is checked out,
//! or the commit of a detached head, and the linked worktree it is in.
//!
//! Every host tells it in the same few lines, which are read here and
//! nowhere else ([`head_in`]):
//!
//! ```text
//! main                  or   worktree <name of the linked worktree>
//! branch <short name>   or   detached <short id of the commit>
//! ```
//!
//! What a host tells is data and is not taken at its word: two lines and
//! nothing else, every name one line of at most
//! [`mimir_proto::MAX_GIT_NAME_BYTES`] without a control character and
//! without a character that hides or turns what stands around it, a
//! commit in hexadecimal digits. Anything else is no answer at all; nothing
//! of it is passed on changed.
//!
//! The top of the worktree a directory is in is asked on its own and told
//! as one line with an absolute path ([`top_in`]), held to the rules of
//! any directory a host tells.

use mimir_proto::{GitAt, GitHead, MAX_GIT_NAME_BYTES};

/// The most bytes a host may tell: two lines, each a word and a name.
pub const MAX_HEAD_BYTES: usize = 2 * (MAX_GIT_NAME_BYTES + 16);

/// The shortest and the longest id of a commit that is taken: Git shortens
/// to at least four digits, and an id of SHA-256 has 64.
const COMMIT_DIGITS: std::ops::RangeInclusive<usize> = 4..=64;

/// What a host told of a directory, as a [`GitHead`]; `None` for anything
/// that does not read exactly as the module says.
pub fn head_in(told: &[u8]) -> Option<GitHead> {
    if told.len() > MAX_HEAD_BYTES {
        return None;
    }
    let text = std::str::from_utf8(told).ok()?;
    let text = text.strip_suffix('\n')?;
    let mut lines = text.split('\n');
    let (Some(tree), Some(at), None) = (lines.next(), lines.next(), lines.next()) else {
        return None;
    };
    let worktree = match tree {
        "main" => None,
        _ => Some(git_name(tree.strip_prefix("worktree ")?)?),
    };
    let at = if let Some(name) = at.strip_prefix("branch ") {
        GitAt::Branch {
            name: git_name(name)?,
        }
    } else {
        let commit = at.strip_prefix("detached ")?;
        let fits = COMMIT_DIGITS.contains(&commit.len())
            && commit.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !fits {
            return None;
        }
        GitAt::Detached {
            commit: commit.to_owned(),
        }
    };
    Some(GitHead { at, worktree })
}

/// The most bytes a host may tell of the top of a worktree: the longest
/// directory and its line break.
pub const MAX_TOP_BYTES: usize = crate::host::MAX_DIRECTORY_BYTES + 1;

/// The top of a worktree as a host told it (what `git rev-parse
/// --show-toplevel` prints): exactly one line, ended by its line break,
/// with an absolute path as [`crate::host::directory_text`] lets it
/// through. `None` for anything else, also for more than
/// [`MAX_TOP_BYTES`]; nothing of it is passed on changed.
pub fn top_in(told: &[u8]) -> Option<String> {
    if told.len() > MAX_TOP_BYTES {
        return None;
    }
    let line = told.strip_suffix(b"\n")?;
    if line.contains(&b'\n') {
        return None;
    }
    crate::host::directory_text(line)
}

/// A name of a branch or a worktree as a host told it, if it can be shown
/// as it is: not empty, no blank at its edges, at most
/// [`MAX_GIT_NAME_BYTES`], and no character that is not to be seen.
fn git_name(name: &str) -> Option<String> {
    let fits = !name.is_empty() && name.len() <= MAX_GIT_NAME_BYTES && name.trim() == name;
    (fits && !name.chars().any(unseen)).then(|| name.to_owned())
}

/// Whether a character steers a terminal, breaks a line, has no width (and
/// so hides what is there) or turns the direction of writing (and so shows
/// something else than is there).
fn unseen(character: char) -> bool {
    character.is_control()
        || matches!(
            u32::from(character),
            // Soft hyphen, combining grapheme joiner, Arabic letter mark.
            0x00AD | 0x034F | 0x061C
            // Hangul fillers, which show as nothing.
            | 0x115F | 0x1160 | 0x3164 | 0xFFA0
            // Khmer vowels without form, Mongolian selectors and separator.
            | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            // Zero width space, joiners, marks of direction.
            | 0x200B..=0x200F
            // Line and paragraph separator, embeddings and overrides.
            | 0x2028..=0x202E
            // Word joiner, invisible operators, isolates, old controls.
            | 0x2060..=0x206F
            // Variation selectors.
            | 0xFE00..=0xFE0F
            // Byte order mark, interlinear annotation.
            | 0xFEFF | 0xFFF9..=0xFFFB
            // Musical formatting without width.
            | 0x1D173..=0x1D17A
            // Tags and the supplement of variation selectors.
            | 0xE0000..=0xE007F | 0xE0100..=0xE01EF
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str) -> GitHead {
        GitHead {
            at: GitAt::Branch {
                name: name.to_owned(),
            },
            worktree: None,
        }
    }

    #[test]
    fn a_branch_a_worktree_and_a_detached_head_are_read() {
        assert_eq!(head_in(b"main\nbranch main\n"), Some(branch("main")));
        assert_eq!(
            head_in("main\nbranch feature/ä-ü_1.2\n".as_bytes()),
            Some(branch("feature/ä-ü_1.2"))
        );
        assert_eq!(
            head_in(b"worktree hotfix\nbranch fix/login\n"),
            Some(GitHead {
                at: GitAt::Branch {
                    name: "fix/login".to_owned()
                },
                worktree: Some("hotfix".to_owned()),
            })
        );
        assert_eq!(
            head_in(b"main\ndetached 1a2b3c4\n"),
            Some(GitHead {
                at: GitAt::Detached {
                    commit: "1a2b3c4".to_owned()
                },
                worktree: None,
            })
        );
    }

    #[test]
    fn anything_else_a_host_tells_is_no_answer() {
        for told in [
            "",
            "\n",
            "main\n",
            // No line break at the end: the answer may have been cut.
            "main\nbranch main",
            "main\nbranch main\n\n",
            "main\nbranch main\nbranch other\n",
            // A worktree name with a line break in it makes three lines.
            "worktree a\nbranch evil\nbranch main\n",
            "trunk\nbranch main\n",
            "main\ntag v1\n",
            "main\nbranch \n",
            "main\nbranch  main\n",
            "main\nbranch main \n",
            "main\nbranch a\rb\n",
            "main\nbranch a\u{1b}[31mb\n",
            "main\nbranch a\u{202e}b\n",
            "main\nbranch a\u{200b}b\n",
            "main\nbranch a\u{2066}b\n",
            "main\nbranch a\u{feff}b\n",
            "worktree a\u{202e}b\nbranch main\n",
            "worktree \nbranch main\n",
            "main\ndetached \n",
            "main\ndetached xyz1234\n",
            "main\ndetached 1a2\n",
            "main\ndetached 1a2b3c4 \n",
        ] {
            assert_eq!(head_in(told.as_bytes()), None, "{told:?}");
        }
        // Not text.
        assert_eq!(head_in(b"main\nbranch \xff\xfe\n"), None);
    }

    #[test]
    fn the_top_of_a_worktree_is_one_line_with_an_absolute_path() {
        assert_eq!(top_in(b"/srv/app\n").as_deref(), Some("/srv/app"));
        assert_eq!(
            top_in("/home/u/src/äpp it's $HOME\n".as_bytes()).as_deref(),
            Some("/home/u/src/äpp it's $HOME")
        );
        for told in [
            "",
            "\n",
            // No line break at the end: the answer may have been cut.
            "/srv/app",
            "/srv/app\n\n",
            "/srv/app\n/srv/other\n",
            "relative/app\n",
            "/srv/a\rb\n",
            "/srv/a\u{1b}[31mb\n",
            "/srv/a\u{7}b\n",
        ] {
            assert_eq!(top_in(told.as_bytes()), None, "{told:?}");
        }
        // Not text.
        assert_eq!(top_in(b"/srv/\xff\xfe\n"), None);
        // Up to the longest directory a host may tell, and not beyond.
        let longest = format!("/{}", "d".repeat(MAX_TOP_BYTES - 2));
        assert_eq!(
            top_in(format!("{longest}\n").as_bytes()).as_deref(),
            Some(longest.as_str())
        );
        let longer = format!("/{}", "d".repeat(MAX_TOP_BYTES - 1));
        assert_eq!(top_in(format!("{longer}\n").as_bytes()), None);
    }

    #[test]
    fn a_name_is_taken_up_to_its_limit_and_not_a_byte_beyond() {
        let longest = "b".repeat(MAX_GIT_NAME_BYTES);
        let told = format!("main\nbranch {longest}\n");
        assert_eq!(head_in(told.as_bytes()), Some(branch(&longest)));
        let longer = "b".repeat(MAX_GIT_NAME_BYTES + 1);
        let told = format!("main\nbranch {longer}\n");
        assert_eq!(head_in(told.as_bytes()), None);
        // However it is laid out, more than a host may tell is nothing.
        assert_eq!(head_in(&vec![b'a'; MAX_HEAD_BYTES + 1]), None);
    }
}
