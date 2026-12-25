#!/usr/bin/env bash
# The clippy gate (`cargo clippy --locked --all-targets -- -D warnings`) in this
# sandbox: `cargo clippy` dies before its first crate — cargo execs clippy-driver
# directly (its -vV probe first, then every workspace crate) and the sandbox
# SIGKILLs exactly that; the same binary runs fine from a shell (docs/sandbox.md
# has the post-mortem). One shell layer between cargo and clippy-driver is left
# alone, and clippy's lints come through it unchanged.
#
# The `-D warnings` rides inside the wrapper, appended after the crate's own
# args: only the workspace's own crates see it, the way `cargo clippy -- -- …`
# passes its post-`--` flags, and the dependencies keep the fingerprints of a
# plain `cargo check` — their tree is reused rather than rebuilt.
#
# Source scripts/env.sh first, then run with no arguments:
#   . scripts/env.sh && scripts/clippy.sh
set -u
if [ -z "${RUSTFLAGS:-}" ]; then
  echo "scripts/clippy.sh: source scripts/env.sh first (RUSTFLAGS is unset)" >&2
  exit 1
fi
driver=$(rustup which clippy-driver 2>/dev/null || true)
if [ -z "$driver" ] || [ ! -x "$driver" ]; then
  echo "scripts/clippy.sh: clippy-driver not found — run scripts/bootstrap.sh first" >&2
  exit 1
fi
wrap=/tmp/clippy-gate-wrap.sh
{
  echo '#!/bin/bash'
  printf 'exec %q "$@" -D warnings\n' "$driver"
} > "$wrap"
chmod +x "$wrap"
# a fixed path, not mktemp: cargo hashes the wrapper path into the workspace
# crates' fingerprints, and a fresh one each run would recheck them every time
RUSTC_WORKSPACE_WRAPPER="$wrap" cargo check --locked --all-targets "$@"
rc=$?
rm -f "$wrap"
exit $rc
