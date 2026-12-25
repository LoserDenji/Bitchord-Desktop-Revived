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
# The wrapper lives at a private, stable path inside the checkout's target/:
# private, so another local user cannot plant a script where cargo would exec it;
# stable, so the workspace crates' fingerprints (the wrapper's path is in them)
# hold across runs and a warm recheck stays warm; carried away by a cargo clean.
# It deliberately stays behind afterwards — two gates in one checkout share it,
# neither deleting it under the other's feet — and is installed by rename, so a
# gate already running never execs a half-written file while another rewrites it.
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
# the caller's own directory stays: a forwarded --manifest-path or a relative
# CARGO_TARGET_DIR must keep resolving the way the caller meant them — the
# script's contract (env.sh sourced first) already puts that in the checkout
repo=$(cd "$(dirname "$0")/.." && pwd) || exit 1
# every failure below stops before cargo runs anything
if ! mkdir -p "$repo/target"; then
  echo "scripts/clippy.sh: cannot create $repo/target" >&2
  exit 1
fi
wrap="$repo/target/clippy-gate-wrap.sh"
# written whole beside its place under a name only this run owns, then renamed
# in: an in-place write would leave the path empty or half-written for the length
# of the write — and two gates running in one checkout would write the same
# temporary over each other — while the rename keeps whatever a running gate
# execs a complete file
new="$wrap.new.$$"
if ! {
  echo '#!/bin/bash'
  printf 'exec %q "$@" -D warnings\n' "$driver"
} > "$new"; then
  echo "scripts/clippy.sh: cannot write $new" >&2
  exit 1
fi
if ! chmod +x "$new" || ! mv "$new" "$wrap"; then
  echo "scripts/clippy.sh: cannot install $wrap" >&2
  rm -f "$new"
  exit 1
fi
RUSTC_WORKSPACE_WRAPPER="$wrap" cargo check --locked --all-targets "$@"
