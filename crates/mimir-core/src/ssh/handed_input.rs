//! What a script on a host is given to read, sent only once the script says
//! that it runs (finding R34 of the seventh review).
//!
//! Mimir hands a script its command line, and `sshd` hands that to the login
//! shell. A host may run something else in its place: a `ForceCommand`, a
//! `command=` in `authorized_keys`, a login shell that does not take the
//! line. What was meant for the script, a file, the settings of a shell, is
//! then the input of that other program, and a shell among them would run it
//! line by line.
//!
//! So a script that reads begins with [`SAYS_READY`], and nothing is written
//! before [`READY`] was read. What the host said before that (a greeting of
//! its settings files) is no part of the answer.

use tokio::io::{AsyncRead, AsyncReadExt};

/// What stands before a script that reads.
pub(super) const SAYS_READY: &str = r#"printf "mimir reads\n"; "#;
/// What it prints.
const READY: &[u8] = b"mimir reads\n";
/// The most a host may say before that.
const MOST_BEFORE: usize = 64 << 10;

/// Waits until the script says that it reads. What it printed right behind
/// that; `None` where the output ended, or went on, without it: then another
/// program runs there, or none, and nothing may be written to it.
pub(super) async fn ready(stdout: &mut (impl AsyncRead + Unpin)) -> Option<Vec<u8>> {
    let mut said = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = stdout.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        // The mark may come in two pieces.
        let from = said.len().saturating_sub(READY.len());
        said.extend_from_slice(&buffer[..read]);
        let at = said[from..]
            .windows(READY.len())
            .position(|window| window == READY);
        if let Some(at) = at {
            return Some(said.split_off(from + at + READY.len()));
        }
        if said.len() > MOST_BEFORE {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails where the mark is looked for in one piece of the output alone,
    /// or what stands before it is taken for the answer.
    #[tokio::test]
    async fn only_a_script_that_says_so_is_ready_and_a_greeting_is_no_answer() {
        for (pieces, expected) in [
            (&["mimir reads\n"][..], Some("")),
            (&["Welcome\nmimir reads\n/home/dev"], Some("/home/dev")),
            (&["Welcome\nmimir", " reads", "\nafter"], Some("after")),
            (&["$ "], None),
            (&["mimir reads"], None),
            (&[], None),
        ] {
            let mut output = in_pieces(pieces);
            // What came with the mark, and what comes after it, as the
            // caller puts the answer together.
            let mut rest = ready(&mut output).await;
            if let Some(rest) = &mut rest {
                output.read_to_end(rest).await.unwrap();
            }
            assert_eq!(rest.as_deref(), expected.map(str::as_bytes), "{pieces:?}");
        }
        // A host that never stops talking is not waited for.
        let mut endless = tokio::io::repeat(b'x');
        assert_eq!(ready(&mut endless).await, None);
    }

    /// These pieces one after the other, then the end.
    fn in_pieces(pieces: &[&str]) -> impl AsyncRead + Unpin {
        let (mut writer, reader) = tokio::io::duplex(7);
        let pieces: Vec<String> = pieces.iter().map(|piece| (*piece).to_owned()).collect();
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            for piece in pieces {
                let _ = writer.write_all(piece.as_bytes()).await;
            }
        });
        reader
    }

    /// The mark is one word for every login shell, and what is printed is
    /// what is waited for.
    #[test]
    fn the_script_prints_the_mark() {
        assert!(!SAYS_READY.contains(['\n', '\'', '!']));
        let printed = std::process::Command::new("/bin/sh")
            .args(["-c", SAYS_READY])
            .output()
            .unwrap();
        assert_eq!(printed.stdout, READY);
    }
}
