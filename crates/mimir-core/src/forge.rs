//! From a Git remote to an address on the web: the rule behind the tools
//! that open a merge request, a pull request or an issue.
//!
//! Pure text in, text out, no input or output. What a host prints for
//! `git remote get-url origin` is data: it is read here by form and never
//! trusted to be more than that.
//!
//! # What is read
//!
//! ```text
//! https://host/group/project.git        https://user:secret@host:8443/a/b
//! git@host:group/sub/project.git        host:group/project
//! ssh://git@host:2222/group/project
//! ```
//!
//! With or without `.git` and with or without a closing slash. A user and a
//! password in the remote are dropped when it is read: no function here
//! gives them back, and `Remote` has no place for them. The port of an
//! `ssh://` remote is the port of SSH and is dropped as well; the port of an
//! `https://` remote is the port of the web server and stays.
//!
//! Anything else gives nothing: a path on this machine, a remote with a
//! query or a fragment, blanks, control characters, a host in another
//! script than ASCII, a project path with an empty, a `.` or a `..` part.
//!
//! # Which forge
//!
//! `github.com` is GitHub. A host that has the label `gitlab` (as in
//! `gitlab.example.org` or `git.gitlab.corp`) is GitLab. Every other host is
//! unknown: Mimir does not guess how the address of a merge request looks
//! there, and says so.
//!
//! ```text
//! GitLab  https://host/group/project/-/merge_requests/482
//!         https://host/group/project/-/issues/17
//! GitHub  https://github.com/owner/repo/pull/482
//!         https://github.com/owner/repo/issues/17
//! ```
//!
//! A kind the forge does not have (a merge request on GitHub, a pull
//! request on GitLab) is refused. Every address made here passes
//! [`mimir_term::links::is_web_link`], the one rule for what may be opened;
//! if one would not, none is made.

use mimir_proto::control::ReferenceKind;
use mimir_term::links::is_web_link;

/// The longest remote that is read, in bytes. A host that prints more is
/// not telling a remote.
pub const MAX_REMOTE_BYTES: usize = 1024;

/// The most parts a project path has.
const MAX_PARTS: usize = 16;

/// The largest number of a reference that is taken: nine digits, far more
/// than a project has.
pub const MAX_REFERENCE_NUMBER: u64 = 999_999_999;

/// Where a project is on the web: host and path, nothing of how a remote
/// logged in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// `https` or `http`.
    scheme: &'static str,
    /// The host in lower case, with the port of the web server if the
    /// remote named one.
    host: String,
    /// The project path without a leading or closing slash and without
    /// `.git`: `group/project`, with any number of subgroups.
    path: String,
}

impl Remote {
    /// The host in lower case, with `:port` if the remote named the port of
    /// the web server.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The project path, such as `group/sub/project`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The remote as an address on the web, without a user or a password:
    /// `https://host/group/project`.
    pub fn canonical(&self) -> String {
        format!("{}://{}/{}", self.scheme, self.host, self.path)
    }
}

/// The forges whose addresses Mimir knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    GitHub,
    GitLab,
}

/// Why no address was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceError {
    /// The remote is not one of the forms that are read.
    Unreadable,
    /// The host is neither `github.com` nor has the label `gitlab`.
    UnknownForge,
    /// The forge has no such kind of reference.
    NoSuchKind,
    /// The number is zero or too large, or the address that would result
    /// is not one that may be opened.
    Unusable,
}

/// Reads a remote as `git remote get-url origin` prints it. A line break
/// at its end is no part of it. `None` for anything that is not one of the
/// forms in the description of this module.
pub fn parse_remote(text: &str) -> Option<Remote> {
    if text.len() > MAX_REMOTE_BYTES {
        return None;
    }
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    if text.is_empty()
        || text
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        || !text.is_ascii()
        || text.contains(['\\', '?', '#'])
    {
        return None;
    }
    let (scheme, authority, path) = if let Some(rest) = text.strip_prefix("https://") {
        let (authority, path) = split_authority(rest)?;
        ("https", authority.to_owned(), path)
    } else if let Some(rest) = text.strip_prefix("http://") {
        let (authority, path) = split_authority(rest)?;
        ("http", authority.to_owned(), path)
    } else if let Some(rest) = text.strip_prefix("ssh://") {
        let (authority, path) = split_authority(rest)?;
        // The port of SSH is not the port of the web server.
        ("https", authority_host(authority), path)
    } else if text.contains("://") {
        return None;
    } else {
        // `user@host:path`, as scp writes it. A path on this machine has
        // no colon before its first slash.
        let (before, path) = text.split_once(':')?;
        if before.contains('/') {
            return None;
        }
        let host = before.rsplit_once('@').map_or(before, |(_, host)| host);
        ("https", host.to_owned(), path)
    };
    let host = clean_host(&authority)?;
    let path = project_path(path)?;
    Some(Remote { scheme, host, path })
}

/// The part of a remote after its scheme: the authority and the path
/// behind it. A remote without a path has no project.
fn split_authority(rest: &str) -> Option<(&str, &str)> {
    rest.split_once('/')
}

/// The host of an authority: without the user and the password in front of
/// it and without the port behind it.
fn authority_host(authority: &str) -> String {
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let name = host.split_once(':').map_or(host, |(name, _)| name);
    name.to_owned()
}

/// A host in lower case. Of an authority the user and the password are
/// dropped; a port is kept if it is a number of a port.
fn clean_host(authority: &str) -> Option<String> {
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    if !is_host_name(name) {
        return None;
    }
    let name = name.to_ascii_lowercase();
    match port {
        None => Some(name),
        Some(port) => {
            let fits = !port.is_empty()
                && port.len() <= 5
                && port.bytes().all(|byte| byte.is_ascii_digit())
                && port
                    .parse::<u32>()
                    .is_ok_and(|number| (1..=65535).contains(&number));
            fits.then(|| format!("{name}:{port}"))
        }
    }
}

/// Whether this is a host name in ASCII: labels of letters, digits and
/// hyphens, none empty and none starting or ending with a hyphen.
fn is_host_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// A project path: at least two parts, every part plain. Without a closing
/// slash and without `.git`.
fn project_path(path: &str) -> Option<String> {
    let path = path.strip_prefix('/').unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').collect();
    let plain = |part: &&str| {
        !part.is_empty()
            && *part != "."
            && *part != ".."
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    };
    (parts.len() >= 2 && parts.len() <= MAX_PARTS && parts.iter().all(plain))
        .then(|| path.to_owned())
}

/// Which forge a host is. The port, if there is one, is not part of the
/// name. `None` for every host that is not known.
pub fn forge_of(host: &str) -> Option<Forge> {
    let name = host.split_once(':').map_or(host, |(name, _)| name);
    let name = name.to_ascii_lowercase();
    if name == "github.com" {
        Some(Forge::GitHub)
    } else if name.split('.').any(|label| label == "gitlab") {
        Some(Forge::GitLab)
    } else {
        None
    }
}

/// The address of the merge request, pull request or issue `number` of the
/// project a remote names.
///
/// The address is made from the remote and from nothing the caller hands
/// in but the kind and the number, and it passes
/// [`mimir_term::links::is_web_link`].
pub fn reference_address(
    remote: &str,
    kind: ReferenceKind,
    number: u64,
) -> Result<String, ReferenceError> {
    let remote = parse_remote(remote).ok_or(ReferenceError::Unreadable)?;
    let forge = forge_of(remote.host()).ok_or(ReferenceError::UnknownForge)?;
    let tail = match (forge, kind) {
        (Forge::GitLab, ReferenceKind::MergeRequest) => "-/merge_requests",
        (Forge::GitLab, ReferenceKind::Issue) => "-/issues",
        (Forge::GitHub, ReferenceKind::PullRequest) => "pull",
        (Forge::GitHub, ReferenceKind::Issue) => "issues",
        (Forge::GitLab, ReferenceKind::PullRequest)
        | (Forge::GitHub, ReferenceKind::MergeRequest) => return Err(ReferenceError::NoSuchKind),
    };
    // On GitHub a project is an owner and a repository, no more.
    if forge == Forge::GitHub && remote.path().split('/').count() != 2 {
        return Err(ReferenceError::Unreadable);
    }
    if number == 0 || number > MAX_REFERENCE_NUMBER {
        return Err(ReferenceError::Unusable);
    }
    let address = format!("{}/{tail}/{number}", remote.canonical());
    if is_web_link(&address) {
        Ok(address)
    } else {
        Err(ReferenceError::Unusable)
    }
}

/// Whether an address is, to the byte, one that [`reference_address`] makes
/// from this remote: the page of one merge request, pull request or issue of
/// the project, and nothing after its number. Any other address on the same
/// host holds words of whoever wrote it.
pub fn is_own_address(remote: &str, url: &str) -> bool {
    let number = url
        .rsplit_once('/')
        .and_then(|(_, last)| last.parse::<u64>().ok());
    number.is_some_and(|number| {
        ReferenceKind::ALL
            .into_iter()
            .any(|kind| reference_address(remote, kind, number).is_ok_and(|own| own == url))
    })
}

/// The host of an address that may be opened, in lower case, with `:port`
/// if it has one. `None` if the address is not one that may be opened, so
/// that no host is ever read out of something the rule refuses.
pub fn address_host(url: &str) -> Option<String> {
    if !is_web_link(url) {
        return None;
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(rest[..end].to_ascii_lowercase())
}
