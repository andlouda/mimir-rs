//! Where a program in the box may send (`docs/SPEC.md`, "Die Wache am Ort
//! des Zugriffs"): the judgement the guard asks for, with the address already
//! copied out of the program ([`crate::guard`]).
//!
//! By a list of what is allowed:
//!
//! - **A socket with a name in the file system:** the file is opened as the
//!   program sees it and held, and the connection goes through that very
//!   file. It is allowed where the file is one that was let in ([`Around`]),
//!   or where a process of this box listens there, which the kernel says of
//!   the connection itself once it is made.
//! - **A socket with a name that is no file** (abstract): only where every
//!   socket of that name is held by a process of this box.
//! - **This machine, by any of its addresses:** only to a port on which
//!   nobody listens who is not of this box, and to the name servers the
//!   machine is set up with.
//! - **Everybody at once** (broadcast, multicast): not.
//! - **The network:** as without a box.
//! - **The kernel** (routes, sockets): as without a box; other processes
//!   over that way: not.
//!
//! Whatever cannot be told is not allowed.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags, ResolveFlags};

use crate::sys;
use crate::walls::Plan;

/// Where the system lists the sockets of this machine, and those of the
/// network that are open.
const SOCKETS: &str = "/proc/net/unix";
const LISTENING: [&str; 2] = ["/proc/net/tcp", "/proc/net/tcp6"];
const BOUND: [&str; 2] = ["/proc/net/udp", "/proc/net/udp6"];
/// Where the machine says whom it asks for names.
const NAME_SERVERS: &str = "/etc/resolv.conf";
/// The port names are asked at.
const NAMES: u16 = 53;
/// How deep a directory that was let in is looked through for sockets, and
/// how many entries at most.
const DEPTH: usize = 3;
const MOST_ENTRIES: usize = 4096;
/// How the name begins that says who made a connection.
pub const VOUCHED: &[u8] = b"mimir-box:";
// What the system calls a way (`linux/rtnetlink.h`).
const ASK_ROUTE: u16 = 26;
const A_ROUTE: u16 = 24;
const AN_ERROR: u16 = 2;
const TO_ANOTHER_MACHINE: u8 = 1;
const TO_THIS_MACHINE: u8 = 2;

/// What the guard knows of its box.
pub(crate) struct Around {
    /// The process namespace of the box, as the system names it.
    space: OsString,
    /// What was let in where the rest is hidden, and whether nothing in it
    /// can be made or replaced from inside.
    let_in: Vec<(PathBuf, bool)>,
}

impl Around {
    /// Of the box whose first process runs under this number here.
    pub(crate) fn of(first: u32, plan: &Plan) -> io::Result<Self> {
        let space = std::fs::read_link(format!("/proc/{first}/ns/pid"))?.into_os_string();
        let own = plan.own.iter().map(|own| (&own.path, &own.let_in));
        let hidden = plan.hide.iter().map(|hide| (&hide.path, &hide.let_in));
        let let_in = own
            .chain(hidden)
            .flat_map(|(path, let_in)| {
                let inside = |one: &crate::walls::LetIn| (path.join(&one.name), one.read_only);
                let_in.iter().map(inside)
            })
            .collect();
        Ok(Self { space, let_in })
    }
}

/// What is to be done with a call that names an address.
pub(crate) enum Verdict {
    /// The call is made with the address as it was copied.
    Go,
    /// The call is made through this file, which is the socket the address
    /// named. `let_in`: it is one of those that were let in; otherwise who
    /// listens there has to be of this box.
    Through { file: OwnedFd, let_in: bool },
    /// The call fails with this error.
    No(i32),
}

/// The process a thread belongs to.
pub(crate) fn process_of(thread: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{thread}/status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("Tgid:"))?;
    line.trim().parse().ok().filter(|process| *process != 0)
}

/// Judges an address. `domain` and `kind` are what the system says of the
/// socket; `asker` is the thread that made the call; `connects` is false for
/// a call that sends.
pub(crate) fn judge(
    domain: i32,
    kind: i32,
    address: &[u8],
    asker: u32,
    connects: bool,
    around: &Around,
) -> Verdict {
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
            [0, name @ ..] => no_file(name, around),
            named => {
                let until = named.iter().position(|byte| *byte == 0);
                let name = &named[..until.unwrap_or(named.len())];
                file(Path::new(OsStr::from_bytes(name)), kind, asker, connects, around)
            }
        },
        libc::AF_UNIX => Verdict::No(libc::EINVAL),
        libc::AF_INET | libc::AF_INET6 => {
            // A socket of the newer kind takes an address of the older one,
            // and a call that sends takes one without a kind for the older.
            let as_older = family == libc::AF_INET || (family == libc::AF_UNSPEC && domain == libc::AF_INET);
            let read = if as_older {
                older(address)
            } else if family == libc::AF_INET6 && domain == libc::AF_INET6 {
                newer(address)
            } else {
                None
            };
            match read {
                Some((to, port, scope)) => machine(to, port, scope, kind, around),
                None => Verdict::No(libc::EAFNOSUPPORT),
            }
        }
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
    Nowhere(i32),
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
            _ => Leads::Nowhere(libc::ENETUNREACH),
        }),
        AN_ERROR => {
            let error = i32::from_ne_bytes(answer.get(16..20)?.try_into().ok()?);
            (error < 0).then(|| Leads::Nowhere(-error))
        }
        _ => None,
    }
}

fn leads(to: IpAddr, scope: u32) -> Option<Leads> {
    if let Some(known) = leads_by_itself(to) {
        return Some(known);
    }
    let mut answer = [0_u8; 4096];
    let length = sys::ask_about_routes(&route_question(to, scope), &mut answer).ok()?;
    route_answer(answer.get(..length)?)
}

/// An address of the network.
fn machine(to: IpAddr, port: u16, scope: u32, kind: i32, around: &Around) -> Verdict {
    match leads(to, scope) {
        Some(Leads::Away) => Verdict::Go,
        Some(Leads::Nowhere(error)) => Verdict::No(error),
        Some(Leads::ToEverybody) | None => Verdict::No(libc::EACCES),
        Some(Leads::Here) => here(to, port, kind, around),
    }
}

/// A port of this machine.
fn here(to: IpAddr, port: u16, kind: i32, around: &Around) -> Verdict {
    if port == NAMES && name_servers().contains(&to) {
        return Verdict::Go;
    }
    let (lists, listens_only) = match kind {
        libc::SOCK_STREAM => (LISTENING, true),
        libc::SOCK_DGRAM => (BOUND, false),
        _ => return Verdict::No(libc::EACCES),
    };
    let mut open = Vec::new();
    for list in lists {
        match std::fs::read_to_string(list) {
            Ok(text) => open.extend(at_port(&text, port, listens_only)),
            // A machine without the newer kind of address has no such list.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Verdict::No(libc::EACCES),
        }
    }
    if open.is_empty() {
        return if listens_only {
            // Nobody listens: what the system would say, without asking it,
            // so that nobody can begin to listen in between.
            Verdict::No(libc::ECONNREFUSED)
        } else {
            Verdict::Go
        };
    }
    all_of_the_box(&open, around)
}

/// The sockets a list of the system has at this port, by their numbers.
/// `None` for a line that names the port and does not read: the caller then
/// has one it cannot find in the box.
pub(crate) fn at_port(list: &str, port: u16, listens_only: bool) -> Vec<Option<u64>> {
    let wanted = format!(":{port:04X}");
    list.lines()
        .skip(1)
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let local = words.get(1)?;
            if !local.ends_with(&wanted) {
                return None;
            }
            // `0A`: it listens.
            if listens_only && words.get(3) != Some(&"0A") {
                return None;
            }
            Some(words.get(9).and_then(|number| number.parse().ok()))
        })
        .collect()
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

/// A name that is no file.
fn no_file(name: &[u8], around: &Around) -> Verdict {
    let Ok(list) = std::fs::read(SOCKETS) else {
        return Verdict::No(libc::EACCES);
    };
    let named = named_so(&list, name);
    if named.is_empty() {
        return Verdict::No(libc::ECONNREFUSED);
    }
    all_of_the_box(&named, around)
}

/// The sockets the list of the system shows under this name that is no file,
/// by their numbers. The list writes `@` for the byte 0, so two names can
/// look the same there: all of them are given. `None` for a line that ends
/// like the name and does not read as a line of the kernel.
pub(crate) fn named_so(list: &[u8], name: &[u8]) -> Vec<Option<u64>> {
    let mut shown = vec![b' ', b'@'];
    shown.extend(name.iter().map(|byte| if *byte == 0 { b'@' } else { *byte }));
    list.split(|byte| *byte == b'\n')
        .filter(|line| line.ends_with(&shown))
        .map(|line| {
            let before = &line[..line.len() - shown.len()];
            let text = std::str::from_utf8(before).ok()?;
            // Number, count, protocol, flags, kind, state, and the socket.
            let words: Vec<&str> = text.split(' ').collect();
            match words.as_slice() {
                [first, _, _, _, _, _, socket] if first.ends_with(':') => socket.parse().ok(),
                _ => None,
            }
        })
        .collect()
}

/// Allowed where every one of these sockets is held by a process of the box.
fn all_of_the_box(sockets: &[Option<u64>], around: &Around) -> Verdict {
    let Ok(held) = held_in_the_box(around) else {
        return Verdict::No(libc::EACCES);
    };
    let all = sockets
        .iter()
        .all(|socket| socket.is_some_and(|socket| held.contains(&socket)));
    if all {
        Verdict::Go
    } else {
        Verdict::No(libc::EACCES)
    }
}

/// The sockets the processes of the box hold, by their numbers.
fn held_in_the_box(around: &Around) -> io::Result<HashSet<u64>> {
    let mut held = HashSet::new();
    for process in std::fs::read_dir("/proc")? {
        let process = process?.path();
        let is_one = process
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()));
        if !is_one || !is_of_the_box(&process, around) {
            continue;
        }
        // One that has ended holds nothing.
        let Ok(open) = std::fs::read_dir(process.join("fd")) else {
            continue;
        };
        for one in open.flatten() {
            let Ok(what) = std::fs::read_link(one.path()) else {
                continue;
            };
            let number = what
                .to_str()
                .and_then(|what| what.strip_prefix("socket:["))
                .and_then(|what| what.strip_suffix(']'))
                .and_then(|number| number.parse().ok());
            held.extend(number);
        }
    }
    Ok(held)
}

/// Whether the process with this directory in `/proc` is one of the box.
fn is_of_the_box(process: &Path, around: &Around) -> bool {
    std::fs::read_link(process.join("ns/pid")).is_ok_and(|space| space.as_os_str() == around.space)
}

/// A name in the file system.
fn file(name: &Path, kind: i32, asker: u32, connects: bool, around: &Around) -> Verdict {
    let opened = match open_as_seen(name, asker) {
        Ok(opened) => opened,
        Err(error) => return Verdict::No(error.raw_os_error().unwrap_or(libc::EACCES)),
    };
    // Of the file that is held, whatever its name leads to by now.
    let held = format!("/proc/self/fd/{}", opened.as_raw_fd());
    let Ok(about) = std::fs::metadata(held) else {
        return Verdict::No(libc::EACCES);
    };
    if !about.file_type().is_socket() {
        return Verdict::No(libc::ECONNREFUSED);
    }
    let which = (about.dev(), about.ino());
    if let_in_now(around).contains(&which) {
        return Verdict::Through {
            file: opened,
            let_in: true,
        };
    }
    // A socket a program of this box made: only a connection says who
    // listens, so only what makes one.
    let makes_one = connects && matches!(kind, libc::SOCK_STREAM | libc::SOCK_SEQPACKET);
    if makes_one {
        Verdict::Through {
            file: opened,
            let_in: false,
        }
    } else {
        Verdict::No(libc::EACCES)
    }
}

/// Opens a name as the thread that named it sees it, without reading what
/// is there: from its root for a whole name, from where it stands for
/// another. No link of `/proc` that leads into another process is followed,
/// which would lead past every wall.
fn open_as_seen(name: &Path, asker: u32) -> io::Result<OwnedFd> {
    let only_look = OFlags::PATH | OFlags::CLOEXEC;
    let directory = |which: &str| {
        let from = format!("/proc/{asker}/{which}");
        rustix::fs::open(from, only_look | OFlags::DIRECTORY, Mode::empty())
    };
    let opened = match name.strip_prefix("/") {
        Ok(below) if below.as_os_str().is_empty() => directory("root")?,
        Ok(below) => rustix::fs::openat2(
            directory("root")?,
            below,
            only_look,
            Mode::empty(),
            ResolveFlags::IN_ROOT | ResolveFlags::NO_MAGICLINKS,
        )?,
        Err(_) => rustix::fs::openat2(
            directory("cwd")?,
            name,
            only_look,
            Mode::empty(),
            ResolveFlags::NO_MAGICLINKS,
        )?,
    };
    Ok(opened)
}

/// The sockets that are let in, as they are now: a service that was started
/// again has a new file under its name.
fn let_in_now(around: &Around) -> HashSet<(u64, u64)> {
    let mut sockets = HashSet::new();
    let mut left = MOST_ENTRIES;
    for (path, closed) in &around.let_in {
        look_for_sockets(path, *closed, DEPTH, &mut left, &mut sockets);
    }
    sockets
}

/// A socket under this name counts. A directory is looked through only where
/// nothing in it can be made from inside the box: whatever lies in one a
/// program can write into may be its own, or another name of a socket of
/// outside.
fn look_for_sockets(
    path: &Path,
    closed: bool,
    deeper: usize,
    left: &mut usize,
    sockets: &mut HashSet<(u64, u64)>,
) {
    let Ok(about) = std::fs::symlink_metadata(path) else {
        return;
    };
    if about.file_type().is_socket() {
        sockets.insert((about.dev(), about.ino()));
    } else if about.is_dir() && closed && deeper > 0 {
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            if *left == 0 {
                return;
            }
            *left -= 1;
            look_for_sockets(&entry.path(), closed, deeper - 1, left, sockets);
        }
    }
}

/// The address that leads to exactly the file that is held open.
pub(crate) fn address_through(file: &OwnedFd) -> Vec<u8> {
    let mut address = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
    address.extend(format!("/proc/self/fd/{}", file.as_raw_fd()).bytes());
    address.push(0);
    address
}

/// The name a socket gets that the outer process connects for a process of
/// its box: a name that is no file, which says who the outer process is, for
/// which process it connects, and a number that makes the name its own. Read
/// by whoever takes the connection (`mimir_core::lineage`).
pub fn vouching_name(outer: u32, process: u32, which: u64) -> Vec<u8> {
    let mut address = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
    address.push(0);
    address.extend(VOUCHED);
    address.extend(format!("{outer}:{process}:{which}").bytes());
    address
}

/// What such a name says: the outer process and the process it connected
/// for. `None` for every other name.
pub fn vouched_by(name: &[u8]) -> Option<(u32, u32)> {
    let said = std::str::from_utf8(name.strip_prefix(VOUCHED)?).ok()?;
    let mut numbers = said.split(':');
    let outer = numbers.next()?.parse().ok()?;
    let process = numbers.next()?.parse().ok()?;
    numbers.next()?.parse::<u64>().ok()?;
    numbers.next().is_none().then_some((outer, process))
}

/// Whether who listens where this socket is connected is a process of the
/// box that still runs: the kernel hands out a handle on the process that
/// began to listen, which stays that process whatever happens to its number.
/// A kernel without that (before 6.5), or a process that is gone, says no.
pub(crate) fn listener_is_of_the_box(socket: BorrowedFd<'_>, around: &Around) -> bool {
    let Ok(handle) = sys::listener_of(socket) else {
        return false;
    };
    let about = format!("/proc/self/fdinfo/{}", handle.as_raw_fd());
    let Ok(about) = std::fs::read_to_string(about) else {
        return false;
    };
    let number = about
        .lines()
        .find_map(|line| line.strip_prefix("Pid:"))
        .and_then(|number| number.trim().parse::<u32>().ok())
        .filter(|number| *number != 0);
    let Some(number) = number else {
        return false;
    };
    // Asked last: the number named this process all the while.
    is_of_the_box(&Path::new("/proc").join(number.to_string()), around) && sys::reach(handle.as_fd(), 0)
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
