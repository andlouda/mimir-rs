//! How loaded a host says it is: the processors it uses, its load average
//! and its memory, as a fixed script on the host (or this machine itself)
//! puts them into lines. What a host says is data, and it is read strictly:
//! a part that is missing is missing, anything odd makes the whole answer
//! unknown, and an unknown answer shows no tag.

use mimir_core::host_load::{load_in, MAX_CPUS, MAX_LOAD_TOLD};
use mimir_proto::{CpuLoad, HostLoad};

/// What a Linux host with four processors says.
const WHOLE: &str = "online 0-3\n\
                     loadavg 2.43 1.90 1.20 3/412 12345\n\
                     MemTotal:       16000000 kB\n\
                     MemAvailable:    7680000 kB\n";

fn load(told: &str) -> Option<HostLoad> {
    load_in(told.as_bytes())
}

#[test]
fn a_whole_answer_is_read_as_the_load_on_the_processors_and_the_memory_in_use() {
    assert_eq!(
        load(WHOLE),
        Some(HostLoad {
            cpu: Some(CpuLoad {
                hundredths: 243,
                cpus: 4,
            }),
            // 8 320 000 of 16 000 000 kB are in use: 52 %.
            memory_percent: Some(52),
        })
    );
    // The order of the lines does not matter, nor a missing last break.
    let turned = "MemAvailable: 7680000 kB\nMemTotal: 16000000 kB\n\
                  loadavg 2.43 1.90 1.20 3/412 12345\nonline 0-3";
    assert_eq!(load(turned), load(WHOLE));
}

#[test]
fn the_processors_are_counted_from_the_list_the_system_keeps() {
    let with = |online: &str| {
        let told = format!("online {online}\nloadavg 0.50 0.40 0.30 1/100 7\n");
        load(&told).and_then(|load| load.cpu).map(|cpu| cpu.cpus)
    };
    assert_eq!(with("0"), Some(1));
    assert_eq!(with("0-3"), Some(4));
    assert_eq!(with("0,2-3,6"), Some(4));
    assert_eq!(with("0-8191"), Some(MAX_CPUS));
    // Nothing else is a list of processors: the whole answer is unknown.
    for odd in [
        "",
        "-",
        "3-0",
        "0-3,2",
        "0,0",
        "1,0",
        "0-3,",
        ",0",
        "0 - 3",
        " 0-3",
        "0-3 ",
        "+1",
        "-1",
        "0x1",
        "a",
        "0-8192",
        "0-99999999999999999999",
        "0--3",
        "0-3-5",
        "0;1",
    ] {
        let told = format!("online {odd}\nloadavg 0.50 0.40 0.30 1/100 7\n");
        // An empty value is a file that was not there, not a wrong one:
        // the load is missing, but the answer is no load at all as well.
        assert_eq!(load(&told), None, "{odd:?}");
    }
}

#[test]
fn the_load_is_the_first_of_the_three_averages_in_hundredths() {
    let with = |averages: &str| {
        let told = format!("online 0-1\nloadavg {averages}\n");
        load(&told)
            .and_then(|load| load.cpu)
            .map(|cpu| cpu.hundredths)
    };
    assert_eq!(with("0.00 0.00 0.00 1/1 1"), Some(0));
    assert_eq!(with("0.07 0.00 0.00 1/1 1"), Some(7));
    assert_eq!(with("12.50 9.00 3.25 17/900 31337"), Some(1250));
    assert_eq!(with("999999.99 1.00 1.00 1/1 1"), Some(99_999_999));
    for odd in [
        "1.0 0.00 0.00 1/1 1",
        "1.000 0.00 0.00 1/1 1",
        "1 0.00 0.00 1/1 1",
        "-1.00 0.00 0.00 1/1 1",
        "+1.00 0.00 0.00 1/1 1",
        "1,00 0.00 0.00 1/1 1",
        "nan 0.00 0.00 1/1 1",
        "inf 0.00 0.00 1/1 1",
        "1e3 0.00 0.00 1/1 1",
        "1000000.00 0.00 0.00 1/1 1",
        ".50 0.00 0.00 1/1 1",
        "0.50 0.00 0.00",
        "0.50 0.00 0.00 1/1",
        "0.50 0.00 0.00 1/1 1 extra",
        "0.50  0.00 0.00 1/1 1",
        "0.50 0.00 0.00 1-1 1",
        "0.50 0.00 0.00 1/1 x",
        "0.50 x.00 0.00 1/1 1",
        "0.50\t0.00 0.00 1/1 1",
    ] {
        let told = format!("online 0-1\nloadavg {odd}\n");
        assert_eq!(load(&told), None, "{odd:?}");
    }
}

#[test]
fn the_memory_in_use_is_a_share_rounded_down() {
    let with = |total: &str, available: &str| {
        let told = format!("MemTotal: {total}\nMemAvailable: {available}\n");
        load(&told).and_then(|load| load.memory_percent)
    };
    assert_eq!(with("1000 kB", "1000 kB"), Some(0));
    assert_eq!(with("1000 kB", "0 kB"), Some(100));
    // 90.9 % is 90: not yet above the threshold.
    assert_eq!(with("1000 kB", "91 kB"), Some(90));
    assert_eq!(with("1000 kB", "90 kB"), Some(91));
    assert_eq!(with("999999999999999 kB", "0 kB"), Some(100));
    for (total, available) in [
        ("0 kB", "0 kB"),
        ("1000 kB", "1001 kB"),
        ("1000", "10 kB"),
        ("1000 KB", "10 kB"),
        ("1000 MB", "10 kB"),
        ("-1000 kB", "10 kB"),
        ("1000.5 kB", "10 kB"),
        ("1000 kB extra", "10 kB"),
        ("1000000000000000 kB", "10 kB"),
        ("", "10 kB"),
    ] {
        let told = format!("MemTotal: {total}\nMemAvailable: {available}\n");
        assert_eq!(load(&told), None, "{total:?} {available:?}");
    }
    // Without a space between the name and the number it is no line of
    // the kernel either.
    assert_eq!(load("MemTotal:1000 kB\nMemAvailable: 10 kB\n"), None);
}

#[test]
fn what_a_host_does_not_say_is_missing_and_nothing_at_all_is_no_load() {
    // A host without /proc/meminfo: the load alone.
    let told = "online 0-3\nloadavg 0.40 0.30 0.20 1/100 7\n";
    assert_eq!(
        load(told),
        Some(HostLoad {
            cpu: Some(CpuLoad {
                hundredths: 40,
                cpus: 4,
            }),
            memory_percent: None,
        })
    );
    // A kernel without MemAvailable: no memory, as nothing can be told of
    // what is free.
    let told = "online 0-3\nloadavg 0.40 0.30 0.20 1/100 7\nMemTotal: 1000 kB\n";
    assert_eq!(load(told).unwrap().memory_percent, None);
    // Processors without a load, or a load without processors: no load.
    let told = "online \nloadavg 0.40 0.30 0.20 1/100 7\nMemTotal: 1000 kB\nMemAvailable: 500 kB\n";
    assert_eq!(
        load(told),
        Some(HostLoad {
            cpu: None,
            memory_percent: Some(50),
        })
    );
    let told = "online 0-1\nloadavg \nMemTotal: 1000 kB\nMemAvailable: 500 kB\n";
    assert_eq!(load(told).unwrap().cpu, None);
    // A host that says nothing it knows: no load, and no tag.
    for nothing in ["", "\n", "online \nloadavg \n", "online\nloadavg\n"] {
        assert_eq!(load(nothing), None, "{nothing:?}");
    }
}

#[test]
fn odd_and_hostile_answers_are_unknown_as_a_whole() {
    let long = format!("{WHOLE}{}", "\n".repeat(MAX_LOAD_TOLD));
    let cases: Vec<(&str, String)> = vec![
        ("a line of another kind", format!("{WHOLE}MemFree: 1 kB\n")),
        ("a line twice", format!("{WHOLE}online 0-3\n")),
        ("a total twice", format!("{WHOLE}MemTotal: 16000000 kB\n")),
        ("a carriage return", WHOLE.replace('\n', "\r\n")),
        ("a tab", WHOLE.replace("online 0-3", "online\t0-3")),
        ("an escape", format!("{WHOLE}\u{1b}[2J")),
        ("a zero byte", format!("{WHOLE}\0")),
        ("text that is not ASCII", WHOLE.replace("0-3", "0-３")),
        (
            "an invisible character",
            WHOLE.replace("online", "on\u{200b}line"),
        ),
        ("more than the most", long),
        ("a name in other case", WHOLE.replace("online", "Online")),
        (
            "a name without a value",
            WHOLE.replace("MemTotal:       16000000 kB", "MemTotal:"),
        ),
        (
            "an empty line between",
            WHOLE.replace("\nloadavg", "\n\nloadavg"),
        ),
    ];
    for (what, told) in cases {
        assert_eq!(load(&told), None, "{what}");
    }
    // Not even text.
    assert_eq!(load_in(&[0xff, 0xfe, b'\n']), None);
}

#[test]
fn an_answer_of_exactly_the_most_bytes_is_still_read() {
    let mut told = WHOLE.trim_end_matches('\n').to_owned();
    // Spaces between the name and the number of a memory line are what
    // the kernel pads with; they fill the answer up to its limit.
    let pad = MAX_LOAD_TOLD - told.len();
    told = told.replacen("MemTotal:", &format!("MemTotal:{}", " ".repeat(pad)), 1);
    assert_eq!(told.len(), MAX_LOAD_TOLD);
    assert_eq!(load(&told), load(WHOLE));
    told.push('\n');
    assert_eq!(load(&told), None);
}
