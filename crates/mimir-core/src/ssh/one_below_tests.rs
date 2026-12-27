//! What a host prints for the files one directory below, read as data.
//! Above each test stands the line of `one_below.rs` to revert to see it
//! fail. The script itself runs against the test server in
//! `tests/ssh.rs`.

use super::super::remote_command;
use super::*;

fn below(directory: &str, name: &str, modified_s: u64, size: u64) -> FileBelow {
    FileBelow {
        directory: directory.to_owned(),
        file: crate::host::FileInfo {
            name: name.to_owned(),
            modified_ms: modified_s * 1000,
            size,
        },
    }
}

// Fails if `listed_file_below` splits the place anywhere but at its one
// slash, or hands on the time and the size unread.
#[test]
fn a_line_is_a_time_a_size_and_a_file_in_a_directory() {
    let listed = b"1700000000 5 ./-srv-work/one.jsonl/\n1700000060 0 ./-home-u-proj/two.jsonl/\n";

    assert_eq!(
        listed_below(listed),
        [
            below("-srv-work", "one.jsonl", 1_700_000_000, 5),
            below("-home-u-proj", "two.jsonl", 1_700_000_060, 0),
        ]
    );
}

// Fails if `listed_file_below` drops `plain_name(directory)`, or builds the
// file without `listed_file` (which asks `plain_name` for the name and
// digits for the numbers).
#[test]
fn a_line_that_is_not_of_the_form_of_the_script_is_left_out() {
    let hostile: [&[u8]; 16] = [
        // No directory, or one level too deep.
        b"1700000000 5 ./one.jsonl/",
        b"1700000000 5 ./a/b/one.jsonl/",
        // Not below the place that was asked about.
        b"1700000000 5 /etc/passwd/",
        b"1700000000 5 ../a/one.jsonl/",
        b"1700000000 5 ./../one.jsonl/",
        b"1700000000 5 ./a/../",
        b"1700000000 5 ./a/./",
        // Names that are not plain.
        b"1700000000 5 ./a b/one.jsonl/",
        b"1700000000 5 ./a/one two.jsonl/",
        b"1700000000 5 ./$(id)/one.jsonl/",
        b"1700000000 5 ./a/;reboot.jsonl/",
        // Numbers that are none, a line that is cut, an empty name.
        b"yesterday 5 ./a/one.jsonl/",
        b"1700000000 many ./a/one.jsonl/",
        b"1700000000 5 ./a/one.jsonl",
        b"1700000000 5 ./a//",
        b"1700000000 5 .//one.jsonl/",
    ];
    for line in hostile {
        let read = listed_below(line);
        assert!(
            read.is_empty(),
            "{:?}: {read:?}",
            String::from_utf8_lossy(line)
        );
    }
}

// Fails if `listed_below` reads the listing with `lines()`, or if
// `listed_file_below` takes a place with no slash inside: a name with a
// line break in it would make a file of its second half.
#[test]
fn a_name_with_a_line_break_makes_no_file() {
    // The file `b\n1700000001 9 .` in the directory `a`, then the
    // directory `a\n1700000002 9 .` with the file `f`, as `stat` prints
    // them; and a name that ends in a carriage return.
    let listed = b"1700000000 5 ./a/b\n1700000001 9 ./\n1700000000 5 ./a\n1700000002 9 ./f/\n1700000003 1 ./a/c\r/\n1700000004 2 ./a/good.jsonl/\n";

    assert_eq!(
        listed_below(listed),
        [below("a", "good.jsonl", 1_700_000_004, 2)]
    );
}

// Fails if `listed_below` loses `.take(MAX_LISTED_FILES)`, or reads the
// bytes without `listing` (which cuts a listing that is too long after its
// last whole line).
#[test]
fn a_listing_without_end_is_cut() {
    let mut listed = Vec::new();
    for number in 0..MAX_LISTED_FILES + 50 {
        listed.extend_from_slice(format!("1700000000 1 ./a/{number}.jsonl/\n").as_bytes());
    }
    assert_eq!(listed_below(&listed).len(), MAX_LISTED_FILES);

    // Longer than a listing may be: only whole lines of its start count.
    let line = format!("1700000000 1 ./{}/x.jsonl/\n", "d".repeat(200));
    let mut long = Vec::new();
    while long.len() <= MAX_LISTING_BYTES {
        long.extend_from_slice(line.as_bytes());
    }
    long.extend_from_slice(b"1700000000 1 ./a/half");
    let read = listed_below(&long);
    assert!(!read.is_empty());
    assert!(read.len() <= MAX_LISTING_BYTES / line.len());
    assert!(read.iter().all(|found| found.file.name == "x.jsonl"));
}

// Fails if `LIST_ONE_BELOW` puts a name anywhere without `./` before it,
// gets a line break or an exclamation mark, or loses the bounds of its
// depth.
#[test]
fn the_script_is_fixed_and_takes_the_names_as_words() {
    let line = remote_command(LIST_ONE_BELOW, &[".claude", "projects"]).unwrap();
    assert!(line.ends_with(" mimir '.claude' 'projects'"), "{line}");
    assert!(!LIST_ONE_BELOW.contains(" \"$name\"") && !LIST_ONE_BELOW.contains(" \"$1\""));
    assert!(LIST_ONE_BELOW.contains("./$name"));
    assert!(!LIST_ONE_BELOW.contains(['\n', '!']));
    assert!(LIST_ONE_BELOW.contains("-mindepth 2 -maxdepth 2 -type f"));
    // The newest first, and the cut after the order (finding RS-7): the
    // number in the script is the bound of a listing.
    let ordered = format!("| LC_ALL=C sort -rn | head -n {MAX_LISTED_FILES};");
    assert!(LIST_ONE_BELOW.contains(&ordered), "{LIST_ONE_BELOW}");
    // It follows no link, and it writes nothing: no redirection but those
    // that throw away what `stat` and `find` complain about.
    assert!(!LIST_ONE_BELOW.contains("find -L") && !LIST_ONE_BELOW.contains("find -H"));
    assert_eq!(
        LIST_ONE_BELOW.matches('>').count(),
        LIST_ONE_BELOW.matches(">/dev/null").count() + LIST_ONE_BELOW.matches("2>&1").count()
    );
}
