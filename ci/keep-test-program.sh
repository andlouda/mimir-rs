# shellcheck shell=bash
# Read by ci/check.sh and ci/build-test-program.sh after a build with test
# mode, from the root of the repository. Not a program of its own.
#
# Keeps target/debug/mimir, which was just built WITH test mode, as
# target/test-mode/mimir, the program the e2e scripts take. It has to hold
# the mark of the test interface (crates/mimir-ui/src/test_mode.rs, MARK):
# if it did not, the search of ci/build-release.sh and ci/build-preview.sh
# for that mark would find nothing in any program, with test mode or
# without.
TEST_MODE_MARK='mimir-test-interface-is-in-this-program'
if ! grep -a -q -F -e "$TEST_MODE_MARK" -- target/debug/mimir; then
  echo "target/debug/mimir was built with test mode and does not hold its mark ($TEST_MODE_MARK); the release and preview builds would not notice test mode in a program" >&2
  exit 1
fi
if [ -L target/test-mode ]; then
  echo "target/test-mode is a link; nothing is put there" >&2
  exit 1
fi
mkdir -p target/test-mode
for kept in mimir mimir-hook; do
  if [ -f "target/debug/$kept" ] && [ ! -L "target/debug/$kept" ]; then
    rm -f -- "target/test-mode/$kept.new"
    cp -- "target/debug/$kept" "target/test-mode/$kept.new"
    chmod 0755 -- "target/test-mode/$kept.new"
    mv -f -- "target/test-mode/$kept.new" "target/test-mode/$kept"
  fi
done
echo "test program: target/test-mode/mimir (with test mode; for e2e/ only, never for target/preview)"
