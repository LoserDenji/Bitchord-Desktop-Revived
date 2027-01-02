# The small-disk sandbox

The hosted sandbox this repo is developed in keeps its `$HOME` between
sessions now (the toolchain, `~/.cargo`'s registry cache and `~/gtk-local`
carry over), on a small shared disk (~10 GB, with a few GB free at a
session's start). Treat the disk as the scarce thing it is: no `target/`
may be left growing, and a session that reads the disk near full cleans
up before starting. `gh` may or may not be installed — bootstrap's
install of it is best-effort (its checksum fetch can fail), and a
session has started without it; when it's missing, the REST API with
`curl` covers everything (see the top of AGENTS.md). The repo comes back
with the clone — which is why everything the environment needs lives in
the repo.

**The gates run on GitHub Actions, not here, for PR work**: pushing the
branch runs `.github/workflows/check.yml` (clippy; the tests and the
release builds on all three desktops) against the PR, and reading the
runs back through the API costs nothing. A local clippy or test is a
slow, disk-filling duplicate of what CI already does — the user's
standing instruction is to push and let CI run them, and to spend local
time only on the parse-only rustc pass described in AGENTS.md. The
patch hand-over (no token, no CI run) keeps the local gates.

## First commands of a session

```bash
git clone https://github.com/LoserDenji/Bitchord-Desktop-Revived.git bitchord && cd bitchord
./scripts/bootstrap.sh
. scripts/env.sh
```

One sanity check, then start working — `gh` isn't part of it (its install
is best-effort, and the REST API covers everything without it):

```bash
cargo --version && test -d ~/gtk-local/usr/lib/x86_64-linux-gnu/pkgconfig
```

Do NOT spend turns probing the environment (`which cargo`, `pkg-config
--exists`, hunting for GTK): the sandbox is deterministic and this file is
the truth.

## What bootstrap installs

- Rust via rustup, `--profile minimal`, into `~/.cargo`, plus the `clippy`
  component (the lint gate is part of every hand-over; the minimal profile
  alone doesn't carry it — a missing-component `cargo clippy` has stalled a
  session before). There is no `rust-toolchain.toml` pin in the repo — an
  earlier draft of this file said there was, and a session spent time
  looking for it — rustup's default stable is what CI and the gates run on.
- `gh` into `~/.local/bin` (env.sh puts it on PATH). There is no GitHub
  token in the sandbox **unless the user's message hands one over** — a
  session asked to push a PR comes with one (the PR flow at the top of
  AGENTS.md). With a token, pass it to gh as `GH_TOKEN` set in the same
  command as the call (`GH_TOKEN=<token> gh pr …`) and use it inline in
  push URLs; never save it into the repo, the remote in `.git/config`,
  or a log line. Do not `gh auth login --with-token` unless something truly
  feeds its stdin: it reads the token from standard input, and headless
  with nothing arriving it waits, then falls into the device-code web
  flow — either way the command hangs (a session lost
  several minutes to it). Without a token, any gh command
  that needs auth won't run: read-only lookups use the public REST API
  (`curl`, unauthenticated, 60 requests/hour); pushes and hand-off go
  through git itself — work is handed over as patches per the top of
  AGENTS.md, not through gh.
- `~/gtk-local`: the GTK/webkit/ALSA prefix extracted from
  `apt-get download` debs, with the `.so` symlink fixes and the stub `.pc`
  files. Nothing is installed system-wide; sudo is never used.

## Sandbox-specific gotchas (confirmed, not guesses)

- **github.com itself can be unreachable while its API and content hosts
  answer.** A session on the 2027-01 image saw `git clone` and `git push`
  to `https://github.com/…` time out (~130 s, "Could not connect to
  server") while `api.github.com` with the token, `codeload.github.com`
  and `raw.githubusercontent.com` all answered — and intermittently:
  roughly one call in five times out or answers `Bad credentials` with a
  VALID token, so every API call goes through a retry loop (eight tries,
  a few seconds apart) rather than being taken at face value. A timed-out
  *write* can still have landed: the ref or PR creation GitHub accepted
  fails on the blind retry with "reference already exists" / "A pull
  request already exists for…", so after any timed-out write, look the
  thing up first (GET the ref, list the branch's PRs) and retry only when
  the lookup says it never arrived — the "already exists" answer is the
  success it reports to be. Where github.com is unreachable:
  - the repo arrives as a tarball — but pinned to one base: fetch the
    exact SHA first (`GET /repos/…/git/ref/heads/main` answers HEAD's
    commit) and download the tarball for that same SHA, `curl -L
    https://codeload.github.com/LoserDenji/Bitchord-Desktop-Revived/tar.gz/<sha>`.
    Downloading `refs/heads/main`'s tarball first and the HEAD SHA later
    lets `main` advance between the two — the local edits then derive
    from the older snapshot while `base_tree` and the commit's parent sit
    on the newer HEAD, and uploading an edited file silently reverts the
    newer upstream changes to it in the PR. One SHA everywhere: the
    tarball, the `base_tree`, the parent. Extract it, `git init`,
    `git add .`, one commit to give the work a history to diff against;
  - a push goes through the REST API's git data instead of git: create a
    blob per changed file (`POST /repos/…/git/blobs`), a tree on the
    base's tree (`POST /repos/…/git/trees` with `base_tree`), a commit on
    the base (`POST /repos/…/git/commits`), the branch ref (`POST
    /repos/…/git/refs`), then the PR (`POST /repos/…/pulls`) — the same
    PR-only flow as the top of AGENTS.md, never touching `main` directly.
    A *deleted* file has no blob to upload: its tree entry is
    `{"path": …, "mode": "100644", "type": "blob", "sha": null}`, and it
    is that null-SHA entry which takes the path out of the `base_tree` —
    a tree of blobs alone leaves the deletion out of the PR entirely.
    A review round on a branch that already exists takes its commits on
    the branch's own head, not `main`'s (the review workflow at the
    "Fixing PR review comments" section of AGENTS.md): fetch the branch's
    HEAD (`GET /repos/…/git/ref/heads/<branch>`), make each new commit
    with that SHA as its parent and its tree as the `base_tree`, then
    update the ref in place (`PATCH /repos/…/git/refs/heads/<branch>`
    with the new SHA) — the branch and its PR are reused, no ref or PR is
    created again, and the review threads keep their anchors.
    The tarball and this route cost minutes, not the session.
- **`cargo test` OOMs on the final crate — at rustc, not just the linker.**
  The last crate starts two big rustc's at once (the bin and its test
  harness; ~1.7 GB each at default debuginfo) and the 4 GB sandbox kills
  one; the linker can go the same way. Test debuginfo off shrinks both, and
  `-j1` serializes the two rustc's (the deps are cached by then, so it
  costs seconds):

  ```bash
  CARGO_PROFILE_TEST_DEBUG=false cargo test --locked -j1
  ```

  `-j` is not part of cargo's fingerprints — the job count can change
  between runs without recompiling anything.

  If the dependencies are already built with debuginfo, relink only the
  final test crate without it:
  `CARGO_INCREMENTAL=0 cargo rustc --bin bitchord --profile test -- -C debuginfo=0`
  (the `-C` flag rides only that crate's rustc, so the dependency test
  profile's fingerprints stay untouched — `CARGO_PROFILE_TEST_DEBUG=false`
  on this command would flip the whole profile and rebuild the very deps it
  means to reuse; `CARGO_INCREMENTAL=0` keeps the relink's own codegen off
  the disk), and run `target/debug/build/bitchord/<hash>/out/bitchord-<hash>`
  directly — under `--profile test` that build out dir is where cargo leaves
  the binary, it is not installed as `target/debug/bitchord`.

  The durable alternative is `[profile.test] debug = false` in Cargo.toml
  (costs backtrace line info in tests). Never retry a killed link with
  debuginfo on.

  Extending `RUSTFLAGS` mid-session (say, adding ld's
  `-Wl,--no-keep-memory` to spare the link) recompiles the whole world —
  fingerprints include it — and on this disk that fills it outright; pick
  the flags once, before the first build.
- **The vendored OpenSSL builds fine — don't chase a system libssl.** The
  Linux build links OpenSSL compiled from source by `openssl-src`
  (Cargo.toml: `openssl = { features = ["vendored"] }`, for native-tls).
  Perl 5.40, gcc 14 and GNU make are all in the image, and the one-off
  vendored build costs ~2 min inside the first `cargo check`. A session
  has been spent hunting a system `libssl.so.3` and hand-setting
  `OPENSSL_DIR`/`OPENSSL_NO_VENDOR` — nothing here needs them; let it
  vendor and get on with it.
- **A system `libcrypto.a` can hijack the vendored one at the test link.**
  This cargo embeds the static lib a `cargo:rustc-link-lib` names into the
  rlib, resolving the name against its `-L` paths — and `env.sh` puts
  `-L /usr/lib/x86_64-linux-gnu` on the line. On an image that ships
  `libssl-dev`, that finds the *system* `libcrypto.a` (Debian builds it
  with zstd and comp enabled), so `openssl-sys` embeds it instead of the
  vendored build and `cargo test` dies at the bin's link with undefined
  `ZSTD_*` symbols — while `cargo clippy`/`cargo check` pass, because
  they never link. CI is unaffected (it runs without `env.sh`'s
  RUSTFLAGS). The fix that works without touching `env.sh`: copy the
  freshly built vendored archives into the prefix that is searched first —
  `out=$(ls -d target/debug/build/openssl-sys*/out target/debug/build/openssl-sys/*/out 2>/dev/null | head -n1); cp "$out"/openssl-build/install/lib/lib{crypto,ssl}.a ~/gtk-local/usr/lib/x86_64-linux-gnu/`
  — the two globs cover both build-dir layouts (cargo ≤1.8x's flat
  `openssl-sys-<hash>/out`, newer cargo's two-level `openssl-sys/<hash>/out`;
  the flat one alone matches nothing on the current toolchain); when several
  `out`s exist, pick one that has `openssl-build/install/lib` — both the dev
  and the test profile leave their own once both have run, so pick the
  freshest of those (the profile whose link just failed) — then
  `cargo clean -p openssl-sys` and rerun.

  On the current image the hijack is not hypothetical: `/usr/lib/x86_64-linux-gnu`
  ships `libcrypto.a`, so the first `cargo test` of a session hits it. Copy
  the archives as soon as the first build has produced them (the `cargo
  check` of a clippy gate is enough — the build script's `out` is there) and
  before the test profile reaches `openssl-sys`; started early enough, the
  test run embeds the vendored lib first time and no `cargo clean -p
  openssl-sys` is needed. Two traps: a `cargo clean`/build command that
  hangs on "Blocking waiting for file lock" is waiting on another cargo
  running — kill the waiting one, not the build; and a bootstrap rerun
  repairs `~/gtk-local` with `rm -f ./*.a`, deleting the copied archives —
  re-copy them after any bootstrap run that follows an openssl build.
- **The workspace filesystem is 9p.** File leases don't work on it, so the
  AppImage file-lease test can never pass here. That failure is the
  environment, not the code — skip it and note that in the PR.
- **APT package lists start empty, and sudo isn't available.** Plain
  `apt-get download` fails with "Unable to locate package". Bootstrap now
  creates a private apt state under `/tmp`, runs `apt-get update` there, and
  retries with the same options. To do it by hand:

  ```bash
  apt_state=$(mktemp -d)
  mkdir -p "$apt_state/lists/partial" "$apt_state/cache/archives/partial" "$apt_state/dpkg"
  : > "$apt_state/status"
  printf 'deb http://archive.ubuntu.com/ubuntu noble main universe\ndeb http://archive.ubuntu.com/ubuntu noble-updates main universe\n' > "$apt_state/sources.list"
  apt_get=(apt-get -o "Dir::State::lists=$apt_state/lists" -o "Dir::Cache=$apt_state/cache" \
    -o "Dir::State::status=$apt_state/status" -o "Dir::Etc::sourcelist=$apt_state/sources.list" \
    -o "Dir::Etc::sourceparts=-" -o "DPkg::Options::=--admindir=$apt_state/dpkg")
  "${apt_get[@]}" update
  "${apt_get[@]}" download <package>...
  ```

  Bootstrap writes `~/gtk-local/.bootstrap-ready` only after the prefix is
  complete; reruns always repair the `.so` links and stub `.pc` files.
- **The image as of 2026-12 is Debian 13 (trixie), not the Ubuntu noble the
  private-apt fallback above is written for** — and its system apt lists are
  already populated, so bootstrap's *first* `apt-get download` (deb.debian.org,
  trixie) succeeds and the fallback never runs; bootstrap takes about a minute.
  A future image with empty lists again may need the fallback's `sources.list`
  pointed at the distro it actually is. The system `libcrypto.a` hijack below
  is unchanged: trixie's image ships `/usr/lib/x86_64-linux-gnu/libcrypto.a`.
- **Some GTK .pc files need extra -dev debs.** The listed packages are only
  the direct ones; pkg-config also asks for private deps (mount, libselinux,
  libbrotli, graphite2, fontconfig's expat, …) whose .pc files live in
  `libmount-dev`, `libselinux1-dev`, `libblkid-dev`, `libsepol-dev`,
  `libbrotli-dev`, `libgraphite2-dev`, `libfontconfig-dev`, `libfribidi-dev`,
  `libthai-dev`, `libdatrie-dev`, `libexpat1-dev`, `libxft-dev`,
  `x11proto-dev`, `libjpeg-dev`, `libjpeg-turbo8-dev`, `libtiff-dev`, `libwebp-dev`,
  `libsharpyuv-dev`, `libdeflate-dev`, `liblzma-dev`, `libnghttp2-dev`,
  `libpsl-dev`, `libzstd-dev`, `libsqlite3-dev`, `libsysprof-capture-4-dev`
  and `shared-mime-info`. This image also lacks the runtime `.so` files the
  linker wants (`libgtk-3-0t64`, `libatk1.0-0t64`, `libatk-bridge2.0-0t64`,
  `libpango-1.0-0`, `libpangocairo-1.0-0`, `libcairo2`, `libcairo-gobject2`,
  `libharfbuzz0b`, `libgdk-pixbuf-2.0-0`, `libglib2.0-0t64`, `libdbus-1-3`,
  `libasound2t64`). Download them with the same private apt state, extract
  with `dpkg-deb -x <deb> ~/gtk-local/`, and re-run bootstrap to repair the
  symlinks.
- **Expected durations** (don't kill a command for being "slow"):
  bootstrap ~3–5 min; cold `cargo test --no-run` on the order of ten
  minutes; a cold `cargo clippy --all-targets` is the same order — run it
  detached with the recipe below too; `cargo check --tests` a couple of
  minutes after that. Never `cargo clean` to fix a slow build.
- **Every shell starts outside the repo, with no `cargo` on PATH.** The
  filesystem persists between shells; the working directory and PATH do not,
  and `env.sh` only fixes PATH after it is sourced *from inside the repo*.
  Neither do exports: a variable set in one command (`GH_TOKEN`, a toolchain
  flag) is gone in the next, so anything a command needs is set on its own
  command line.
  So a build or test command is always one chain —
  `cd <repo> && . scripts/env.sh && cargo …` — and a `cargo: command not
  found` in a shell that ran cargo fine before means the chain was skipped,
  not that the toolchain vanished (a session has lost time re-bootstrapping
  over exactly that). Backgrounding needs the same care: `cd` and `source`
  inside the backgrounded command, or a runner script that does both —
  a `nohup cargo … &` from the workspace root silently logs
  `command not found`.
- **The full test gate outlives a single command window.** Cold, it takes
  more than ten minutes; instead of retrying inline, run it detached and
  poll. On the 2026-12 image a `nohup … &` does not survive — the `nohup`'d
  shell is killed with the tool window that launched it (observed: an empty
  log, no status file, no process left) — so the gate goes through the
  session runner's own background-command mechanism, which keeps the
  process alive between commands and captures its output: remove a stale
  `/tmp/test.status` first, then submit
  `cd <repo> && . scripts/env.sh && CARGO_PROFILE_TEST_DEBUG=false cargo test --locked -j1; echo $? > /tmp/test.status`
  as one background command — the runner runs it through a shell of its
  own, so the whole cd/source/cargo sequence travels together — and read
  the output it captures between other work. (A plain `&` at the end of a
  tool command is not that mechanism: it backgrounds the whole
  `cd && … && cargo …` chain inside the tool window, and the chain dies
  with it, half-deleting whatever it was doing.) The captured output alone
  loses cargo's exit status — a run interrupted halfway reads as a
  finished one — which is why the chain still writes it to
  `/tmp/test.status`: 0 passes, nonzero fails, and a file still missing
  means the run is going or was interrupted. The last thing the gate runs
  is build.rs's own smoke binary
  (`Running macos/native_smoke.rs (target/debug/build/bitchord/<hash>/out/native_atmos-<hash>)`),
  which prints no `test result:` line of its own: the log ending right
  there is the run finishing normally, not a truncated one — check the
  status file, don't re-run the gate over it.
- **`target/debug/` comes without `deps/` and without `.fingerprint/` on
  this toolchain (cargo 1.101).** A finished pass leaves only `build/` and
  `incremental/` there, and unit freshness is tracked through
  `~/.cargo/.global-cache` (a SQLite file) — the missing directories are
  not a broken or half-pruned build. Trust the exit code, and prove the
  root crate linted by touching `src/main.rs` and relinting (`Checking
  bitchord`, ~30 s on cached deps; a module cfg'd out on this platform
  invalidates nothing); never `cargo clean` over it.
- **Reading egui's own source is the way to answer its API questions.** The
  doc comments don't cover the internals a UI port needs (what
  `Popup::show` does on close, whether `Painter::add` multiplies the
  opacity, `TSTransform`'s composition order). `cargo fetch --locked`
  downloads the crates' sources without building anything; they land in
  `~/.cargo/registry/src/*/egui-0.37.0` (and `emath`, `epaint` beside it),
  which a session can then read freely.
- **`cargo clippy` itself dies before its first crate — the sandbox SIGKILLs
  clippy-driver when cargo execs it directly.** The kill lands on cargo's very
  first act with the driver, its `-vV` probe
  (`error: process didn't exit successfully: …/clippy-driver …/rustc -vV
  (signal: 9, SIGKILL: kill)`), and every crate after it would go the same way.
  It is not OOM: `memory.events` is clean, the kernel log has no OOM lines,
  memory is free, and the exact probe command runs fine from a shell — only
  cargo's direct exec of the binary is killed. One shell layer between cargo
  and the driver is left alone, and clippy's lints come through it unchanged
  (`-D clippy::needless_return` implied by `-D warnings` — the flags ride
  along). `scripts/clippy.sh` is the gate through that wrapper:
  `cargo check --locked --all-targets` with `RUSTC_WORKSPACE_WRAPPER` set to a
  `/bin/bash` script that execs the real driver with `-D warnings` appended.
  The dependencies keep plain `cargo check` fingerprints — their tree is
  reused instead of rebuilt — and the result is the same gate
  `cargo clippy --locked --all-targets -- -D warnings` runs in CI. Do not
  chase memory or rerun `cargo clippy` bare here; it dies the same way every
  time.
- **A `cargo test` without the `-j1` (and `CARGO_PROFILE_TEST_DEBUG=false`)
  is a timeout, not a hang** — the two big rustc's on the final crate fit
  the sandbox only one at a time. A `cargo check` between edits is
  unaffected. (The `cargo::unused_dependencies` manifest warning about
  `tempfile` is the toolchain's, not the gate's — the lint gate passes with
  it.)
- **The disk is small; a session that builds starts by clearing what it can.**
  Safe to clear: stale `/tmp` entries that no running workflow uses (not
  `/tmp/profile` or `/tmp/shots` from docs/headless.md),
  `pip cache purge`, `npm cache clean --force`, `apt-get clean` where the
  user can run it, the browser tool caches (`~/.cache/ms-playwright`,
  `~/.cache/puppeteer` — over 1 GB together on one image),
  `~/.cargo/registry/cache` (the `.crate` tarballs — the sources are
  already extracted beside them in `registry/src`, so builds never read
  the tarballs again; ~150 MB), and
  `~/gtk-local/debs` — the `.deb` files bootstrap downloads are only read
  while the prefix is being built; once `~/gtk-local/.bootstrap-ready`
  exists a rerun skips the download wholesale, so the folder (~40 MB) is
  dead weight. A clippy pass and then a test pass leave about 5 GB of
  `target/` behind (both profiles coexist there; measured on the 10 GB
  image: 3.5 GB of `build/`, 1.7 GB of `incremental/`), on top of the
  toolchain and `~/gtk-local` — about 1.2 GB of disk left afterwards, so
  clear those caches first or a third pass fills the disk. If it does run
  out mid-session, `rm -rf target/debug/incremental` frees the 1.7 GB once:
  the dependency cache keeps its fingerprints, but incremental compilation
  is still on in both profiles, so the next workspace rebuild grows the
  cache right back — `CARGO_INCREMENTAL=0` on the later commands is what
  keeps the space reclaimed. Never free space by deleting `target/`
  mid-session: the rebuild costs more time than the space it frees. When
  the disk does fill, the test link can die before the OOM story even
  starts — `collect2: fatal error: ld terminated with signal 7 [Bus
  error]` is the linker's mmap failing on a full filesystem, not memory
  and not a broken binary: free the incremental cache and rerun with
  `CARGO_INCREMENTAL=0`. The 2026-12 image has less room than that math
  assumed (a 4.1 GB `/usr` before anything of the session's) *and* a
  transient platform job — a `tar -xzpf -` extraction run as the user —
  that takes ~3.5 GB for a minute or two and can ENOSPC a build in flight
  (`couldn't create a temp dir … No space left on device` at a crate's
  rmeta): that one frees itself, but ~2 GB of headroom does not cover it —
  a build with 2 GB free still dies when the extraction starts. Reserve
  the extraction's ~3.5 GB on top of the build's own room (start the gate
  with ~5.5 GB free, or accept that a build can die mid-flight through no
  fault of its own while the transient job runs) and rerun the gate, the
  built deps are still warm.
- Running the app for real (docs/headless.md) needs Xvfb, which isn't
  preinstalled either — fetch it the same way (apt-get download xvfb, its
  missing .so deps by `ldd`, into ~/gtk-local) or stick to
  `cargo check` / `cargo test`.

## If a runtime library is missing at launch

The loader names it: `apt-get download <the package that ships it>`,
`dpkg-deb -x` it into `~/gtk-local`, re-run the `.so` loop (the bootstrap
is idempotent — re-running the whole script also works).

The webkit runtime is the usual gap: launching the app wants the runtime
`.so` set (the `libgtk-3-0t64`, `libatk-bridge2.0-0t64`, pango/cairo/
harfbuzz/gdk-pixbuf/glib/dbus/asound rows above — not just the `-dev`
cutter the link needed), fetched the same private-apt way into
`~/gtk-local`. A session did exactly this with a script kept at
`/home/z/fetch-webkit-runtime.sh.keep` — outside the repo, so the wipe
took it, and only this recipe survived. Keep such scripts in `scripts/`
inside the repo: the repo is the one place that survives.

## Learned-something rule

Anything new about this sandbox (a missing package, a new workaround, a
timing) goes into this file in the same commit. The next session starts
from zero and only the repo survives.
