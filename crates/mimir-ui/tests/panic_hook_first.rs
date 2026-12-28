//! The panic hook is the first thing the program does, in every mode
//! (`mimir_core::panic_words`; `docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", finding I2 of the audit of the isolation and
//! IK-12 of the review): a panic before it would print its message.
//!
//! Fails if anything is put in front of `panic_words::install()` in
//! `main`.

#[test]
fn the_first_statement_of_main_installs_the_panic_hook() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs");
    let source = std::fs::read_to_string(source).expect("the source is there");
    let body = source
        .split("\nfn main() -> ExitCode {\n")
        .nth(1)
        .expect("main is there");
    let first = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("//"));
    assert_eq!(first, Some("mimir_core::panic_words::install();"));
}
