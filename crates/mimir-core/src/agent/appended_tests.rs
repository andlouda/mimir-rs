//! Reading only what was appended to a session file.

use std::sync::Mutex;

use mimir_proto::PaneId;

use super::*;
use crate::host::{Answer, Capabilities, Session, SessionSpec};

/// Lines that are each unlike every other, as the entries of a session
/// are (an id, a time).
fn lines(from: usize, to: usize) -> Vec<u8> {
    (from..to)
        .flat_map(|number| format!("{{\"uuid\":\"line-{number:08}\"}}\n").into_bytes())
        .collect()
}

// Fails if `joined` appends without finding where the two meet (a plain
// `kept + end`): bytes would be there twice, or missing.
#[test]
fn what_was_appended_is_joined_where_the_end_of_what_is_kept_is_found() {
    let kept = lines(0, 200);
    let now = lines(0, 260);
    // The host is asked for the growth and more: the bytes overlap.
    let end = &now[now.len() - (now.len() - kept.len()) - 3000..];
    assert_eq!(joined(&kept, end), Some(now.clone()));
    // Nothing was appended: nothing is added.
    assert_eq!(
        joined(&kept, &kept[kept.len() - 2000..]),
        Some(kept.clone())
    );
    // The file grew by more than was asked for: the kept end is not in
    // what was read, and nothing is joined.
    let far = lines(400, 600);
    assert_eq!(joined(&kept, &far), None);
    // Too little is kept to know the place again.
    assert_eq!(joined(&kept[..100], &now), None);
    // The same bytes twice in what was read: the place is not certain.
    let same = vec![b'x'; 4 * OVERLAP_BYTES];
    assert_eq!(joined(&same[..2 * OVERLAP_BYTES], &same), None);
}

// Fails if `wanted` asks for the whole end whenever the file changed.
#[test]
fn only_the_growth_and_a_margin_are_asked_for() {
    let whole = 5 << 20;
    assert_eq!(
        wanted(1_000_000, 1_000_300, whole),
        Some(300 + MARGIN_BYTES + OVERLAP_BYTES as u64)
    );
    // A file that got shorter is another file.
    assert_eq!(wanted(1_000_000, 999_999, whole), None);
    // Asking for the rest would save nothing.
    assert_eq!(wanted(0, whole, whole), None);
}

#[test]
fn what_is_kept_loses_its_start_in_whole_steps() {
    let mut bytes = vec![0_u8; 4_500];
    assert!(!shortened(&mut bytes, 4_000, 1_000));
    assert_eq!(bytes.len(), 4_500);
    bytes.resize(5_200, 0);
    assert!(shortened(&mut bytes, 4_000, 1_000));
    assert_eq!(bytes.len(), 4_200);
    assert!(!shortened(&mut bytes, 4_000, 0));
}

/// A host with one file that grows, which notes how much of it each
/// reading asked for.
struct Grows {
    file: Mutex<Vec<u8>>,
    asked_for: Mutex<Vec<u64>>,
}

impl Host for Grows {
    fn name(&self) -> String {
        "grows".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async { Capabilities::default() })
    }

    fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
        Err(HostError::NotSupported("start programs"))
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn read_file_end<'a>(
        &'a self,
        _file: &'a HomePath,
        most: u64,
    ) -> Answer<'a, Result<Option<Vec<u8>>, HostError>> {
        Box::pin(async move {
            self.asked_for.lock().unwrap().push(most);
            let file = self.file.lock().unwrap();
            let most = usize::try_from(most).unwrap_or(usize::MAX);
            Ok(Some(file[file.len().saturating_sub(most)..].to_vec()))
        })
    }
}

// Scenario 1 of finding A5, end to end over the host interface. Fails if
// `read` asks for the whole end every time (without the `wanted` and
// `joined` step), and if a join that cannot be made is not read whole.
#[tokio::test]
async fn a_session_that_grows_is_read_whole_once_and_then_by_what_was_appended() {
    const WHOLE: u64 = 1 << 20;
    let bounds = (WHOLE, 512 << 10, 128 << 10);
    let host = Grows {
        file: Mutex::new(lines(0, 3_000)),
        asked_for: Mutex::new(Vec::new()),
    };
    let ends = Ends::default();
    let file = HomePath::new(["s.jsonl".to_owned()]).expect("a plain name");
    let pane = PaneId(1);
    let size = |host: &Grows| host.file.lock().unwrap().len() as u64;

    let listed = size(&host);
    let (first, inside) = read(&host, &ends, pane, &file, listed, bounds)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first, lines(0, 3_000));
    assert!(!inside);

    // The agent writes ten more lines; between the listing and the
    // reading it writes two more.
    host.file.lock().unwrap().extend(lines(3_000, 3_010));
    let listed = size(&host);
    host.file.lock().unwrap().extend(lines(3_010, 3_012));
    let (second, inside) = read(&host, &ends, pane, &file, listed, bounds)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second, lines(0, 3_012));
    assert!(!inside);
    let asked = host.asked_for.lock().unwrap().clone();
    assert_eq!(asked[0], WHOLE);
    assert_eq!(asked.len(), 2);
    assert!(asked[1] < 100 << 10, "{asked:?}");

    // The file is written anew: nothing can be joined, it is read whole.
    *host.file.lock().unwrap() = lines(9_000, 9_500);
    let listed = size(&host);
    let (third, _) = read(&host, &ends, pane, &file, listed, bounds)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(third, lines(9_000, 9_500));
    // Another pane starts from nothing, and forgetting a pane does, too.
    let before = host.asked_for.lock().unwrap().len();
    read(&host, &ends, PaneId(2), &file, listed, bounds)
        .await
        .unwrap();
    ends.lock().unwrap().forget(pane);
    read(&host, &ends, pane, &file, listed, bounds)
        .await
        .unwrap();
    let asked = host.asked_for.lock().unwrap().clone();
    assert_eq!(&asked[before..], [WHOLE, WHOLE]);
}

// Review finding AS-10. Fails without `grew_as_listed` in `read`: the
// file grew by more than the margin, the last bytes of what is kept stand
// once more further on (two results of a tool that end alike), and the
// join at that later place left the entries between out.
#[tokio::test]
async fn a_join_that_added_less_than_the_file_grew_by_is_read_whole() {
    const WHOLE: u64 = 4 << 20;
    let bounds = (WHOLE, 2 << 20, 512 << 10);
    // A long result whose end is the same both times it is written.
    // (Lines unlike one another, so that the place is found exactly
    // once in what is read: the later one.)
    let same_end = lines(900_000, 900_400);
    assert!(same_end.len() >= 2 * OVERLAP_BYTES);
    let mut first = lines(0, 100);
    first.extend(&same_end);
    let host = Grows {
        file: Mutex::new(first.clone()),
        asked_for: Mutex::new(Vec::new()),
    };
    let ends = Ends::default();
    let file = HomePath::new(["s.jsonl".to_owned()]).expect("a plain name");
    let pane = PaneId(1);
    let listed = first.len() as u64;
    read(&host, &ends, pane, &file, listed, bounds)
        .await
        .unwrap()
        .unwrap();
    // Much is written after the listing was taken, and it ends alike.
    let mut now = first.clone();
    now.extend(lines(100, 110));
    let listed = now.len() as u64;
    now.extend(lines(110, 6_000));
    now.extend(&same_end);
    *host.file.lock().unwrap() = now.clone();
    let (read_now, _) = read(&host, &ends, pane, &file, listed, bounds)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read_now, now);
    assert!(!grew_as_listed(100, 400, 299) && grew_as_listed(100, 400, 300));
}
