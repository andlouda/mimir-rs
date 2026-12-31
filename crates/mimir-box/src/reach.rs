//! Where a program in the box may send (`docs/SPEC.md`, "Die Wache am Ort
//! des Zugriffs"): the judgement the guard asks for, with the address already
//! copied out of the program ([`crate::calls`]).
//!
//! By a list of what is allowed:
//!
//! - **A socket with a name in the file system:** by the file, never by the
//!   name ([`crate::files`]).
//! - **A socket with a name that is no file** (abstract): only where every
//!   socket that can be reached under that name is held by a process of this
//!   box. Such a name a program gives a socket is one of this box alone
//!   ([`Names`]).
//! - **This machine, by any of its addresses:** only to a port on which
//!   nobody listens who is not of this box, and to the name servers the
//!   machine is set up with.
//! - **Everybody at once** (broadcast, multicast): not.
//! - **The network:** as without a box.
//! - **The kernel** (routes, sockets): as without a box; other processes
//!   over that way: not.
//! - **A network a program of the box made for itself** (a sandbox in the
//!   box): there is nothing in it but what the box put there ([`About`]).
//!
//! Where a program may **listen** is judged here as well ([`place`]): at no
//! name and at no port that somebody outside is, or could be, expected at by
//! that name.
//!
//! Whatever cannot be told is not allowed.

use std::ffi::OsStr;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;

use crate::files::Files;
use crate::hand::Hand;
use crate::members::{number_of_socket, Members};
use crate::plan::{Laid, Named};
use crate::ports::{self, AtPort};
use crate::sys;

/// Where the system lists the sockets of this machine.
const SOCKETS: &str = "/proc/net/unix";
/// What this list says of a socket at which somebody listens
/// (`__SO_ACCEPTCON`), and of one that takes single messages (`SOCK_DGRAM`).
const LISTENS: u64 = 0x1_0000;
const TAKES_MESSAGES: u64 = 2;
/// Where the machine says whom it asks for names.
const NAME_SERVERS: &str = "/etc/resolv.conf";
/// How long the address of a socket of this machine can be
/// (`struct sockaddr_un`).
const LONGEST_NAME: usize = 110;
/// The port names are asked at.
const NAMES: u16 = 53;
/// How the name begins that says who made a connection.
const VOUCHED: &[u8] = b"mimir-box:";
// What the system calls a way (`linux/rtnetlink.h`).
const ASK_ROUTE: u16 = 26;
const A_ROUTE: u16 = 24;
const AN_ERROR: u16 = 2;
const TO_ANOTHER_MACHINE: u8 = 1;
const TO_THIS_MACHINE: u8 = 2;

/// What the guard knows of its box.
pub(crate) struct Around {
    members: Members,
    files: Files,
    names: Names,
    /// The network of the machine, in which the outer process stands.
    network: Option<u64>,
    /// Who sends for the box what has to say who sent it; nobody until the
    /// box has one (`crate::hand`).
    pub(crate) hand: Hand,
}

impl Around {
    /// Of the box whose first process runs under this number here, before it
    /// has started anything.
    pub(crate) fn of(first: u32, laid: Laid, by_name: Vec<Named>) -> io::Result<Self> {
        let own = sys::new_socket(libc::AF_UNIX, libc::SOCK_STREAM)?;
        Ok(Self {
            members: Members::of(first)?,
            files: Files::of(first, laid, by_name)?,
            names: Names::new()?,
            network: sys::network_of(own.as_fd()).ok(),
            hand: Hand::nobody(),
        })
    }
}

impl Around {
    /// Whether a process of the box has this socket open.
    pub(crate) fn is_held(&self, socket: BorrowedFd<'_>) -> bool {
        number_of_socket(socket).is_some_and(|number| self.members.take(number).is_some())
    }
}

/// The names of this box that are no files (finding M3). The kernel has one
/// row of such names for the whole machine, and whoever takes one first has
/// it: a program in a box could sit where a service outside is expected. So
/// what a program names `x` gets a beginning no other box has and nobody
/// guesses, both when it is given and when it is looked for. A program that
/// asks for the name of its socket sees it with that beginning.
pub(crate) struct Names(Vec<u8>);

impl Names {
    fn new() -> io::Result<Self> {
        let mut secret = [0_u8; 8];
        let filled = rustix::rand::getrandom(&mut secret, rustix::rand::GetRandomFlags::empty())?;
        if filled != secret.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let beginning = format!("{:016x}:", u64::from_ne_bytes(secret));
        Ok(Self(beginning.into_bytes()))
    }

    /// The address of this name in the box: one that has the beginning
    /// already (a program hands on what `getsockname` said) stays. `None`
    /// where it is too long with it.
    pub(crate) fn inside(&self, name: &[u8]) -> Option<Vec<u8>> {
        let mut address = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
        address.push(0);
        if !name.starts_with(&self.0) {
            address.extend(&self.0);
        }
        address.extend(name);
        (address.len() <= LONGEST_NAME).then_some(address)
    }
}

/// What the system says of the socket a call is made with. A socket keeps
/// its kinds and its network for good.
#[derive(Debug, Clone, Copy)]
pub(crate) struct About {
    pub(crate) domain: i32,
    pub(crate) kind: i32,
    protocol: i32,
    /// The network namespace it was made in. Where it is another than the
    /// machine's, a program of the box made that namespace: to enter one of
    /// somebody else's takes rights over it that nothing in a box has. Its
    /// loopback and its names that are no files are its own, and the way out
    /// of it leads through a program of the box, which is asked about like
    /// every other.
    network: Option<u64>,
}

impl About {
    pub(crate) fn of(socket: BorrowedFd<'_>) -> io::Result<Self> {
        let number = |which| sys::number_of(socket, libc::SOL_SOCKET, which);
        Ok(Self {
            domain: number(libc::SO_DOMAIN)?,
            kind: number(libc::SO_TYPE)?,
            protocol: number(libc::SO_PROTOCOL)?,
            network: sys::network_of(socket).ok(),
        })
    }

    /// Whether it is one for the echo of `ping`: the kernel answers, and there
    /// are no ports.
    fn is_an_echo(&self) -> bool {
        matches!(self.protocol, libc::IPPROTO_ICMP | libc::IPPROTO_ICMPV6)
    }

    /// Whether it belongs to a network the box made. Where nobody can say,
    /// it belongs to the machine's.
    fn is_elsewhere(&self, around: &Around) -> bool {
        matches!((self.network, around.network), (Some(its), Some(ours)) if its != ours)
    }
}

/// What is to be done with a call that names an address.
pub(crate) enum Verdict {
    /// The call is made with the address as it was copied.
    Go,
    /// The call is made with this address.
    To(Vec<u8>),
    /// The first again, to a port of this machine at which this box listens
    /// now. These are the sockets that do, held: while they are, nobody else
    /// gets their place, and a connection that is still on its way arrives
    /// at them or nowhere.
    Here(Vec<OwnedFd>),
    /// Nobody is there to take the message: it is lost, and the program is
    /// told that it went, as the system tells it.
    Lost,
    /// The call is made through this file, which is the socket the address
    /// named. `let_in`: it is one of those that were let in, and whoever
    /// takes the connection is told who made it.
    Through { file: Arc<OwnedFd>, let_in: bool },
    /// It cannot be told now; a moment later it may.
    Later,
    /// The call fails with this error.
    No(i32),
}

/// The process a thread belongs to.
pub(crate) fn process_of(thread: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{thread}/status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("Tgid:"))?;
    line.trim().parse().ok().filter(|process| *process != 0)
}

/// Judges an address. `asker` is the thread that made the call; `connects`
/// is false for a call that sends.
pub(crate) fn judge(
    about: &About,
    address: &[u8],
    asker: u32,
    connects: bool,
    around: &Around,
) -> Verdict {
    let domain = about.domain;
    let Some(family) = address.get(..2) else {
        return Verdict::No(libc::EINVAL);
    };
    let family = i32::from(u16::from_ne_bytes([family[0], family[1]]));
    if family == libc::AF_UNSPEC && connects {
        // Names nothing: it takes a connection away.
        return Verdict::Go;
    }
    match domain {
        libc::AF_UNIX if family == libc::AF_UNIX => match &address[2..] {
            [] => Verdict::No(libc::EINVAL),
            [0, ..] if about.is_elsewhere(around) => Verdict::Go,
            [0, name @ ..] => no_file(name, around),
            named => {
                let until = named.iter().position(|byte| *byte == 0);
                let name = &named[..until.unwrap_or(named.len())];
                let name = Path::new(OsStr::from_bytes(name));
                let (files, members) = (&around.files, &around.members);
                files.judge(name, about.kind, asker, connects, members)
            }
        },
        libc::AF_UNIX => Verdict::No(libc::EINVAL),
        libc::AF_INET | libc::AF_INET6 => match of_the_network(domain, family, address) {
            Some(_) if about.is_elsewhere(around) => Verdict::Go,
            Some((to, port, scope)) => machine(to, port, scope, about, connects, around),
            None => Verdict::No(libc::EAFNOSUPPORT),
        },
        libc::AF_NETLINK if family == libc::AF_NETLINK => {
            // The kernel has the number 0; every other is a process.
            match address.get(4..8) {
                Some([0, 0, 0, 0]) => Verdict::Go,
                _ => Verdict::No(libc::EPERM),
            }
        }
        _ => Verdict::No(libc::EACCES),
    }
}

/// Where a program may give its socket a name or a port.
pub(crate) enum Place {
    /// With this address.
    At(Vec<u8>),
    /// At a name in the file system, as the program sees it: it makes a new
    /// file there or fails, and takes the place of nothing.
    File,
    /// The call fails with this error.
    No(i32),
}

/// Judges the address of a call that gives a socket its name (finding M3).
///
/// A name that is no file becomes one of the box. A **port** can be had: a
/// server for the browser is what panes are for, and whoever is outside can
/// reach it. But not one at which somebody outside is already, at whatever
/// address: the system would give out `[::1]:3000` beside `127.0.0.1:3000`,
/// and `localhost` would lead to the box.
pub(crate) fn place(about: &About, address: &[u8], around: &Around) -> Place {
    let Some(family) = address.get(..2) else {
        return Place::No(libc::EINVAL);
    };
    let family = i32::from(u16::from_ne_bytes([family[0], family[1]]));
    let as_it_is = || Place::At(address.to_vec());
    match about.domain {
        libc::AF_UNIX if family == libc::AF_UNIX => match &address[2..] {
            // The kernel picks a name nobody has.
            [] => as_it_is(),
            [0, ..] if about.is_elsewhere(around) => as_it_is(),
            [0, name @ ..] => around
                .names
                .inside(name)
                .map_or(Place::No(libc::EINVAL), Place::At),
            _ => Place::File,
        },
        libc::AF_INET | libc::AF_INET6 => {
            let Some((_, port, _)) = of_the_network(about.domain, family, address) else {
                return Place::No(libc::EAFNOSUPPORT);
            };
            if port == 0 || about.is_elsewhere(around) || about.is_an_echo() {
                return as_it_is();
            }
            let there = if about.kind == libc::SOCK_DGRAM {
                ports::bound_at(port)
            } else {
                ports::listening_at(port)
            };
            match there {
                Ok(there) if held(&there, around).is_some() => as_it_is(),
                Ok(_) => Place::No(libc::EADDRINUSE),
                Err(_) => Place::No(libc::EACCES),
            }
        }
        // The number of a socket that speaks with the kernel.
        libc::AF_NETLINK => as_it_is(),
        _ => Place::No(libc::EACCES),
    }
}

/// Whether a socket name in these bytes names a file: judged by opening it.
pub(crate) fn names_a_file(about: &About, address: &[u8]) -> bool {
    about.domain == libc::AF_UNIX && address.get(2).is_some_and(|first| *first != 0)
}

/// Reads an address for a socket of the network. A socket of the newer kind
/// takes an address of the older one, and one of the older kind takes an
/// address without a kind for one.
fn of_the_network(domain: i32, family: i32, address: &[u8]) -> Option<(IpAddr, u16, u32)> {
    let is_older =
        family == libc::AF_INET || (family == libc::AF_UNSPEC && domain == libc::AF_INET);
    if is_older {
        older(address)
    } else if family == libc::AF_INET6 && domain == libc::AF_INET6 {
        newer(address)
    } else {
        None
    }
}

/// An address of the older kind: four bytes and a port.
fn older(address: &[u8]) -> Option<(IpAddr, u16, u32)> {
    let port = u16::from_be_bytes(address.get(2..4)?.try_into().ok()?);
    let to: [u8; 4] = address.get(4..8)?.try_into().ok()?;
    Some((IpAddr::V4(Ipv4Addr::from(to)), port, 0))
}

/// An address of the newer kind: sixteen bytes, a port, and the interface
/// where the address is one of a single line.
fn newer(address: &[u8]) -> Option<(IpAddr, u16, u32)> {
    let port = u16::from_be_bytes(address.get(2..4)?.try_into().ok()?);
    let to: [u8; 16] = address.get(8..24)?.try_into().ok()?;
    let scope = address
        .get(24..28)
        .and_then(|scope| scope.try_into().ok())
        .map_or(0, u32::from_ne_bytes);
    let to = Ipv6Addr::from(to);
    // An address of the older kind written as one of the newer.
    let to = to.to_ipv4_mapped().map_or(IpAddr::V6(to), IpAddr::V4);
    Some((to, port, scope))
}

/// Where an address of the network leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leads {
    Away,
    Here,
    ToEverybody,
    /// Nowhere, with the error the system has for it.
    NoWay(i32),
}

/// What can be said of an address without asking the system.
pub(crate) fn leads_by_itself(to: IpAddr) -> Option<Leads> {
    match to {
        IpAddr::V4(to) if to.is_loopback() || to.is_unspecified() => Some(Leads::Here),
        IpAddr::V4(to) if to.is_multicast() || to.is_broadcast() => Some(Leads::ToEverybody),
        IpAddr::V6(to) if to.is_loopback() || to.is_unspecified() => Some(Leads::Here),
        IpAddr::V6(to) if to.is_multicast() => Some(Leads::ToEverybody),
        _ => None,
    }
}

/// The question to the system which way an address goes.
pub(crate) fn route_question(to: IpAddr, scope: u32) -> Vec<u8> {
    let (family, bytes): (u8, Vec<u8>) = match to {
        IpAddr::V4(to) => (libc::AF_INET as u8, to.octets().to_vec()),
        IpAddr::V6(to) => (libc::AF_INET6 as u8, to.octets().to_vec()),
    };
    let mut question = Vec::new();
    // The head: length (filled in below), kind, "a question", number, sender.
    question.extend(0_u32.to_ne_bytes());
    question.extend(ASK_ROUTE.to_ne_bytes());
    question.extend(1_u16.to_ne_bytes());
    question.extend(1_u32.to_ne_bytes());
    question.extend(0_u32.to_ne_bytes());
    // The route asked for: the family, how many bits of the address count,
    // and ten bytes that say nothing.
    question.push(family);
    question.push(u8::try_from(bytes.len() * 8).unwrap_or(0));
    question.extend([0_u8; 10]);
    // The address, as "where to" (kind 1).
    question.extend(u16::try_from(4 + bytes.len()).unwrap_or(0).to_ne_bytes());
    question.extend(1_u16.to_ne_bytes());
    question.extend(&bytes);
    if scope != 0 {
        // Over which interface (kind 4).
        question.extend(8_u16.to_ne_bytes());
        question.extend(4_u16.to_ne_bytes());
        question.extend(scope.to_ne_bytes());
    }
    let length = u32::try_from(question.len()).unwrap_or(0).to_ne_bytes();
    question[..4].copy_from_slice(&length);
    question
}

/// What the answer of the system says. `None` where it does not read.
pub(crate) fn route_answer(answer: &[u8]) -> Option<Leads> {
    let kind = u16::from_ne_bytes(answer.get(4..6)?.try_into().ok()?);
    match kind {
        A_ROUTE => Some(match *answer.get(16 + 7)? {
            TO_ANOTHER_MACHINE => Leads::Away,
            TO_THIS_MACHINE => Leads::Here,
            // Broadcast, anycast, multicast.
            3..=5 => Leads::ToEverybody,
            // No way there, by the word of the table: the system says the
            // same to whoever tries.
            _ => Leads::NoWay(libc::ENETUNREACH),
        }),
        AN_ERROR => {
            let error = i32::from_ne_bytes(answer.get(16..20)?.try_into().ok()?);
            (error < 0).then(|| Leads::NoWay(-error))
        }
        _ => None,
    }
}

fn leads(to: IpAddr, scope: u32) -> Option<Leads> {
    if let Some(known) = leads_by_itself(to) {
        return Some(known);
    }
    let socket = sys::ask_the_kernel(libc::NETLINK_ROUTE, &route_question(to, scope)).ok()?;
    let mut answer = [0_u8; 4096];
    let length = sys::hear(socket.as_fd(), &mut answer).ok()?;
    route_answer(answer.get(..length)?)
}

/// An address of the network.
fn machine(
    to: IpAddr,
    port: u16,
    scope: u32,
    about: &About,
    connects: bool,
    around: &Around,
) -> Verdict {
    match leads(to, scope) {
        Some(Leads::Away) => Verdict::Go,
        Some(Leads::NoWay(error)) => Verdict::No(error),
        Some(Leads::ToEverybody) | None => Verdict::No(libc::EACCES),
        Some(Leads::Here) => here(to, port, about, connects, around),
    }
}

/// A port of this machine.
fn here(to: IpAddr, port: u16, about: &About, connects: bool, around: &Around) -> Verdict {
    if port == NAMES && name_servers().contains(&to) {
        return Verdict::Go;
    }
    if about.is_an_echo() {
        return Verdict::Go;
    }
    let takes_messages = match about.kind {
        libc::SOCK_STREAM => false,
        libc::SOCK_DGRAM => true,
        _ => return Verdict::No(libc::EACCES),
    };
    let there = if takes_messages {
        ports::bound_at(port)
    } else {
        ports::listening_at(port)
    };
    let Ok(there) = there else {
        return Verdict::No(libc::EACCES);
    };
    of_a_port(there.is_empty(), takes_messages, connects, || {
        held(&there, around)
    })
}

/// What is said of a port of this machine, by whether nobody is there.
/// `held` gives the sockets there where the box has every one of them open.
///
/// A socket for single messages is never **connected** to this machine
/// (finding M3): it would stay connected to the port, and `write` on it, of
/// which nobody is asked, would reach whoever is there later. Each message
/// with an address of its own is judged by itself.
pub(crate) fn of_a_port(
    nobody: bool,
    takes_messages: bool,
    connects: bool,
    held: impl FnOnce() -> Option<Vec<OwnedFd>>,
) -> Verdict {
    match (nobody, takes_messages && connects) {
        // What the system would say, without asking it, so that nobody can
        // begin to listen in between.
        (true, true) => Verdict::No(libc::ECONNREFUSED),
        (true, false) if takes_messages => Verdict::Lost,
        (true, false) => Verdict::No(libc::ECONNREFUSED),
        (false, true) => Verdict::No(libc::EACCES),
        (false, false) => match held() {
            None => Verdict::No(libc::EACCES),
            Some(_) if takes_messages => Verdict::Go,
            Some(held) => Verdict::Here(held),
        },
    }
}

/// The name servers the machine is set up with.
fn name_servers() -> Vec<IpAddr> {
    let text = std::fs::read_to_string(NAME_SERVERS).unwrap_or_default();
    name_servers_in(&text)
}

pub(crate) fn name_servers_in(text: &str) -> Vec<IpAddr> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("nameserver")).then(|| words.next())?
        })
        // An address of a single line may carry the interface behind `%`.
        .filter_map(|word| word.split('%').next()?.parse().ok())
        .collect()
}

/// A name that is no file: the one of this box, or as it was written where
/// the box has none so called: the kernel names a socket by itself that has
/// asked for no name.
fn no_file(name: &[u8], around: &Around) -> Verdict {
    let Ok(list) = std::fs::read(SOCKETS) else {
        return Verdict::No(libc::EACCES);
    };
    if let Some(address) = around.names.inside(name) {
        let named = named_so(&list, &address[3..]);
        if !named.is_empty() {
            return match held(&named, around) {
                Some(_) => Verdict::To(address),
                None => Verdict::No(libc::EACCES),
            };
        }
    }
    let named = named_so(&list, name);
    if named.is_empty() {
        return Verdict::No(libc::ECONNREFUSED);
    }
    match held(&named, around) {
        Some(_) => Verdict::Go,
        None => Verdict::No(libc::EACCES),
    }
}

/// The sockets the list of the system shows under this name that is no file
/// and that can be reached there, by their numbers. One that neither listens
/// nor takes single messages is an end of a connection: a connection that
/// waits to be taken has the name of its listener and the number 0 (finding
/// L5). The list writes `@` for the byte 0, so two names can look the same
/// there: all of them are given. `None` for a line that ends like the name
/// and does not read as a line of the kernel.
pub(crate) fn named_so(list: &[u8], name: &[u8]) -> Vec<Option<u64>> {
    let mut shown = vec![b' ', b'@'];
    shown.extend(
        name.iter()
            .map(|byte| if *byte == 0 { b'@' } else { *byte }),
    );
    list.split(|byte| *byte == b'\n')
        .filter(|line| line.ends_with(&shown))
        .filter_map(|line| match socket_in(&line[..line.len() - shown.len()]) {
            Some((number, true)) => Some(Some(number)),
            Some((_, false)) => None,
            None => Some(None),
        })
        .collect()
}

/// The number of the socket in what stands before the name of a line, and
/// whether it can be reached by that name.
fn socket_in(before: &[u8]) -> Option<(u64, bool)> {
    let text = std::str::from_utf8(before).ok()?;
    // Number, count, protocol, flags, kind, state, and the socket.
    let words: Vec<&str> = text.split(' ').filter(|word| !word.is_empty()).collect();
    let [first, _, _, flags, kind, _, socket] = words.as_slice() else {
        return None;
    };
    if !first.ends_with(':') {
        return None;
    }
    let number = |word: &str| u64::from_str_radix(word, 16).ok();
    let is_reached = number(flags)? & LISTENS != 0 || number(kind)? == TAKES_MESSAGES;
    Some((socket.parse().ok()?, is_reached))
}

/// These sockets, each taken from a process of the box that has it open.
/// `None` where one of them is nobody's in the box.
fn held(sockets: &AtPort, around: &Around) -> Option<Vec<OwnedFd>> {
    sockets
        .iter()
        .map(|socket| around.members.take((*socket)?))
        .collect()
}

/// The name a socket gets that the outer process connects for a process of
/// its box: a name that is no file, which says who the outer process is, for
/// which process it connects, and a number nobody can guess, so that no other
/// program takes the name first (finding L1). Read by whoever takes the
/// connection (`mimir_core::lineage`).
pub fn vouching_name(outer: u32, process: u32, secret: u64) -> Vec<u8> {
    let mut address = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
    address.push(0);
    address.extend(VOUCHED);
    address.extend(format!("{outer}:{process}:{secret:016x}").bytes());
    address
}

/// What a name that is no file says of who made the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vouched {
    /// It is no name of the outer process of a box.
    Nothing,
    /// It begins like one and does not read as one: nobody can say.
    Unread,
    /// This outer process connected for this process.
    For { outer: u32, process: u32 },
}

/// Reads such a name, without the byte 0 in front.
pub fn vouched_by(name: &[u8]) -> Vouched {
    let Some(said) = name.strip_prefix(VOUCHED) else {
        return Vouched::Nothing;
    };
    let read = || {
        let mut words = std::str::from_utf8(said).ok()?.split(':');
        let number = |word: &str| word.parse::<u32>().ok().filter(|number| *number != 0);
        let outer = number(words.next()?)?;
        let process = number(words.next()?)?;
        let secret = words.next()?;
        let is_secret = secret.len() == 16 && u64::from_str_radix(secret, 16).is_ok();
        (is_secret && words.next().is_none()).then_some(Vouched::For { outer, process })
    };
    read().unwrap_or(Vouched::Unread)
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
