//! The probes for a sender and a checker on a host ask for exactly what the
//! scripts load ([`super::HOOK_SENDER`], [`super::HOOK_CHECKER`]).
//!
//! Finding L15 of the third review of the judge (24 December 2026): the
//! probe for python asked for `_signal, json, socket` while the checker also
//! loads `pwd`, `select` and `errno`. The lists are read from the scripts
//! here, so that a script that loads one more module fails this test until
//! the probe asks for it.

use std::collections::BTreeSet;

use super::{HOOK_CHECKER, HOOK_SENDER};
use crate::remote_hooks::{
    CHECK_PERL, CHECK_PYTHON, PERL_SEND, PYTHON_SEND, RECORD_PERL, RECORD_PYTHON,
};

/// The statements of a script of one-line statements: cut at `;` and at
/// line breaks.
fn statements(script: &str) -> impl Iterator<Item = &str> {
    script.split([';', '\n']).map(str::trim)
}

/// Every module a python script loads at its top level with `import a, b`.
fn python_modules(script: &str) -> BTreeSet<String> {
    statements(script)
        .filter_map(|statement| statement.strip_prefix("import "))
        .flat_map(|names| names.split(','))
        .map(|name| name.trim().to_owned())
        .collect()
}

/// Every module a perl script loads while it compiles (`use Name …`),
/// without the pragmas, which are no modules of their own.
fn perl_modules(script: &str) -> BTreeSet<String> {
    statements(script)
        .map(|statement| {
            // `BEGIN { alarm 3 } use Errno …` is one statement here.
            statement
                .rsplit_once("} ")
                .map_or(statement, |(_, last)| last)
        })
        .filter_map(|statement| statement.strip_prefix("use "))
        .filter_map(|rest| rest.split([' ', ';']).next())
        .filter(|name| !["strict", "warnings", "utf8", "integer", "bytes"].contains(name))
        .map(str::to_owned)
        .collect()
}

/// The modules the python part of a probe loads.
fn probed_python(probe: &str) -> BTreeSet<String> {
    let (_, rest) = probe.split_once("-I -c \"import ").expect("a python probe");
    let (names, _) = rest.split_once(';').expect("the end of the import");
    names
        .split(',')
        .map(|name| name.trim().to_owned())
        .collect()
}

/// The modules the perl part of a probe loads (`-MName`).
fn probed_perl(probe: &str) -> BTreeSet<String> {
    probe
        .split(' ')
        .filter_map(|word| word.strip_prefix("-M"))
        .map(str::to_owned)
        .collect()
}

/// Guards the import list in `HOOK_CHECKER` (and `HOOK_SENDER`): with a
/// module of the checker, the reader of the record or the sender taken out
/// of its probe, the module is named here.
#[test]
fn the_probes_load_every_module_the_scripts_load() {
    for (what, probe, python, perl) in [
        ("checker", HOOK_CHECKER, CHECK_PYTHON, CHECK_PERL),
        ("reader", HOOK_CHECKER, RECORD_PYTHON, RECORD_PERL),
        ("sender", HOOK_SENDER, PYTHON_SEND, PERL_SEND),
    ] {
        let wanted = python_modules(python);
        assert!(wanted.contains("socket"), "{what}: no imports read");
        let missing: Vec<_> = wanted.difference(&probed_python(probe)).cloned().collect();
        assert!(missing.is_empty(), "{what}, python: {missing:?}");

        let wanted = perl_modules(perl);
        assert!(wanted.contains("IO::Socket::UNIX"), "{what}: no uses read");
        let missing: Vec<_> = wanted.difference(&probed_perl(probe)).cloned().collect();
        assert!(missing.is_empty(), "{what}, perl: {missing:?}");
    }
    // What the review named, by name.
    let checker = probed_python(HOOK_CHECKER);
    for module in [
        "_signal", "errno", "json", "os", "pwd", "re", "select", "signal", "socket", "sys",
    ] {
        assert!(checker.contains(module), "{module}");
    }
}
