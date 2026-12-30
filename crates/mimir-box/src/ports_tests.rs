//! What the kernel says of a port, in both ways it is asked. Nothing here
//! makes a box.

use std::net::{TcpListener, TcpStream};
use std::os::fd::AsFd;

use super::*;
use crate::members::number_of_socket;

/// Fails if a listener at a port is missed in either list, or a socket that
/// only has the port as its own end of a connection counts as one.
#[test]
fn the_sockets_at_a_port_are_read_from_the_lists_of_the_system() {
    let head = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
    let listens = "  12: 0100007F:DBA9 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4529356 1 0000000004d751b4 100 0 0 10 0\n";
    let connected = "  13: 0100007F:DBA9 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 77 1 0000000004d751b4 100 0 0 10 0\n";
    let list = [head, listens, connected].concat();
    assert_eq!(at_port(&list, 0xDBA9, true), vec![Some(4_529_356)]);
    assert_eq!(
        at_port(&list, 0xDBA9, false),
        vec![Some(4_529_356), Some(77)]
    );
    assert!(at_port(&list, 0xDBAA, true).is_empty());
    let cut = [head, "  12: 0100007F:DBA9 00000000:0000 0A\n"].concat();
    assert_eq!(at_port(&cut, 0xDBA9, true), vec![None]);
}

/// One socket as the kernel tells it, or another message of this kind.
fn message(kind: u16, flags: u16, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(16 + body.len()).expect("short");
    [
        &length.to_ne_bytes()[..],
        &kind.to_ne_bytes(),
        &flags.to_ne_bytes(),
        &[0; 8],
        body,
    ]
    .concat()
}

fn a_socket(port: u16, number: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 72];
    body[4..6].copy_from_slice(&port.to_be_bytes());
    body[68..72].copy_from_slice(&number.to_ne_bytes());
    message(20, 2, &body)
}

/// Fails if a socket in the answer of the kernel is missed or read from the
/// wrong place, or if an answer that is cut, was disturbed or says an error
/// counts as one that names nobody.
#[test]
fn the_answer_of_the_kernel_is_read_whole_or_not_at_all() {
    let over = message(3, 2, &0_i32.to_ne_bytes());
    let whole = [
        a_socket(80, 11),
        a_socket(81, 12),
        a_socket(80, 0),
        over.clone(),
    ]
    .concat();
    let mut found = Vec::new();
    assert_eq!(read(&whole, 80, &mut found), Some(true));
    assert_eq!(found, [Some(11), None]);
    assert_eq!(read(&a_socket(80, 11), 80, &mut Vec::new()), Some(false));
    let failed = (-libc::ENOENT).to_ne_bytes();
    for unread in [
        a_socket(80, 11)[..40].to_vec(),
        message(20, 2, &[0; 71]),
        message(20, 2 | WAS_DISTURBED, &[0; 72]),
        message(2, 0, &failed),
        message(3, 2, &failed),
        message(7, 0, &[]),
        vec![0; 16],
        vec![0; 3],
    ] {
        assert_eq!(read(&unread, 80, &mut Vec::new()), None, "{unread:?}");
    }
    let asked = question(libc::AF_INET as u8, 0x1234);
    assert_eq!(asked.len(), 72);
    assert_eq!(
        (asked[16], asked[17]),
        (libc::AF_INET as u8, libc::IPPROTO_TCP as u8)
    );
    assert_eq!(&asked[24..26], &[0x12, 0x34]);
}

/// Fails if the two ways to ask do not name the same listener, or if an end
/// of a connection at the port counts as one.
#[test]
fn a_listener_is_named_by_the_kernel_as_by_its_lists() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let at = listener.local_addr().expect("an address");
    let _connected = TcpStream::connect(at).expect("connected");
    let expected = vec![number_of_socket(listener.as_fd())];
    assert_eq!(listening_at(at.port()).expect("an answer"), expected);
    let listed = in_the_lists(LISTENING, at.port(), true).expect("the lists");
    assert_eq!(listed, expected);
    match told_by_the_kernel(at.port()) {
        Some(told) => assert_eq!(told, expected),
        None => eprintln!("SKIP: this kernel does not answer for one port; the lists are read"),
    }
    drop(listener);
    assert_eq!(listening_at(at.port()).expect("an answer"), Vec::new());
}
