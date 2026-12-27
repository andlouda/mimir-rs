#!/usr/bin/env bash
# Tests what the installer asks of a commit and of its programs, and the
# scripts that say so: ci/tree-hash.sh, ci/check.sh, ci/build-release.sh,
# and that none of them believes the environment of the caller
# (ci/clean-env.sh). On a made-up repository and a made-up home
# (ci/install-test-lib.sh). `cargo test` runs it
# (crates/mimir-ui/tests/install_files.rs).
#
# Usage: MIMIR_TEST_PROGRAM=<a built mimir> ci/install-stamps.test.sh
#
# shellcheck source=ci/install-test-lib.sh
. "$(dirname "${BASH_SOURCE[0]}")/install-test-lib.sh"

# --- What a commit has to have shown ---------------------------------------

world
release 1
echo new >"$REPO/new-file"
run
check "a tree with changes is refused" refused
check "and says why" said "Änderungen, die in keinem Commit stehen"
check "and the home stays empty" is_empty "$H"

world
build 1
run
check "a commit without a green check is refused" refused
check "and says what to do" said "Erst: ci/check.sh"
check "and the home stays empty" is_empty "$H"

world
build 1
checked partial
run
check "a commit whose check left tests out is refused" refused
check "and says so" said "liefen nicht alle Tests"
printf '%s 1\n' "$(clean "$REPO/ci/tree-hash.sh")" >"$REPO/target/check-ok"
run
check "a stamp that does not say how much was checked is none" refused
checked whole
run
check "a whole check afterwards counts" ended_well

# A changed file that git was told not to look at.
for mark in skip-worktree assume-unchanged; do
  world
  release 1
  g update-index "--$mark" version
  echo edited >"$REPO/version"
  check "$mark: git itself sees no change" [ -z "$(g status --porcelain)" ]
  run
  check "$mark: the change is seen" said "Änderungen, die in keinem Commit stehen"
  check "$mark: and refused" refused
  check "$mark: and the home stays empty" is_empty "$H"
done

# A file that is hidden from git in another way than by .gitignore.
world
release 1
mkdir -p "$REPO/.git/info"
echo build.rs >>"$REPO/.git/info/exclude"
echo 'fn main() {}' >"$REPO/build.rs"
check "a hidden file: git itself sees no change" [ -z "$(g status --porcelain)" ]
run
check "a hidden file is refused" refused
check "and named" said "build.rs"
rm "$REPO/build.rs"
mkdir "$REPO/more"
echo '*' >"$REPO/more/.gitignore"
run
check "so is a directory that hides itself" refused
rm -r "$REPO/more"
echo 'version filter=lie' >"$REPO/.git/info/attributes"
run
check "attributes that change what git reads are refused" refused
rm "$REPO/.git/info/attributes"
objects() { find "$REPO/.git/objects" -type f | wc -l; }
before="$(objects)"
echo private >"$REPO/untracked"
clean "$REPO/ci/tree-hash.sh" >/dev/null
check "looking at the tree leaves no object in .git" [ "$(objects)" = "$before" ]

world
release 1
echo other >"$REPO/target/release/mimir"
run
check "a program that is not the built one is refused" refused
check "and says so" said "Prüfsumme anders"
release 2
COMMIT="$(g rev-parse HEAD~1)"
stamp_build
run
check "programs of another commit are refused" refused
rm "$REPO/target/release/mimir-build.txt"
run
check "programs of an unknown commit are refused" refused
check "and the home stays empty" is_empty "$H"

# --- The environment of the caller -----------------------------------------

# Programs, functions and a start file that lie: every tree is clean, every
# sum is the one that is asked for.
lies() {
  mkdir -p "$BIN"
  printf '#!/bin/sh\n' >"$BIN/git"
  printf '#!/bin/sh\necho %s\n' "$(sum "$REPO/target/release/mimir")" >"$BIN/sha256sum"
  chmod +x "$BIN/git" "$BIN/sha256sum"
  echo 'git() { :; }; sha256sum() { :; }' >"$WORK/start-file"
  TEST_PATH="$BIN:$SYSTEM_PATH"
  EXTRA=(BASH_ENV="$WORK/start-file" 'BASH_FUNC_git%%=() { :; }'
    'BASH_FUNC_sha256sum%%=() { echo lie; }' GIT_DIR="$WORK/none")
}
world
release 1
lies
echo changed >"$REPO/version"
run
check "a planted git does not make a tree clean" said "Änderungen, die in keinem Commit stehen"
TEST_PATH=''
EXTRA=()
g checkout -q -- version
lies
run
check "with planted programs a clean tree installs" ended_well
echo '# replaced' >>"$BIN/mimir"
run --verify
check "a planted sha256sum does not make a replaced program fit" \
  said "ANDERS  $BIN/mimir hat einen anderen Inhalt"
TEST_PATH=''
EXTRA=()

# Without a build the installed program does the work, but only while it is
# the one of the manifest.
world
release 1
run
rm -r "$REPO/target/release"
run --verify
check "without a build the installed program compares" ended_well
echo '# replaced' >>"$BIN/mimir"
run --verify
check "a replaced one is not asked about itself" refused
check "and the script says what is needed" said "Erst: ci/build-release.sh"

# --- The stamps ------------------------------------------------------------

# A cargo that builds and tests nothing, and does what the file `does`
# beside it says. It lies where the user's own does, and notes the words and
# the environment of a build.
fake_cargo() {
  CARGO="$H/.cargo/bin"
  mkdir -p "$CARGO"
  program built >"$CARGO/program"
  chmod +x "$CARGO/program"
  : >"$CARGO/does"
  cat >"$CARGO/cargo" <<'SHIM'
#!/bin/sh
here="${0%/*}"
does="$(cat "$here/does")"
say_built() { # <program> <path>
  printf '{"reason":"compiler-artifact","package_id":"x","manifest_path":"/x","target":{"kind":["bin"],"crate_types":["bin"],"name":"%s","src_path":"/x"},"profile":{},"features":[],"filenames":["%s"],"executable":"%s","fresh":false}\n' "$1" "$2" "$2"
}
case "$1" in
  test)
    if [ "$does" = edit ]; then echo changed >>version; fi
    # A test that starts a tmux server and does not end it.
    if [ "$does" = left ] && [ ! -e "$(cat "$here/left")" ]; then
      tmux -S "$(cat "$here/left")" -f /dev/null new-session -d 'sleep 60'
    fi
    passed=1
    case "$*" in
      # The tests of the program as it is released, by their names.
      *"--test without_test_mode"*)
        case "$does" in
          hollow) passed=0 ;;
          renamed) passed=3 ;;
          *)
            passed=3
            for name in the_option_parser_knows_no_switch_of_the_test_mode \
              nothing_of_a_test_counts_in_a_program_without_test_mode \
              the_help_names_no_switch_of_the_test_mode; do
              echo "test $name ... ok"
            done
            ;;
        esac
        ;;
      # The others of the same configuration: more than three.
      *"--test start_checks"*) passed=5 ;;
      # What cargo leaves behind with test mode holds the mark of it.
      *mimir-ui/test-mode*)
        mkdir -p target/debug
        if [ "$does" != unmarked ]; then echo mimir-test-interface-is-in-this-program; fi >target/debug/mimir
        echo hook >target/debug/mimir-hook
        ;;
    esac
    echo "running $passed tests"
    if [ "$does" = fail ]; then
      echo "test result: FAILED. 0 passed; 1 failed; 0 ignored"
      exit 101
    fi
    echo "test result: ok. $passed passed; 0 failed; 0 ignored"
    ;;
  build)
    echo "$*" >"$here/words"
    env >"$here/environment"
    release=target/release
    if [ "$does" = elsewhere ]; then release=target/other/release; fi
    mkdir -p "$release"
    cp "$here/program" "$release/mimir"
    echo hook >"$release/mimir-hook"
    if [ "$does" = marked ]; then echo '# mimir-test-interface-is-in-this-program' >>"$release/mimir"; fi
    say_built mimir "$PWD/$release/mimir"
    say_built mimir-hook "$PWD/$release/mimir-hook"
    ;;
esac
SHIM
  chmod +x "$CARGO/cargo"
}
run_script() { # <script of the repository>
  OUT="$(clean "$REPO/ci/$1" 2>&1 </dev/null)"
  STATUS=$?
}
stamped() { grep -q "^$(g rev-parse 'HEAD^{tree}') " "$REPO/target/check-ok" 2>/dev/null; }
not_stamped() { ! stamped; }

world
fake_cargo
build 1
echo more >"$REPO/new-file"
run_script check.sh
check "a green check ends well" ended_well
check "it does not touch the index" g diff --cached --quiet
check "it is not the check of the commit before the change" not_stamped
g add -A
g commit -q -m "what was checked"
check "it counts for the commit made from it" stamped
echo even-more >"$REPO/new-file"
g commit -q -a -m "what was not checked"
check "and not for the next one" not_stamped
echo fail >"$CARGO/does"
run_script check.sh
check "a check that fails ends so" [ "$STATUS" -ne 0 ]
check "and leaves no stamp" not_stamped
# A tmux server that the tests leave behind is a failure, by its socket; one
# that was there before is not this run's.
if command -v tmux >/dev/null; then
  LEFT="$(mktemp -d /tmp/.tmpXXXXXX)"
  echo "$LEFT/tmux.socket" >"$CARGO/left"
  echo left >"$CARGO/does"
  run_script check.sh
  check "a tmux server left by a test fails the check" [ "$STATUS" -ne 0 ]
  check "which names it" said "$LEFT/tmux.socket"
  check "and leaves no stamp" not_stamped
  run_script check.sh
  check "one that was there before the tests does not" ended_well
  tmux -S "$LEFT/tmux.socket" -f /dev/null kill-server
  rm -rf -- "$LEFT"
  # That check was green and stamped this tree: the next ones need another.
  echo another >"$REPO/new-file"
  g commit -q -a -m "another tree"
fi
# What is tested without test mode, and the mark that tells the two programs
# apart (docs/SPEC.md, "Testmodus").
echo hollow >"$CARGO/does"
run_script check.sh
check "a check without the tests of the released program fails" [ "$STATUS" -ne 0 ]
check "and leaves no stamp either" not_stamped
# Three tests pass there, and they are others: the number alone says nothing.
echo renamed >"$CARGO/does"
run_script check.sh
check "a check without one of these tests by its name fails" [ "$STATUS" -ne 0 ]
check "and names the test" said "the_option_parser_knows_no_switch_of_the_test_mode"
check "and leaves no stamp" not_stamped
echo unmarked >"$CARGO/does"
run_script check.sh
check "a check whose program with test mode has no mark fails" [ "$STATUS" -ne 0 ]
check "and leaves no stamp as well" not_stamped
echo edit >"$CARGO/does"
run_script check.sh
check "a tree that changed during its check gets no stamp" not_stamped
check "and the check says so" said "changed during the check"
: >"$CARGO/does"
run_script build-release.sh
check "a release is not built from a tree with changes" refused
g checkout -q -- version
for _ in $(seq 25); do echo "0000 1" >>"$REPO/target/check-ok"; done
run_script check.sh
check "the last twenty stamps are kept" [ "$(wc -l <"$REPO/target/check-ok")" = 20 ]
# What the caller has in the environment does not reach the build.
EXTRA=(RUSTFLAGS=--cfg=planted RUSTC_WRAPPER=/planted CARGO_TARGET_DIR="$WORK/planted"
  CARGO_BUILD_TARGET=planted CARGO_ENCODED_RUSTFLAGS=planted)
run_script build-release.sh
EXTRA=()
check "a release is built from a clean tree" ended_well
check "no variable of the caller reached cargo" \
  [ "$(grep -c planted "$CARGO/environment")" = 0 ]
check "a wrapper of a settings file is overruled" grep -qx 'RUSTC_WRAPPER=' "$CARGO/environment"
check "the versions are the ones of Cargo.lock" grep -q -- '--locked' "$CARGO/words"
if grep -q "^$(g rev-parse 'HEAD^{tree}') [0-9]* whole$" "$REPO/target/check-ok"; then
  run
  check "and what both scripts left is installed" ended_well
  check "with the program that was built" runs_version "$BIN/mimir" built
else
  echo "SKIP  what both scripts left is installed: a program for the tests is missing here"
fi

# A build that goes elsewhere leaves nothing to install, least of all the
# programs of before.
echo elsewhere >"$CARGO/does"
run_script build-release.sh
check "a build that goes elsewhere is refused" refused
check "and says where it went" said "target/other/release/mimir"
check "the old program is gone" gone "$REPO/target/release/mimir"
check "and so is its stamp" gone "$REPO/target/release/mimir-build.txt"
: >"$CARGO/does"
g update-index --skip-worktree version
echo edited >"$REPO/version"
run_script build-release.sh
check "a change that is hidden in the index is not built" refused

# A program with test mode is no release (docs/SPEC.md, "Testmodus"): the
# mark is looked for in what was built, and nothing is left to install.
# Fails without that look in ci/build-release.sh.
g update-index --no-skip-worktree version
g checkout -q -- version
echo marked >"$CARGO/does"
run_script build-release.sh
check "a release that holds the mark of the test mode is refused" refused
check "and says so" said "was built with test mode"
check "the program is gone" gone "$REPO/target/release/mimir"
check "and there is no stamp" gone "$REPO/target/release/mimir-build.txt"
: >"$CARGO/does"

# A question whose answer could not be read is not a "no" (finding L1 of the
# review of 25 December 2026). Fails if `found_in` in ci/clean-env.sh passes
# the status of grep on.
asks_grep() { # <file to look into>
  OUT="$(clean bash -p -c '. "$1/ci/clean-env.sh"
    if found_in -q word -- "$2"; then echo found; else echo none; fi' ask "$REPO" "$1" 2>&1)"
  STATUS=$?
}
echo word >"$WORK/asked"
asks_grep "$WORK/asked"
check "what is there is found" said found
echo other >"$WORK/asked"
asks_grep "$WORK/asked"
check "what is not there is none" said none
asks_grep "$WORK/no-such-file"
check "a file that cannot be read ends the script" [ "$STATUS" = 2 ]
check "and is not taken for none" not_said none

# --- Programs from another directory (--from) ------------------------------

# Finding S8: what vouches for programs is the stamp ci/build-release.sh
# wrote in this checkout, never a file that lies beside them. Both refusals
# fail if `read_build_stamp` in ci/install-local.sh reads
# "$FROM/mimir-build.txt" again.
world
release 1
mkdir "$WORK/elsewhere"
cp "$REPO/target/release/mimir" "$REPO/target/release/mimir-hook" \
  "$REPO/target/release/mimir-third-party-licenses.txt" "$WORK/elsewhere/"
run --from "$WORK/elsewhere"
check "copies of the built programs are installed from another directory" ended_well
check "as the version that was built" runs_version "$BIN/mimir" 1

world
release 1
mkdir "$WORK/elsewhere"
program planted >"$WORK/elsewhere/mimir"
chmod 0700 "$WORK/elsewhere/mimir"
echo "hook planted" >"$WORK/elsewhere/mimir-hook"
printf 'commit %s\nbuilt_at 1\nmimir %s\nmimir-hook %s\n' "$COMMIT" \
  "$(sum "$WORK/elsewhere/mimir")" "$(sum "$WORK/elsewhere/mimir-hook")" \
  >"$WORK/elsewhere/mimir-build.txt"
run --from "$WORK/elsewhere"
check "programs that bring a stamp of their own are refused" refused
check "because they are not the ones built here" said "Prüfsumme anders"
check "and the home stays empty" is_empty "$H"
rm "$REPO/target/release/mimir-build.txt"
run --from "$WORK/elsewhere"
check "without a stamp of this checkout their own stamp counts for nothing" refused
check "and the home stays empty" is_empty "$H"

# Finding H5 of the review of 25 December 2026: the program in the other
# directory is exchanged once it was compared. Here the program itself does
# that when it is first asked something, which is after the comparison and
# before it puts anything in place. Fails if ci/install-local.sh runs or
# installs "$FROM/mimir" and not the copy it compared.
world
build 1
mkdir "$WORK/elsewhere"
cat >"$REPO/target/release/mimir" <<PROGRAM
#!/bin/sh
printf '%s\\n' "\$0" >>'$WORK/ran'
if [ "\$2" = form ]; then
  cp '$WORK/planted' '$WORK/elsewhere/mimir'
  echo 'hook planted' >'$WORK/elsewhere/mimir-hook'
fi
exec '$REAL_PROGRAM' "\$@"
PROGRAM
printf '#!/bin/sh\necho planted >>%s\n' "'$WORK/planted-ran'" >"$WORK/planted"
chmod 0700 "$WORK/planted" "$REPO/target/release/mimir"
stamp_build
checked whole
cp -p "$REPO/target/release/mimir" "$REPO/target/release/mimir-hook" \
  "$REPO/target/release/mimir-third-party-licenses.txt" "$WORK/elsewhere/"
run --from "$WORK/elsewhere"
check "a program that is exchanged after it was compared is not run" gone "$WORK/planted-ran"
check "the one that was compared is installed" ended_well
check "and nothing else" cmp -s "$REPO/target/release/mimir" "$BIN/mimir"
check "with its hook" holds "$BIN/mimir-hook" "hook 1"
check "nothing was run in the other directory" \
  [ "$(grep -c -F "$WORK/elsewhere/" "$WORK/ran")" = 0 ]
check "and no copy is left behind" \
  [ -z "$(find "$REPO/target" -maxdepth 1 -name 'install.*' -print -quit)" ]

# --- What the program is built from ----------------------------------------

# Finding S1 and its review (RC-2, RC-3). All of these fail without the
# lines `ci/third-party.sh --check` in ci/check.sh; the one about the
# release fails without that line in ci/build-release.sh. The made-up
# packages lie where cargo keeps fetched sources, below the home of this
# test.
crates_io='registry+https://github.com/rust-lang/crates.io-index'
# A lock in which the made-up crate depends on `planted`, and `planted` on
# what is named: <dependencies of planted...>
lock_with() {
  local dependency
  {
    printf 'version = 4\n\n[[package]]\nname = "made-up"\nversion = "0.0.0"\n'
    printf 'dependencies = [\n "planted",\n]\n'
    for dependency in "$@"; do
      printf '\n[[package]]\nname = "%s"\nversion = "1.0.0"\nsource = "%s"\n' \
        "$dependency" "$crates_io"
    done
    printf '\n[[package]]\nname = "planted"\nversion = "1.0.0"\nsource = "%s"\n' "$crates_io"
    if [ $# -gt 0 ]; then
      printf 'dependencies = [\n'
      printf ' "%s",\n' "$@"
      printf ']\n'
    fi
  } >"$REPO/Cargo.lock"
}
world
fake_cargo
build 1
planted="$H/.cargo/registry/src/index.crates.io-test/planted-1.0.0"
lock_with
run_script check.sh
check "a new package whose source is not fetched fails the check" [ "$STATUS" -ne 0 ]
check "because nobody read its licence" said "nobody has read their licence"
check "and the check says how to fetch it" said "cargo fetch --locked"
check "the list is not written without it either" \
  [ "$(clean "$REPO/ci/third-party.sh" >/dev/null 2>&1; echo $?)" = 1 ]
mkdir -p "$planted"
printf '[package]\nname = "planted"\nversion = "1.0.0"\nlicense = "MIT OR Apache-2.0"\n' \
  >"$planted/Cargo.toml"
run_script check.sh
check "a package that the list does not name fails the check" [ "$STATUS" -ne 0 ]
check "and the check says which list" said "THIRD-PARTY.md does not fit Cargo.lock"
clean "$REPO/ci/third-party.sh" >/dev/null 2>&1
run_script check.sh
check "with the list written anew the check is green" ended_well
check "the choice of a manifest is the first allowed licence" \
  grep -qxF '| planted | 1.0.0 | MIT OR Apache-2.0 | MIT |  |' "$REPO/THIRD-PARTY.md"

# What a package names for other systems only is not in the list, fetched
# or not; what it names for Linux is, and has to be fetched.
{
  printf '[package]\nname = "planted"\nversion = "1.0.0"\nlicense = "MIT OR Apache-2.0"\n'
  printf '\n[target."cfg(windows)".dependencies.only-windows]\nversion = "1"\n'
  printf '\n[target.\047cfg(not(target_os = "linux"))\047.dependencies]\n'
  printf 'elsewhere = { version = "1", package = "only-elsewhere" }\n'
} >"$planted/Cargo.toml"
lock_with only-elsewhere only-windows
run_script check.sh
check "packages for other systems change nothing" ended_well
check "and are not in the list" [ "$(grep -c 'only-' "$REPO/THIRD-PARTY.md")" = 0 ]
sed -i 's/cfg(windows)/cfg(unix)/' "$planted/Cargo.toml"
run_script check.sh
check "the same package named for Linux has to be fetched" said "only-windows 1.0.0"
check "and fails the check until it is" [ "$STATUS" -ne 0 ]

# A licence nobody allowed, also where the list was written with it: in the
# check, and before a release is stamped.
lock_with
printf '[package]\nname = "planted"\nversion = "1.0.0"\nlicense = "GPL-3.0-only"\n' \
  >"$planted/Cargo.toml"
run_script check.sh
check "a manifest that names another licence than the list fails the check" [ "$STATUS" -ne 0 ]
clean "$REPO/ci/third-party.sh" >/dev/null 2>&1
run_script check.sh
check "a licence that is not allowed fails the check, list or no list" [ "$STATUS" -ne 0 ]
check "and the check names the package" said "planted 1.0.0: GPL-3.0-only"
g add -A
g commit -q -m "a licence nobody allowed"
run_script build-release.sh
check "a release with such a package is not stamped" refused
check "and the build says why" said "planted 1.0.0: GPL-3.0-only"
check "no stamp lies there" gone "$REPO/target/release/mimir-build.txt"
{
  cat "$REPO/Cargo.lock"
  printf '\n[[package]]\nname = "from-git"\nversion = "1.0.0"\nsource = "git+https://example.org/x"\n'
} >"$WORK/lock"
mv "$WORK/lock" "$REPO/Cargo.lock"
run_script check.sh
check "a package that is not from crates.io fails the check" said "names a source that is not crates.io"

echo "install-stamps: $FAILS failed"
[ "$FAILS" -eq 0 ]
