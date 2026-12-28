#!/usr/bin/env bash
# Run the one list of Rust checks for this repository.
#
# Three callers start this script, and no other file holds the list:
#
#   - .husky/pre-commit, when a staged change touches Rust. It gives
#     --skip-audit.
#   - .husky/pre-push, for each push but one that only deletes refs. It gives
#     --full. In a step of issue-fleet it gives --only-audit.
#   - .github/workflows/ci.yml, for each pull request and each push to main. It
#     gives --full.
#
# Add a new check to this script, not to a caller. Only the three options can
# make the checks of two callers different.
#
# CLAUDE.md, "Checks in an issue-fleet Step", gives what a step runs instead.
#
# The Rust gates run cheapest-first so a run fails fast on the quickest check.
# A run with no option does the first five, and --full does all six:
#
#   1. cargo fmt --check  - formatting drift; no compile, so it is fastest.
#   2. cargo machete      - unused-dependency detector. Like fmt it compiles
#                           nothing (it parses Cargo manifests and sources), so
#                           it runs before clippy. Plain mode is used (not
#                           --with-metadata) so it never touches Cargo.lock; the
#                           crates with known false positives carry
#                           [package.metadata.cargo-machete] ignored entries.
#                           A non-zero exit means an unused dependency slipped
#                           into a manifest, which fails the run.
#   3. cargo audit        - crates of Cargo.lock with a known vulnerability. It
#                           compiles nothing, but it downloads the RustSec
#                           database. A new advisory must not fail a commit that
#                           changed no dependency, so the pre-commit hook skips
#                           it. The command has no option. .cargo/audit.toml
#                           holds the ignored advisories, so each caller ignores
#                           the same ones. Unmaintained, unsound and yanked
#                           crates only print: with --deny warnings, a push
#                           fails when a crate becomes unmaintained and nothing
#                           here changed. When cargo-audit is not installed, the
#                           run stops, because a skipped check reports the same
#                           result as a check that passed.
#   4. cargo clippy       - lints as hard errors. --all-targets covers tests/
#                           and benches/, where lints like
#                           unseparated_literal_suffix would otherwise slip
#                           through, and -D warnings turns every workspace lint
#                           into a hard error. --locked makes a Cargo.lock that
#                           does not match the manifests fail the run, and
#                           cargo does not rewrite it. Without --locked, CI
#                           rewrites the lock file in its checkout and passes,
#                           and then scripts/install-from-local.sh, which
#                           installs with --locked, fails on main.
#   5. cargo test         - the workspace test suite. Slowest, so it runs last;
#                           clippy's --all-targets has already compiled the test
#                           targets, so this pass is mostly incremental + run.
#                           It also uses --locked, for the same reason.
#                           --no-fail-fast runs each test target also after a
#                           target fails, so one run reports each failed target.
#                           Without it, cargo stops at the first failed target,
#                           and each later failure costs one more full run. The
#                           step still exits non-zero when a test fails.
#   6. cargo kani         - the proofs that the arithmetic kernels do not panic.
#                           Only --full runs them. They build the dependencies
#                           a second time with the compiler of Kani, and the
#                           first run downloads that compiler. CLAUDE.md, "Kani
#                           Proofs", gives the rules of a harness.
#
# The script reads the working tree of the repository that holds it, whatever
# the current directory of the caller is.
#
# Every cargo command runs through `without_git_environment`. Git exports GIT_
# variables into each hook, and every program that the hook starts inherits
# them. A test that runs `git init` in a temp repo then aims at THIS repo and
# can rewrite its index and branch. The helper removes the whole GIT_ prefix
# and never a list of names. The scrub is in this script and not in a caller,
# so each route to the checks gets it: the two hooks, CI, `git rebase --exec`,
# and `git bisect run`.
set -euo pipefail

readonly LOG_PREFIX="rust-checks:"

# The version of Kani that each machine runs. The script installs it when the
# machine has none or a different one, because two versions can give two
# verdicts. Before you change it, make sure that the release is 7 days old.
# The run stops when PATH still gives a different version after the install.
readonly KANI_VERSION="0.68.0"

# The release of Verus that each machine runs. The crate `vstd` of Cargo.toml
# comes from the same release, and the release runs the toolchain that
# rust-toolchain.toml names. Change the three together, and also the pins of Z3
# and the digests in install_verus. Before you change it, make sure that the
# release is 7 days old.
readonly VERUS_VERSION="0.2026.09.06.8dea4a2"

# Each crate that has a Kani harness. The test
# the_full_list_proves_each_crate_with_a_harness of repo-guards fails when a
# crate with a harness is not here, and when a crate here has no harness.
readonly KANI_CRATES=(
    ghrest
    gitrdun
    gsw
    ha
    hexfind
    ic
    krt
    subito
    termgfx
    tvfind
    whyslow
)

# Which checks this run does: all, full, skip-audit, or only-audit.
checks=all

usage() {
    echo "Usage: $0 [--full|--skip-audit|--only-audit] [-h|--help]"
    echo ""
    echo "Runs the Rust checks of this repository: cargo fmt, cargo machete,"
    echo "cargo audit, cargo clippy, and cargo test. The git hooks and CI run it."
    echo ""
    echo "Options:"
    echo "  --full        Run each check, then the Kani proofs (a push and CI)"
    echo "  --skip-audit  Run each check but cargo audit (the pre-commit hook)"
    echo "  --only-audit  Run cargo audit alone (a push of an issue-fleet step)"
    echo "  -h, --help    Show this help message"
    echo ""
    echo "If you give more than one of the first three options, the last one applies."
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -h | --help)
            usage
            exit 0
            ;;
        --full | --skip-audit | --only-audit)
            checks="${1#--}"
            shift
            ;;
        *)
            echo "$LOG_PREFIX unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

cd "$(dirname "$0")/.."

# shellcheck source=scripts/without-git-environment.sh
. scripts/without-git-environment.sh

# Run the audit, or stop with the install command when the tool is missing.
run_audit() {
    echo "$LOG_PREFIX running cargo audit (known vulnerabilities)"
    if ! command -v cargo-audit >/dev/null 2>&1; then
        echo "$LOG_PREFIX cargo-audit is not on PATH, and this run cannot skip the audit. Install it, then run the checks again:" >&2
        echo "    cargo install cargo-audit --locked" >&2
        exit 1
    fi
    without_git_environment cargo audit
}

# True when cargo-kani is on PATH and is the pinned version. The version line is
# `Kani Rust Verifier <version> (cargo plugin)`.
has_pinned_kani() {
    command -v cargo-kani >/dev/null 2>&1 &&
        [[ "$(without_git_environment cargo-kani --version)" == *" $KANI_VERSION "* ]]
}

# Run each Kani harness of the workspace, in one cargo command. One command
# builds each dependency one time. A command for each crate selects different
# features of the same dependency, and builds it again.
run_kani() {
    if ! has_pinned_kani; then
        echo "$LOG_PREFIX Kani $KANI_VERSION not found; installing it once (cargo install kani-verifier, then cargo kani setup)…"
        without_git_environment cargo install --locked --version "$KANI_VERSION" kani-verifier
        without_git_environment cargo kani setup
        if ! has_pinned_kani; then
            local found
            found="$(command -v cargo-kani || echo none)"
            echo "$LOG_PREFIX cargo installed Kani $KANI_VERSION, but PATH gives a different cargo-kani: $found" >&2
            echo "    Put the bin directory of cargo install (usually ~/.cargo/bin) first on PATH, then run the checks again." >&2
            exit 1
        fi
    fi

    local packages=() crate
    for crate in "${KANI_CRATES[@]}"; do
        packages+=(-p "$crate")
    done

    echo "$LOG_PREFIX running cargo kani -j --output-format terse ${packages[*]}"
    local started=$SECONDS
    without_git_environment cargo kani -j --output-format terse "${packages[@]}"
    echo "$LOG_PREFIX cargo kani took $((SECONDS - started)) s (build and proofs)"
}

if [[ "$checks" == only-audit ]]; then
    run_audit
    exit 0
fi

echo "$LOG_PREFIX running cargo fmt --all -- --check"
without_git_environment cargo fmt --all -- --check

echo "$LOG_PREFIX running cargo machete (unused dependency check)"
if ! command -v cargo-machete >/dev/null 2>&1; then
    echo "$LOG_PREFIX cargo-machete not found; installing it once (cargo install cargo-machete --locked)…"
    without_git_environment cargo install cargo-machete --locked
fi
without_git_environment cargo machete

if [[ "$checks" != skip-audit ]]; then
    run_audit
fi

echo "$LOG_PREFIX running cargo clippy --locked --all-targets --workspace -- -D warnings"
without_git_environment cargo clippy --locked --all-targets --workspace -- -D warnings

echo "$LOG_PREFIX running cargo test --locked --no-fail-fast --workspace (CLICOLOR_FORCE=1)"
# Git exports GIT_ variables into the hook, and every program that the hook
# starts inherits them. Rust spawns of this workspace shed the same variables
# through the crate `childenv`, and clippy makes its constructors mandatory.
# The runner is the only layer for code that other crates own, such as the
# build script of a dependency.
#
# CLICOLOR_FORCE=1 makes the `colored` crate paint whatever the run writes
# to. Without it, `colored` paints only when file descriptor 1 is a
# terminal, so a test that compares painted output against plain text
# passes in a redirected run and fails under a hand-typed commit, where the
# hook passes its terminal straight through. That is a deterministic result
# on a condition the test does not control, and it stays hidden until
# somebody commits from a terminal. Forcing the codes on makes the gate
# strictly stricter: such a test now fails on every commit. A test that
# asserts on rendered text must compare visible glyphs, through the
# `testcolor` crate — see "Colored Output in Tests" in CLAUDE.md.
#
# This does not defeat a tool that decides its own color output. A manual
# `colored::control::set_override` beats CLICOLOR_FORCE, so `gsw --no-color`
# and `seescc` under NO_COLOR still print plain text, and
# `testcolor::with_forced_ansi` still forces the codes on.
#
# COLORTERM=truecolor holds the other input of `colored` that comes from the
# environment. Each time `colored` formats a 24-bit color, it reads COLORTERM.
# If the value is not `truecolor` or `24bit`, it writes the nearest of the 16
# basic colors. `colored` gives no API to override this read. Thus a test that
# asserts on a 24-bit color passes in a terminal that sets COLORTERM, and fails
# in CI and in each terminal that does not set it. The first CI run found 8
# such tests in `gsw`.
without_git_environment env CLICOLOR_FORCE=1 COLORTERM=truecolor \
    cargo test --locked --no-fail-fast --workspace

if [[ "$checks" == full ]]; then
    run_kani
fi
