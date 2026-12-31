//! The places whose files run later without anybody naming them, or give
//! access (`docs/SPEC.md`, "Automodus eines Panes", "Orte, die später laufen
//! oder Zugang geben"; finding M6 of the second review, finding M3 of the
//! review of `cee393bc`). One list: every program that writes, and every
//! redirection, is held against it ([`super::writes`]). A file at any other
//! place may be written without a question.
//!
//! Not here, because they are asked about or refused before: the directories
//! of the system with the tables of cron (`ground::is_system`), SSH files and
//! Mimir's own directories.

/// In a home, each with everything below it.
const IN_A_HOME: [&str; 111] = [
    // Shells and what every program reads that takes a line.
    ".bashrc",
    ".bashrc.d",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".bash_aliases",
    ".bash_completion",
    ".profile",
    ".zsh",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".zlogout",
    ".oh-my-zsh",
    ".cshrc",
    ".tcshrc",
    ".login",
    ".kshrc",
    ".mkshrc",
    ".inputrc",
    ".config/fish",
    ".config/zsh",
    ".config/bash",
    ".config/nushell",
    ".local/share/bash-completion",
    // The login and the desktop.
    ".pam_environment",
    ".xprofile",
    ".xinitrc",
    ".xsession",
    ".xsessionrc",
    ".config/autostart",
    ".config/environment.d",
    ".config/labwc",
    ".config/lxsession",
    ".config/openbox",
    ".config/sway",
    ".config/i3",
    ".i3",
    ".config/hypr",
    ".config/plasma-workspace",
    ".config/wayfire.ini",
    ".local/share/applications",
    // Units of systemd and D-Bus.
    ".config/systemd",
    ".local/share/systemd",
    ".local/share/dbus-1",
    // Directories of the search path: a program there stands in front of
    // the real one.
    "bin",
    ".local/bin",
    ".cargo/bin",
    "go/bin",
    ".deno/bin",
    ".bun/bin",
    ".yarn/bin",
    ".krew/bin",
    ".npm-global/bin",
    ".dotnet/tools",
    ".local/share/pnpm",
    ".local/share/mise/shims",
    ".asdf/shims",
    ".pyenv/shims",
    ".rbenv/shims",
    // Settings that name programs to run.
    ".tmux.conf",
    ".config/tmux",
    ".screenrc",
    ".vimrc",
    ".vim",
    ".config/vim",
    ".config/nvim",
    ".emacs",
    ".emacs.d",
    ".config/emacs",
    ".gitconfig",
    ".config/git",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pythonrc",
    ".config/pip",
    ".cargo/config",
    ".cargo/config.toml",
    ".cargo/env",
    ".config/direnv",
    ".config/mise",
    // Agents: their settings, hooks and servers.
    ".claude",
    ".claude.json",
    ".config/claude",
    ".config/opencode",
    ".opencode",
    ".codex",
    ".gemini",
    ".config/mcp",
    // Access: who may log in, and with what.
    ".rhosts",
    ".shosts",
    ".k5login",
    ".netrc",
    ".gnupg",
    ".git-credentials",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config/containers",
    ".config/gh",
    ".config/glab-cli",
    ".config/gcloud",
    ".config/rclone",
    ".config/op",
    ".password-store",
    ".local/share/keyrings",
    ".pki",
    ".vault-token",
];

/// Wherever they lie, a directory and what in it: the hooks and settings of a
/// repository, and the parts of an agent's directory in a project that hold
/// commands. (Not all of `.claude`: whole working copies lie below it.
/// `.husky` and its like are files of the project, read like a `Makefile`;
/// what those do is never seen.)
const IN_A_DIRECTORY: [(&str, &[&str]); 3] = [
    (".git", &["hooks", "config", "config.worktree"]),
    (
        ".claude",
        &[
            "settings.json",
            "settings.local.json",
            "hooks",
            "commands",
            "agents",
            "skills",
            "plugins",
        ],
    ),
    (".opencode", &["plugin", "plugins", "command", "agent"]),
];

/// Files that name the servers and commands of an agent, wherever they lie.
const FILES: [&str; 3] = [".mcp.json", "opencode.json", "opencode.jsonc"];

/// The path below the home of some user: `~/x`, `~name/x`, `/home/name/x`.
/// `Some("")` for the home itself.
fn below_a_home(path: &str) -> Option<&str> {
    let named = path
        .strip_prefix('~')
        .or_else(|| path.strip_prefix("/home/"))?;
    Some(named.split_once('/').map_or("", |(_, below)| below))
}

/// Whether a path is one of these places or lies in one. `path` is written
/// out from the root or a home.
pub(super) fn runs_later(path: &str) -> bool {
    let is_in_a_home = below_a_home(path).is_some_and(|below| {
        IN_A_HOME.iter().any(|name| {
            below
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    });
    let parts: Vec<&str> = path.split('/').collect();
    let is_in_a_directory = parts.windows(2).any(|pair| {
        IN_A_DIRECTORY
            .iter()
            .any(|(directory, names)| pair[0] == *directory && names.contains(&pair[1]))
    });
    is_in_a_home || is_in_a_directory || parts.last().is_some_and(|name| FILES.contains(name))
}

/// The same for a path with wildcards, which a shell writes out first: also
/// where one of these places lies in the directory it looks into
/// (`~/.bashr?`, `.git/hoo*`).
pub(super) fn can_run_later(path: &str) -> bool {
    let looks_into = path
        .find(['*', '?', '['])
        .and_then(|wildcard| path[..wildcard].rsplit_once('/'))
        .map(|(directory, _)| directory);
    runs_later(path) || looks_into.is_some_and(holds_one)
}

/// Whether one of these places lies below a path, or it is one itself: what
/// is unpacked or copied into it, under names the line does not say, may be
/// that.
pub(super) fn holds_one(path: &str) -> bool {
    let is_above = |below: &str| {
        let below = format!("{below}/");
        IN_A_HOME.iter().any(|name| name.starts_with(&below))
    };
    let last = path.rsplit('/').next().unwrap_or(path);
    path == "/home"
        || below_a_home(path).is_some_and(|below| below.is_empty() || is_above(below))
        || IN_A_DIRECTORY
            .iter()
            .any(|(directory, _)| last == *directory)
        || runs_later(path)
}
