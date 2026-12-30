# Mimir

Mimir is a terminal for Linux, made for working with Claude Code on SSH hosts and on your own machine. It shows what each agent is doing, tells you which one is waiting for you (OpenCode is only recognised so far: no state, no answers), and follows fixed, tested rules for copy and paste, also over SSH and tmux. It works without an account and without any additional service. It is not a coding agent and has no built-in AI, it is not an SFTP file browser, and it has no command templates, workflows or command history.

The user handbook is [`docs/HANDBUCH.md`](docs/HANDBUCH.md) and the security model is [`docs/SICHERHEIT.md`](docs/SICHERHEIT.md). Both are in German, as are the other documents under `docs/`. The program itself speaks German and English.

## Status

This is an MVP, version 0.1.0, the first version meant to be used. There are no packages and no downloads; you build it from this repository.

| Platform | State |
| --- | --- |
| Debian 12, aarch64 (Raspberry Pi 5) | developed and tested here |
| Debian 12, x86-64 | intended, **untested**: it has never been built there |

Mimir needs glibc and Wayland or X11. There is no version for Windows, macOS or WSL.

Not in the MVP: a built-in AI, a session browser with token and cost overview, answering an agent's permission requests from Mimir, a recording of terminal output, a backup of the whole vault, self-update, a sync server.

## Build from source

You need:

- the Rust toolchain through [rustup](https://rustup.rs); `rust-toolchain.toml` pins the version (1.100.1),
- the Debian packages listed in [`ci/debian12-packages.txt`](ci/debian12-packages.txt). The list holds what is needed to build and also the programs the tests use. On a Raspberry Pi install `mesa-vulkan-drivers` as well: Mimir draws with it there.

```sh
cd mimir-rs              # your clone of this repository
sudo apt install $(cat ci/debian12-packages.txt)
cargo fetch --locked     # needs the network once
ci/check.sh              # format, clippy, all tests
ci/build-release.sh      # builds the programs of exactly this commit
```

The installer only takes a committed, unchanged tree for which `ci/check.sh` passed completely. If a required program is missing, the check names it, counts as partial, and that commit is not installed. On a Raspberry Pi 5 the first build takes a long while.

To run Mimir you need OpenSSH 8.5 or newer for SSH, tmux 3.2 or newer if programs should keep running after Mimir ends, the DejaVu fonts, and a Vulkan driver (`mesa-vulkan-drivers` for software rendering, which Mimir chooses by itself on the Raspberry Pi GPU).

## Install and uninstall

Mimir is installed for one user, in the home directory, without root.

```sh
ci/install-local.sh               # install or update
ci/install-local.sh --verify      # compare installed files with the manifest
ci/install-local.sh --rollback    # back to the previous version
ci/install-local.sh --uninstall   # remove the program, keep the data
```

`--uninstall --with-data` also deletes Mimir's data, **including the vault**. Before uninstalling, remove Mimir's hooks on the Hooks page. What stays on this machine and on SSH hosts is listed in [`docs/INSTALL.md`](docs/INSTALL.md).

## First start

Start `mimir` from your desktop's menu or from a terminal in the desktop session. You can work right away: nothing has to be set up, there is no vault yet, and AI clients have no access until you switch it on.

## A short tour

**Panes and agents.** The sidebar lists all panes by host and Git directory and says how many agents are waiting for you. The Overview page shows all terminals and all agents as tables; the Inbox lists who is waiting; the agent panel shows the agent's answers. State, answers and waiting are known for Claude Code only, from its session files and, where you set them up, from its hooks; OpenCode is only recognised.

**SSH profiles.** The SSH page holds your profiles. A profile is an *Agent host* or a *Server*. Login is by SSH agent, key file, password or a key made by Mimir; jump hosts are supported. Mimir uses the system's `ssh`, so your `~/.ssh/config` applies, except for a few options Mimir sets itself. Sessions can be kept in tmux on the host.

**Copy and paste.** Selecting copies. Lines that the terminal wrapped are copied as one line. Ctrl+Shift+C and Ctrl+Shift+V copy and paste; pasting never submits anything by itself. Images and files can be pasted or dropped onto an SSH pane and are uploaded to the host.

**Vault.** An encrypted store for SSH passwords, passphrases and keys, opened with a master password or a FIDO2 hardware key. It is optional. There is no backup of the whole vault: if every way into it is lost, its contents are lost.

**AI access.** `mimir mcp` is an MCP server that lets an agent such as Claude Code use the running Mimir. Make a client for the agent on the AI page, switch access on, and register it with the command that page shows. The command names a file with the key of that client; nobody connects without one:

```sh
claude mcp add mimir -- /path/to/mimir mcp --key-file /path/to/the/key
```

There are four levels: 1 Read, 2 Navigate (both on once access is on), 3 Write, 4 Run (both off). Access is off again after every start. Any pane can be isolated; Mimir gives an isolated pane to no AI client, and turns away a client that runs inside it.

## Security in five lines

- AI access is off by default; the core checks every call against its level and logs it (calls refused in a flood are summed up).
- Mimir lets no AI client list, read or write an isolated pane. A command in a pane without a box is a program of yours and can still reach it, through tmux, its terminal or its processes; from a pane in a box, which is the default on this machine, these ways are closed. Mimir asks about such a command where it sees and recognises it; where no hook checks, nobody asks. What does make a wall is another user, another host or a container.
- Mimir stores the passwords and keys you give it in its encrypted vault. The keyring of the desktop is an option only of a program built with the feature `system-keyring`; the usual build has none.
- Mimir connects to your SSH hosts and to services on this machine; it has no account and no server.
- It does not protect you against root or against a program that already runs with your own rights in every respect.

Read [`docs/SICHERHEIT.md`](docs/SICHERHEIT.md) for the limits.

## Repository

| Path | Contents |
| --- | --- |
| `crates/mimir-core` | sessions, PTY, SSH, vault, permissions; no user interface |
| `crates/mimir-term` | terminal grid, selection, copy rules |
| `crates/mimir-ui` | the interface (GPUI) and the `mimir` program |
| `crates/mimir-agents` | detection and data sources of the agents |
| `crates/mimir-box` | the box a pane runs in: namespaces, a terminal of its own, a relay |
| `crates/mimir-judge` | one judgement of commands, for the hooks and for AI clients |
| `crates/mimir-hook` | `mimir-hook`, the program Claude Code calls as a hook |
| `crates/mimir-proto` | messages of the control interface |
| `docs/` | specification (`SPEC.md`), handbook, security, installation |
| `ci/` | checks, release build, installer |
| `e2e/`, `dev/` | tests of the whole app and a test host in a container |
| `probe/` | early experiments; not part of the program |

`CLAUDE.md`, `docs/LOOP-PROMPT.md`, `docs/BLOCKED.md`, `docs/PROGRESS.md` and `loop.sh` are working files of the development with Claude Code. `loop.sh` starts an agent without permission prompts and belongs only in an environment with no access to production systems.

## Licence

Mimir is under the Apache License, Version 2.0 (`Apache-2.0`): see [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE). The packages it is built from, with versions and licences, are in [`THIRD-PARTY.md`](THIRD-PARTY.md), on the Settings page and in the output of `mimir --third-party`. The installer puts the licence texts into `~/.local/share/doc/mimir/`.
