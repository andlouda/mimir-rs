//! From a Git remote to the address of a merge request, a pull request or
//! an issue. Pure text: no repository, no network, no program is started.

use mimir_core::forge::{
    address_host, forge_of, is_own_address, parse_remote, reference_address, Forge, ReferenceError,
    MAX_REFERENCE_NUMBER, MAX_REMOTE_BYTES,
};
use mimir_proto::control::ReferenceKind;
use mimir_term::links::is_web_link;

/// A password that must never be seen in any result.
const SECRET: &str = "s3cr3t-token";

#[test]
fn a_remote_in_every_form_gives_its_host_and_its_project() {
    // What `git remote get-url origin` prints, and what it should give.
    let table = [
        (
            "https://gitlab.example.org/group/project.git",
            "gitlab.example.org",
            "group/project",
        ),
        (
            "https://gitlab.example.org/group/project",
            "gitlab.example.org",
            "group/project",
        ),
        (
            "https://gitlab.example.org/group/project/",
            "gitlab.example.org",
            "group/project",
        ),
        (
            "https://gitlab.example.org/group/project.git\n",
            "gitlab.example.org",
            "group/project",
        ),
        (
            "https://gitlab.example.org/group/project.git\r\n",
            "gitlab.example.org",
            "group/project",
        ),
        // Subgroups.
        (
            "https://gitlab.example.org/a/b/c/project.git",
            "gitlab.example.org",
            "a/b/c/project",
        ),
        (
            "git@gitlab.example.org:a/b/c/project.git",
            "gitlab.example.org",
            "a/b/c/project",
        ),
        // scp form, with and without user, with a slash after the colon.
        ("git@github.com:owner/repo.git", "github.com", "owner/repo"),
        ("git@github.com:owner/repo", "github.com", "owner/repo"),
        ("github.com:owner/repo.git", "github.com", "owner/repo"),
        ("git@github.com:/owner/repo.git", "github.com", "owner/repo"),
        // ssh://, whose port is the port of SSH and is not the web's.
        (
            "ssh://git@gitlab.example.org/group/project.git",
            "gitlab.example.org",
            "group/project",
        ),
        (
            "ssh://git@gitlab.example.org:2222/group/project.git",
            "gitlab.example.org",
            "group/project",
        ),
        // https with the port of the web server, which stays.
        (
            "https://gitlab.example.org:8443/group/project.git",
            "gitlab.example.org:8443",
            "group/project",
        ),
        // The host is read in lower case.
        (
            "https://GitLab.Example.ORG/Group/Project.git",
            "gitlab.example.org",
            "Group/Project",
        ),
        // Dots, dashes and underscores in names.
        (
            "https://github.com/my-org/my_repo.js.git",
            "github.com",
            "my-org/my_repo.js",
        ),
    ];
    for (text, host, path) in table {
        let remote = parse_remote(text).unwrap_or_else(|| panic!("{text}"));
        assert_eq!(remote.host(), host, "{text}");
        assert_eq!(remote.path(), path, "{text}");
    }
}

#[test]
fn a_user_and_a_password_in_a_remote_are_dropped_and_never_come_back() {
    for text in [
        format!("https://user:{SECRET}@gitlab.example.org/group/project.git"),
        format!("https://{SECRET}@gitlab.example.org/group/project.git"),
        format!("https://oauth2:{SECRET}@gitlab.example.org:8443/group/project.git"),
        format!("ssh://git:{SECRET}@gitlab.example.org:2222/group/project.git"),
        // A password with an at sign in it: the host is what follows the
        // last one.
        format!("https://user:{SECRET}@x@gitlab.example.org/group/project.git"),
    ] {
        let remote = parse_remote(&text).unwrap_or_else(|| panic!("{text}"));
        for shown in [
            remote.host().to_owned(),
            remote.path().to_owned(),
            remote.canonical(),
            format!("{remote:?}"),
        ] {
            assert!(!shown.contains(SECRET), "{shown}");
            assert!(!shown.contains('@'), "{shown}");
        }
        for kind in [ReferenceKind::MergeRequest, ReferenceKind::Issue] {
            let address = reference_address(&text, kind, 7).unwrap();
            assert!(!address.contains(SECRET), "{address}");
            assert!(!address.contains('@'), "{address}");
        }
    }
    // The canonical form is a plain address without credentials.
    let remote = parse_remote("https://user:pw@gitlab.example.org/g/p.git").unwrap();
    assert_eq!(remote.canonical(), "https://gitlab.example.org/g/p");
}

#[test]
fn nonsense_is_no_remote() {
    let too_long = format!(
        "https://gitlab.example.org/{}/p",
        "a".repeat(MAX_REMOTE_BYTES)
    );
    for text in [
        "",
        "\n",
        "   ",
        "origin",
        "gitlab.example.org",
        "https://",
        "https:///group/project",
        "https://gitlab.example.org",
        "https://gitlab.example.org/",
        "https://gitlab.example.org/project",
        "https://gitlab.example.org//project",
        "https://gitlab.example.org/group//project",
        "https://gitlab.example.org/group/../project",
        "https://gitlab.example.org/./group/project",
        "https://gitlab.example.org/group/project?x=1",
        "https://gitlab.example.org/group/project#frag",
        "https://gitlab.example.org/group/pro ject",
        "https://gitlab.example.org/group/pro\tject",
        "https://gitlab.example.org/group/pro\nject",
        "https://gitlab.example.org/group/pro\u{1b}ject",
        "https://gitlab.example.org/group/pro\\ject",
        "https://gitlab.example.org/group/pröject",
        // A host that only looks like another one.
        "https://gitlab.exämple.org/group/project",
        "https://gitlab.example.org:/group/project",
        "https://gitlab.example.org:0/group/project",
        "https://gitlab.example.org:99999/group/project",
        "https://gitlab.example.org:port/group/project",
        "https://-gitlab.example.org/group/project",
        "https://gitlab..example.org/group/project",
        "https://[::1]/group/project",
        // Other schemes and local paths.
        "git://gitlab.example.org/group/project.git",
        "ftp://gitlab.example.org/group/project.git",
        "file:///srv/git/project.git",
        "/srv/git/project.git",
        "./project.git",
        "../group/project.git",
        "C:\\git\\project.git",
        "-oProxyCommand=x:a/b",
        // Not a host before the colon.
        "a b@gitlab.example.org:group/project",
        "git@:group/project",
        "git@gitlab.example.org:",
        "git@gitlab.example.org:project",
        too_long.as_str(),
    ] {
        assert_eq!(parse_remote(text), None, "{text:?}");
        assert!(
            reference_address(text, ReferenceKind::Issue, 1).is_err(),
            "{text:?}"
        );
    }
}

#[test]
fn which_forge_a_host_is() {
    for host in ["github.com", "GitHub.com", "github.com:443"] {
        assert_eq!(forge_of(host), Some(Forge::GitHub), "{host}");
    }
    for host in [
        "gitlab.com",
        "gitlab.example.org",
        "GITLAB.example.org",
        "git.gitlab.corp",
        "code.gitlab",
        "gitlab",
        "gitlab.example.org:8443",
    ] {
        assert_eq!(forge_of(host), Some(Forge::GitLab), "{host}");
    }
    // The label has to be the whole label, and it has to be GitHub's own
    // host: a name that merely contains the word is nobody's forge.
    for host in [
        "example.org",
        "bitbucket.org",
        "mygitlab.example.org",
        "gitlab-ci.example.org",
        "gitlabs.example.org",
        "notgithub.com",
        "github.com.evil.example",
        "www.github.com",
        "github.example.org",
        "git.example.org",
        "localhost",
        "",
    ] {
        let known = forge_of(host);
        // `github.com.evil.example` has no label `gitlab` and is not
        // github.com.
        assert_eq!(known, None, "{host}");
    }
}

#[test]
fn the_address_of_every_kind_on_every_forge() {
    let gitlab = "git@gitlab.example.org:group/sub/project.git";
    assert_eq!(
        reference_address(gitlab, ReferenceKind::MergeRequest, 482).unwrap(),
        "https://gitlab.example.org/group/sub/project/-/merge_requests/482"
    );
    assert_eq!(
        reference_address(gitlab, ReferenceKind::Issue, 17).unwrap(),
        "https://gitlab.example.org/group/sub/project/-/issues/17"
    );
    let github = "https://github.com/owner/repo.git";
    assert_eq!(
        reference_address(github, ReferenceKind::PullRequest, 482).unwrap(),
        "https://github.com/owner/repo/pull/482"
    );
    assert_eq!(
        reference_address(github, ReferenceKind::Issue, 17).unwrap(),
        "https://github.com/owner/repo/issues/17"
    );
    // The port of a web server on another port is kept; the port of SSH
    // is not.
    assert_eq!(
        reference_address(
            "https://gitlab.example.org:8443/g/p.git",
            ReferenceKind::MergeRequest,
            1
        )
        .unwrap(),
        "https://gitlab.example.org:8443/g/p/-/merge_requests/1"
    );
    assert_eq!(
        reference_address(
            "ssh://git@gitlab.example.org:2222/g/p.git",
            ReferenceKind::MergeRequest,
            1
        )
        .unwrap(),
        "https://gitlab.example.org/g/p/-/merge_requests/1"
    );
}

#[test]
fn a_kind_the_forge_does_not_have_is_refused_and_so_is_a_forge_nobody_knows() {
    assert_eq!(
        reference_address(
            "https://gitlab.example.org/g/p.git",
            ReferenceKind::PullRequest,
            1
        ),
        Err(ReferenceError::NoSuchKind)
    );
    assert_eq!(
        reference_address("https://github.com/o/r.git", ReferenceKind::MergeRequest, 1),
        Err(ReferenceError::NoSuchKind)
    );
    for kind in ReferenceKind::ALL {
        assert_eq!(
            reference_address("https://code.example.org/g/p.git", kind, 1),
            Err(ReferenceError::UnknownForge),
            "{kind:?}"
        );
        assert_eq!(
            reference_address("not a remote", kind, 1),
            Err(ReferenceError::Unreadable),
            "{kind:?}"
        );
    }
    // On GitHub a project is an owner and a repository.
    assert_eq!(
        reference_address("https://github.com/o/r/extra.git", ReferenceKind::Issue, 1),
        Err(ReferenceError::Unreadable)
    );
}

#[test]
fn the_number_is_a_reasonable_number() {
    let remote = "https://gitlab.example.org/g/p.git";
    assert_eq!(
        reference_address(remote, ReferenceKind::Issue, 0),
        Err(ReferenceError::Unusable)
    );
    assert_eq!(
        reference_address(remote, ReferenceKind::Issue, MAX_REFERENCE_NUMBER + 1),
        Err(ReferenceError::Unusable)
    );
    assert_eq!(
        reference_address(remote, ReferenceKind::Issue, u64::MAX),
        Err(ReferenceError::Unusable)
    );
    assert!(reference_address(remote, ReferenceKind::Issue, 1).is_ok());
    assert!(reference_address(remote, ReferenceKind::Issue, MAX_REFERENCE_NUMBER).is_ok());
}

#[test]
fn every_address_made_passes_the_rule_for_links() {
    let remotes = [
        "https://gitlab.example.org/group/project.git",
        "git@gitlab.example.org:a/b/c/d/project.git",
        "ssh://git@gitlab.example.org:2222/group/project",
        "https://user:pw@gitlab.example.org:8443/group/project.git",
        "https://github.com/owner/repo.git",
        "git@github.com:owner/repo",
        "https://gitlab.example.org/my-group/my_project.name",
    ];
    for remote in remotes {
        for kind in ReferenceKind::ALL {
            for number in [1, 482, MAX_REFERENCE_NUMBER] {
                if let Ok(address) = reference_address(remote, kind, number) {
                    assert!(is_web_link(&address), "{address}");
                    assert!(address.len() <= 2048, "{address}");
                }
            }
        }
    }
}

#[test]
fn the_host_of_an_address_is_read_only_from_one_that_may_be_opened() {
    for (url, host) in [
        ("https://GitLab.Example.org/a/b", "gitlab.example.org"),
        ("http://gitlab.example.org/", "gitlab.example.org"),
        (
            "https://gitlab.example.org:8443/a",
            "gitlab.example.org:8443",
        ),
        ("https://gitlab.example.org?x=1", "gitlab.example.org"),
        ("https://gitlab.example.org#frag", "gitlab.example.org"),
    ] {
        assert_eq!(address_host(url).as_deref(), Some(host), "{url}");
    }
    for url in [
        "",
        "gitlab.example.org/a",
        "ftp://gitlab.example.org/a",
        "javascript:alert(1)",
        "https://user@gitlab.example.org/a",
        "https://gitlab.example.org/a b",
        "https://gitlab.example.org/a\nb",
        "https://exämple.org/a",
        "https:///a",
    ] {
        assert_eq!(address_host(url), None, "{url:?}");
    }
}

#[test]
fn only_the_page_of_one_reference_is_an_address_of_mimirs_own() {
    let gitlab = "git@gitlab.example.org:group/sub/project.git";
    let github = "https://user:s3cr3t-token@github.com/owner/repo.git";
    for (remote, url) in [
        (
            gitlab,
            "https://gitlab.example.org/group/sub/project/-/merge_requests/482",
        ),
        (
            gitlab,
            "https://gitlab.example.org/group/sub/project/-/issues/1",
        ),
        (github, "https://github.com/owner/repo/pull/482"),
        (github, "https://github.com/owner/repo/issues/17"),
    ] {
        assert!(is_own_address(remote, url), "{url}");
    }
    for (remote, url) in [
        // The project, a page beside it, something behind the number.
        (github, "https://github.com/owner/repo"),
        (github, "https://github.com/owner/repo/issues"),
        (github, "https://github.com/owner/repo/issues/17?x=1"),
        (github, "https://github.com/owner/repo/issues/17#x"),
        (github, "https://github.com/owner/repo/issues/17/"),
        // The same number written otherwise.
        (github, "https://github.com/owner/repo/issues/017"),
        (github, "https://github.com/owner/repo/issues/+17"),
        (github, "https://github.com/owner/repo/issues/0"),
        // Another project, another host, another kind of forge.
        (github, "https://github.com/owner/other/issues/17"),
        (github, "https://gitlab.example.org/owner/repo/-/issues/17"),
        (github, "https://github.com/owner/repo/-/issues/17"),
        // A remote Mimir makes no address from.
        (
            "https://code.example.org/a/b",
            "https://code.example.org/a/b/issues/17",
        ),
        ("/home/u/repo", "/home/u/repo/issues/17"),
        ("", ""),
    ] {
        assert!(!is_own_address(remote, url), "{url}");
    }
}
