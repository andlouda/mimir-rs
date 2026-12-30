//! What the guard reads before it judges: the lists of the system and the
//! addresses a call names. Nothing here makes a box.

use super::*;

/// The line the system writes for a socket with a name that is no file.
fn line(socket: u64, shown: &str) -> String {
    format!("0000000040bf21d5: 00000002 00000000 00010000 0001 01 {socket} {shown}\n")
}

/// Fails if a socket of that name is missed, if one whose name only looks
/// the same in the list is left out, or if a line a program wrote into the
/// list through a name of its own is taken for a socket.
#[test]
fn every_socket_shown_under_a_name_is_found_and_nothing_else_is() {
    let list = [
        "Num       RefCount Protocol Flags    Type St Inode Path\n".to_owned(),
        line(11, "@x11"),
        line(12, "/run/user/1000/bus"),
        line(13, "@a@b"),
        line(14, "@other"),
    ]
    .concat();
    assert_eq!(named_so(list.as_bytes(), b"x11"), vec![Some(11)]);
    // The byte 0 and the sign `@` look the same in the list.
    assert_eq!(named_so(list.as_bytes(), b"a\0b"), vec![Some(13)]);
    assert_eq!(named_so(list.as_bytes(), b"a@b"), vec![Some(13)]);
    assert!(named_so(list.as_bytes(), b"nobody").is_empty());
    // A name with a line break in it ends like the name asked for: the line
    // does not read as one of the kernel, and counts as a socket nobody
    // knows.
    let forged = [list.clone(), line(15, "@p\n9 @x11")].concat();
    assert_eq!(named_so(forged.as_bytes(), b"x11"), vec![Some(11), None]);
}

/// Finding L5. Fails if an end of a connection under the name counts as a
/// socket that can be reached there: a connection that waits to be taken has
/// the number 0, and the own listener was refused for it.
#[test]
fn only_a_socket_that_can_be_reached_counts() {
    let waits = "0000000040bf21d5: 00000002 00000000 00000000 0001 02     0 @x11\n";
    let taken = "0000000040bf21d5: 00000003 00000000 00000000 0001 03    77 @x11\n";
    let messages = "0000000040bf21d5: 00000002 00000000 00000000 0002 01   9 @x11\n";
    let list = [waits, taken, &line(11, "@x11")].concat();
    assert_eq!(named_so(list.as_bytes(), b"x11"), vec![Some(11)]);
    assert!(named_so([waits, taken].concat().as_bytes(), b"x11").is_empty());
    assert_eq!(named_so(messages.as_bytes(), b"x11"), vec![Some(9)]);
    let unread = "0000000040bf21d5: 2 0 zz 0001 01 9 @x11\n";
    assert_eq!(named_so(unread.as_bytes(), b"x11"), vec![None]);
}

/// Fails if an address that reaches this machine is taken for one of the
/// network, or the other way round, before the system is asked.
#[test]
fn what_an_address_says_of_itself_is_read_before_the_system_is_asked() {
    let of = |text: &str| leads_by_itself(text.parse().expect("an address"));
    for here in ["127.0.0.1", "127.8.9.10", "0.0.0.0", "::1", "::"] {
        assert_eq!(of(here), Some(Leads::Here), "{here}");
    }
    for all in ["224.0.0.251", "255.255.255.255", "ff02::fb"] {
        assert_eq!(of(all), Some(Leads::ToEverybody), "{all}");
    }
    for asked in ["192.168.1.5", "8.8.8.8", "2001:db8::1", "fe80::1"] {
        assert_eq!(of(asked), None, "{asked}");
    }
    // An address of the older kind in the dress of the newer one.
    let dressed = [
        &[10_u8, 0][..],
        &[0, 80],
        &[0; 4],
        &[0; 10],
        &[0xff, 0xff, 127, 0, 0, 1],
        &[0; 4],
    ]
    .concat();
    let (to, port, _) = newer(&dressed).expect("reads");
    assert_eq!((leads_by_itself(to), port), (Some(Leads::Here), 80));
}

/// Fails if the question about a route is not what the kernel reads, or its
/// answer is read wrongly: a way to this machine would count as one away.
#[test]
fn the_question_about_a_route_and_its_answer() {
    let question = route_question("192.168.1.5".parse().expect("an address"), 0);
    assert_eq!(question.len(), 16 + 12 + 8);
    assert_eq!(
        u32::from_ne_bytes(question[..4].try_into().expect("four")),
        36
    );
    assert_eq!(
        u16::from_ne_bytes(question[4..6].try_into().expect("two")),
        26
    );
    assert_eq!((question[16], question[17]), (libc::AF_INET as u8, 32));
    assert_eq!(&question[32..], &[192, 168, 1, 5]);
    let newer = route_question("fe80::1".parse().expect("an address"), 3);
    assert_eq!(newer.len(), 16 + 12 + 20 + 8);
    assert_eq!(newer[17], 128);
    let answer = |kind: u16, at_23: u8| {
        let mut answer = vec![0_u8; 28];
        answer[4..6].copy_from_slice(&kind.to_ne_bytes());
        answer[23] = at_23;
        answer
    };
    assert_eq!(route_answer(&answer(24, 1)), Some(Leads::Away));
    assert_eq!(route_answer(&answer(24, 2)), Some(Leads::Here));
    assert_eq!(route_answer(&answer(24, 3)), Some(Leads::ToEverybody));
    assert_eq!(
        route_answer(&answer(24, 7)),
        Some(Leads::Nowhere(libc::ENETUNREACH))
    );
    let mut refused = answer(2, 0);
    refused[16..20].copy_from_slice(&(-libc::EHOSTUNREACH).to_ne_bytes());
    assert_eq!(
        route_answer(&refused),
        Some(Leads::Nowhere(libc::EHOSTUNREACH))
    );
    assert_eq!(route_answer(&answer(3, 1)), None);
    assert_eq!(route_answer(&[0; 8]), None);
}

/// Fails if the name servers of the machine are not read, or a word that is
/// no address is taken for one.
#[test]
fn the_name_servers_of_the_machine() {
    let text = "# made by somebody\nnameserver 127.0.0.53\noptions edns0\nnameserver fe80::1%eth0\nnameserver nobody\nsearch lan\n";
    let read: Vec<String> = name_servers_in(text)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(read, ["127.0.0.53", "fe80::1"]);
}

/// Fails if a name that says who made a connection is read from a name that
/// is not exactly one, if one that only begins so passes for a name of nobody
/// (then its peer would speak for itself), or if it is not written as it is
/// read.
#[test]
fn the_name_that_says_who_connected() {
    let name = vouching_name(4711, 815, 3);
    let kind = (libc::AF_UNIX as u16).to_ne_bytes();
    assert_eq!(&name[..3], &[kind[0], kind[1], 0]);
    let said = Vouched::For {
        outer: 4711,
        process: 815,
    };
    assert_eq!(vouched_by(&name[3..]), said);
    assert_eq!(&name[3..], b"mimir-box:4711:815:0000000000000003");
    for unread in [
        &b"mimir-box:"[..],
        b"mimir-box:4711:815",
        b"mimir-box:4711:815:3",
        b"mimir-box:4711:815:0000000000000003:9",
        b"mimir-box:a:815:0000000000000003",
        b"mimir-box:0:815:0000000000000003",
        b"mimir-box:4711:0:0000000000000003",
        b"mimir-box:4711:815:000000000000000x",
        b"mimir-box:\xff",
    ] {
        assert_eq!(vouched_by(unread), Vouched::Unread);
    }
    for other in [&b""[..], b"x:1:2:3", b"mimir-bo", b" mimir-box:1:2:3"] {
        assert_eq!(vouched_by(other), Vouched::Nothing);
    }
}

/// Finding M3. Fails if a socket for single messages may be connected to a
/// port of this machine, whoever is there; if a message to nobody is told as
/// an error; or if a connection to a port of the box may stay on its way.
#[test]
fn what_is_said_of_a_port_of_this_machine() {
    let said = |nobody, messages, connects, is_ours: bool| match of_a_port(
        nobody,
        messages,
        connects,
        || is_ours.then(Vec::new),
    ) {
        Verdict::Go => "go",
        Verdict::Here(_) => "here",
        Verdict::Lost => "lost",
        Verdict::No(libc::ECONNREFUSED) => "nobody",
        Verdict::No(libc::EACCES) => "no",
        _ => "another",
    };
    for is_ours in [true, false] {
        assert_eq!(said(true, true, true, is_ours), "nobody");
        assert_eq!(said(false, true, true, is_ours), "no");
        assert_eq!(said(true, true, false, is_ours), "lost");
        assert_eq!(said(true, false, true, is_ours), "nobody");
    }
    assert_eq!(said(false, true, false, true), "go");
    assert_eq!(said(false, true, false, false), "no");
    assert_eq!(said(false, false, true, true), "here");
    assert_eq!(said(false, false, true, false), "no");
}

/// Finding M6. Fails if a socket of another network is held against the
/// lists of this machine: a sandbox in the box could not reach its own
/// loopback; or if one of which nobody can say it counts as such a one.
#[test]
fn a_network_the_box_made_is_its_own() {
    let me = std::process::id();
    let mut around = Around::of(me, Laid::default(), Vec::new()).expect("around");
    let socket = sys::new_socket(libc::AF_INET, libc::SOCK_DGRAM).expect("a socket");
    let mut about = About::of(socket.as_fd()).expect("about it");
    assert_eq!(
        (about.domain, about.kind),
        (libc::AF_INET, libc::SOCK_DGRAM)
    );
    assert!(!about.is_elsewhere(&around));
    // A port at which nobody is, by a connection of this kind.
    let to = [
        &[2_u8, 0][..],
        &9_u16.to_be_bytes(),
        &[127, 0, 0, 1],
        &[0; 8],
    ]
    .concat();
    let refused = |verdict| matches!(verdict, Verdict::No(_));
    assert!(refused(judge(&about, &to, me, true, &around)));
    let ours = about.network;
    about.network = ours.map(|network| network.wrapping_add(1));
    if ours.is_some() {
        assert!(matches!(judge(&about, &to, me, true, &around), Verdict::Go));
    }
    about.network = None;
    assert!(refused(judge(&about, &to, me, true, &around)));
    about.network = ours;
    around.network = None;
    assert!(refused(judge(&about, &to, me, true, &around)));
}

/// Finding M3. Fails if two boxes, or a box and the machine, share a name that
/// is no file; if a program that hands on the name the system told it does not
/// find its socket; or if a name can say who made a connection, which is the
/// outer process's to say.
#[test]
fn a_name_that_is_no_file_is_one_of_this_box() {
    let (one, another) = (Names::new().expect("a name"), Names::new().expect("a name"));
    let address = one.inside(b"service").expect("fits");
    assert_eq!(
        &address[..3],
        &[&(libc::AF_UNIX as u16).to_ne_bytes()[..], &[0]].concat()
    );
    assert!(address.ends_with(b":service") && address.len() == 3 + 17 + 7);
    assert_ne!(another.inside(b"service").expect("fits"), address);
    assert_eq!(one.inside(&address[3..]), Some(address.clone()));
    assert_ne!(another.inside(&address[3..]), Some(address));
    let forged = vouching_name(4711, 815, 3);
    let named = one.inside(&forged[3..]).expect("fits");
    assert_eq!(vouched_by(&named[3..]), Vouched::Nothing);
    assert!(one.inside(&[b'x'; 90]).is_some());
    assert_eq!(one.inside(&[b'x'; 91]), None);
}

fn port_of(port: u16, family: i32) -> Vec<u8> {
    let kind = u16::try_from(family).expect("a kind").to_ne_bytes();
    [&kind[..], &port.to_be_bytes(), &[0; 24]].concat()
}

/// Finding M3. Fails if a program in a box gets a port at which somebody
/// outside listens or takes messages, at another address of the machine too;
/// if it does not get one that is free or its own; or if a name in the file
/// system is given without a look at where the program stands.
#[test]
fn where_a_program_may_listen() {
    use std::net::{TcpListener, UdpSocket};
    let me = std::process::id();
    let around = Around::of(me, Laid::default(), Vec::new()).expect("around");
    let outside = Around {
        members: Members::nobody(),
        ..Around::of(me, Laid::default(), Vec::new()).expect("around")
    };
    let about = |domain, kind| {
        let socket = sys::new_socket(domain, kind).expect("a socket");
        About::of(socket.as_fd()).expect("about it")
    };
    let listens = TcpListener::bind("127.0.0.1:0").expect("bound");
    let taken = listens.local_addr().expect("an address").port();
    let hears = UdpSocket::bind("127.0.0.1:0").expect("bound");
    let heard_at = hears.local_addr().expect("an address").port();
    for (kind, port) in [(libc::SOCK_STREAM, taken), (libc::SOCK_DGRAM, heard_at)] {
        for domain in [libc::AF_INET, libc::AF_INET6] {
            let Ok(socket) = sys::new_socket(domain, kind) else {
                // A machine without the newer kind of address.
                continue;
            };
            let about = About::of(socket.as_fd()).expect("about it");
            let at = |port, around| place(&about, &port_of(port, domain), around);
            assert!(matches!(at(port, &outside), Place::No(libc::EADDRINUSE)));
            assert!(matches!(at(port, &around), Place::At(_)));
            assert!(matches!(at(0, &outside), Place::At(_)));
        }
    }
    let unix = about(libc::AF_UNIX, libc::SOCK_STREAM);
    let named = |rest: &[u8]| {
        let address = [&(libc::AF_UNIX as u16).to_ne_bytes()[..], rest].concat();
        place(&unix, &address, &around)
    };
    assert!(matches!(named(b"/tmp/x\0"), Place::File));
    assert!(matches!(named(b"x"), Place::File));
    assert!(matches!(named(b""), Place::At(at) if at.len() == 2));
    let inside = around.names.inside(b"x");
    assert!(matches!(named(b"\0x"), Place::At(at) if Some(&at) == inside.as_ref()));
    assert!(matches!(named(&[0; 100]), Place::No(libc::EINVAL)));
}

/// Fails if a name of this box is not found by the name the program knows, or
/// if one of outside is reached or counts as nobody's.
#[test]
fn a_name_that_is_no_file_leads_to_the_socket_of_the_box() {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener};
    let me = std::process::id();
    let around = Around::of(me, Laid::default(), Vec::new()).expect("around");
    let name = format!("mimir-inside-{me}");
    let inside = around.names.inside(name.as_bytes()).expect("fits");
    let bound = |name: &[u8]| {
        let at = SocketAddr::from_abstract_name(name).expect("a name");
        UnixListener::bind_addr(&at).expect("bound")
    };
    assert!(matches!(
        no_file(name.as_bytes(), &around),
        Verdict::No(libc::ECONNREFUSED)
    ));
    let _plain = bound(name.as_bytes());
    // This test stands in the place of the box: what it holds is the box's.
    assert!(matches!(no_file(name.as_bytes(), &around), Verdict::Go));
    let _own = bound(&inside[3..]);
    assert!(matches!(no_file(name.as_bytes(), &around), Verdict::To(at) if at == inside));
    let outside = Around {
        members: Members::nobody(),
        ..around
    };
    assert!(matches!(
        no_file(name.as_bytes(), &outside),
        Verdict::No(libc::EACCES)
    ));
}
