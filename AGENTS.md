# AGENTS.md

## What this is

BitChord Desktop Revived (`bitchord`) is a native desktop music client in
Rust — `egui`/`eframe` 0.37 for the UI, `rodio`/`symphonia` for audio, an
opt-in `wgpu` renderer, embedded `wry` WebViews for sign-ins. It plays from
YouTube Music and the fork's own sources (JioSaavn, hi-res addons — lossless
FLAC and Dolby Atmos from their manifests), plays out to
AirPlay speakers, recognizes what's playing (a Shazam fingerprint port),
pairs with the phone apps (Mochy Link, BitChord LAN Connect), and has
Listen Together / jam sync through its own relay server (`server/`, a
Cloudflare Worker). Every label is localized: 23 languages, English the
source (`locales/`).

It is a **daughter fork of [ytm-rs](https://github.com/grapedjuice/ytm-rs)**
and a sister fork of
[BitChord-PC](https://github.com/TeamBitChord/BitChord-PC) —
the style of the fork has to match Bitchord-PC rather than ytm-rs.

most code comes from upstream, and new upstream commits get ported in
regularly. The fork's own features sit on top and must never be lost.

**Commit as:** `LoserDenji <loserdenji@proton.me>`

Work lands as a **pull request** when the user hands a GitHub token
(the message that starts the session, or the one that asks for the PR):
push a branch, open the PR against `main`, and never push to `main`
directly. Where github.com's own host is unreachable — the sandbox's
egress sometimes blocks it while the API answers (docs/sandbox.md has
the recipes) — the branch, its commits and the PR go through the REST
API's git data instead, the same PR-only flow. Without a token, work
is handed over as patches instead:
commit on top of the branch, then `git format-patch -1 <sha>` (applied
on the receiving end with `git am`). The token never goes into the
repo, the remote URL or a log line — use it inline in the push/pull
URL or as `git http.<url>.extraheader`, and never commit it. `gh`
takes the token as `GH_TOKEN` set in the same command as the call
(tool shells don't share exports) — never `gh auth login --with-token`
unless something truly feeds its stdin: it reads the token from
standard input, and headless with nothing arriving it waits, then
falls into the device-code web flow — either way the command hangs.
`gh` itself is optional on this host (bootstrap's install of it is
best-effort, and a session has started without it): everything it
would do goes through the REST API with the token as a header —
`curl -sL -H "Authorization: token $GH_TOKEN" https://api.github.com/…`
(`-L`: the job-log endpoint answers with a redirect) — pulls, reviews,
review and issue comments, check-runs and job logs alike, with the same
never-in-the-repo rule. A PR pushed with the
token runs the gates on GitHub Actions (see *Quick commands*): push,
then read the checks back that way rather than running them here.
One logical change per commit; lowercase prefixes (`feat:`, `fix:`, `perf:`,
`port:`, `docs:`). Ports read `port: <subject> (ytm-rs <short-sha>, #<PR>)`
— see the recent log.

---

## Session start (a small disk, kept between sessions)

The host keeps its `$HOME` between sessions — the toolchain,
`~/.cargo`'s registry cache and `~/gtk-local` may already be there — but
`gh` may be missing and the disk is small (~10 GB, a few GB free), so
nothing may be left growing in `target/`. Only the repo comes back
cleanly (via clone), so everything the environment needs lives in the
repo:

```bash
scripts/bootstrap.sh   # once per session, ~3–5 min: Rust (+ clippy), gh, ~/gtk-local
. scripts/env.sh       # in EVERY shell that builds or runs the app
```

`bootstrap.sh` runs in the foreground of its own command. Backgrounding it —
`nohup` or `&`, especially behind a `&&` chain — kills it with the tool
window and installs nothing (the backgrounding rule in docs/sandbox.md); a
half-installed toolchain is what a stalled session looks like.

Source `. scripts/env.sh` in **every** shell before building or testing, including
one-off commands; the disk is wiped, so a fresh shell has no toolchain or
`~/gtk-local`. Each shell also starts **outside the repo** (the workspace root),
so a build or test command is always the whole chain —
`cd <repo> && . scripts/env.sh && cargo …` — and a bare `cargo …` fails with
`command not found` (a toolchain that bootstrap just installed is not gone;
the chain was skipped). The sandbox is the same every time — don't probe it
(`which`, `ls` hunts, `pkg-config --exists`); `docs/sandbox.md` is the source
of truth. Do not install extra packages by hand — if a dependency is missing,
docs/sandbox.md is the source of truth. If you learn a new sandbox quirk or a
faster recipe, add it to docs/sandbox.md in the same commit.

---

## Quick commands

```bash
cargo check              # type-check — fast, needs no .so files
cargo check --tests      # also type-check the tests — the quick loop
cargo clippy --locked --all-targets -- -D warnings   # the lint gate; clippy comes with bootstrap
scripts/clippy.sh       # the same gate in this sandbox: cargo's own exec of clippy-driver is SIGKILLed here, so the gate rides a shell wrapper (docs/sandbox.md)
cargo test --no-run      # compile tests — needs the .so files from bootstrap
CARGO_PROFILE_TEST_DEBUG=false cargo test --locked -j1   # compile and run everything (without -j1 the sandbox OOM-kills the final crate's rustc's)
cargo test module_name:: # one module's tests
cargo build              # target/debug/bitchord — run it with env.sh sourced
```

The clippy gate above is the CI lint contract: `.github/workflows/check.yml`
runs it — and the tests, and the release builds, on all three desktops — on
every PR push. **Work handed over as a PR is verified there, not here**: the
user's standing instruction is to push and let GitHub Actions run the gates
(a local clippy or test on this host is a slow, disk-filling duplicate — a CI
round costs less than the toolchain time it saves). Read the runs back through
the API (`commits/<sha>/check-runs`, then the failing job's log) and fix what
they name. The local gate stands for the patch hand-over, which no CI run
follows, and for a warm quick check when one is already wanted.

A syntax slip is the one thing worth catching before the push, and a
parse-only pass finds it in seconds without building anything:
`rustc --edition 2024 --crate-type lib --emit=metadata src/<file>.rs` — its
unresolved-import errors are expected (it compiles the file alone); any
other `error: …` it prints (expected, unclosed, unterminated, …) is the
slip, named with its line.

The gate cannot bite a plain warning, though. The bin carries pre-existing
crate-level `#![allow(warnings)]` / `#![allow(clippy::all)]` (upstream debt,
`src/main.rs`), and a source-level allow outranks the command-line `-D` — the
gate passes even where rustc would warn. Exit 0 is still the hand-over
contract, but it is not proof a diff is warning-free: read your own hunks for
the warnings the allows swallow (unused imports, dead code, …). And to see
the root crate lint at all after a cold pass, touch `src/main.rs` first — a
module cfg'd out on this platform (say `src/native_windows/mod.rs` on Linux)
invalidates nothing — the relint prints `Checking bitchord` and takes ~30 s
on cached deps, while a `Finished` with nothing linted means exactly that.

The hand-over gate is **clippy + the test line above — never a full
`cargo build`**: `--all-targets` already type-checks the bin, the two
profiles the gate leaves behind fill about 5 GB of `target/`, and the
app's own link on top of them is what runs the disk out. Building the bin
is for actually launching it (docs/headless.md), not for verifying work.

Bootstrap installs the clippy component itself — the rustup `minimal` profile
alone doesn't carry it, and `cargo clippy` without it fails with a missing
component, which has stalled a session.

The Linux build's OpenSSL is vendored — `openssl = { features = ["vendored"] }`
for native-tls — and compiles from source in ~2 min (perl, cc and make are in
the image). Don't chase a system `libssl.so.3` or set `OPENSSL_DIR`/
`OPENSSL_NO_VENDOR` for it: nothing here needs them, and the detour has cost a
session before (docs/sandbox.md has the detail). One image quirk that does
need acting on: a system `libcrypto.a` can hijack the test link with
undefined `ZSTD_*` symbols — docs/sandbox.md has the fix (copy the vendored
archives into `~/gtk-local` and `cargo clean -p openssl-sys`).

CI and release builds pass `--locked`, so keep `Cargo.lock` in sync. Tests
that need the network, a signed-in account or `YTM_*` env vars are
`#[ignore]`d — plain `cargo test` is offline and hermetic; run one with
`cargo test -- --ignored <name> --nocapture` (several want `--release`).

The Advisories workflow (`.github/workflows/advisories.yml`, cargo-deny) fails
a PR on any RustSec advisory in `Cargo.lock`. A new advisory for a crate
already in the lock arrives with **no change to this repo**, so every local
gate can be green while that check is red — don't hunt the diff for it. Fix it
by bumping the crate (`cargo update -p <crate>`, the call without `--locked`
because it must write the lock; several versions of one crate in the lock
need the version too — illustratively, `cargo update -p zbus@5.19.0`, the
older of the two being left), and commit the lock. Never silence it with a
deny `ignore`.

`vendor/egui-prismglass` is the design-system crate at 0.5.0 (upstream git
`main`, rev `9950f3b`) — **0.5.0 is not on crates.io** (registry tops out at
0.4.1), so it is vendored like souvlaki and winit and wired through
`[patch.crates-io]`. Don't "update" it to a registry version, and don't bump
it by guesswork: check crates.io first (`curl -s
https://index.crates.io/eg/ui/egui-prismglass`), and while the registry
still lacks 0.5.x, an upgrade means copying the crate out of upstream git
(`https://github.com/kayoinreality/egui-prismglass`, crates/egui-prismglass
— src, fonts, a rewritten standalone Cargo.toml without the workspace
inheritance or the `[lints]`), then `cargo update -p egui-prismglass` (no
`--locked` on the first call — it must write the lock) and the clippy +
test gates. When 0.5.x publishes, drop the vendor for the registry dep.

---

## The other docs (loaded only on demand — read the one you need)

- `docs/sandbox.md` — the small-disk sandbox: what bootstrap installs, the
  OOM flag, the 9p filesystem, expected durations. Read at session start.
- `docs/repo-map.md` — which file owns what, plus the trap for new
  Settings sections. Read before exploring `src/`.
- `docs/headless.md` — running the app under Xvfb, screenshots, and the
  `YTM_SCRIPT` UI driver. Read before launching the app, shooting frames
  or scripting the UI.
- `docs/build.md` — system dependencies, the no-sudo details, and the CI
  contract (versions, packaging, updater). Read before touching CI,
  version bumps or packaging.
- `server/` has its own `AGENTS.md` — a separate crate; desktop cargo
  commands and CI never touch it.

---

## User-facing strings

Every label goes through `tr!("id")` (`src/i18n.rs`); `locales/en-US` is
the source and the fallback, `build.rs` embeds every language, and the
language is picked once at start — a Settings change applies next launch.
Placeholders are Fluent's: `tr!("id", count = n)`.

- Plain `cargo test` enforces it: every `tr!` id used in `src/` must be
  defined in en-US, every en-US id must be used, every language's `.ftl`
  must parse, and no language may carry a message en-US doesn't know.
- Don't translate the other 22 languages here — they're upstream ytm-rs's
  catalogs, ported in (see TRANSLATING.md). A fork-only string goes into
  `locales/en-US` alone; a string upstream also has is fixed upstream.
- `YTM_PSEUDO_LOCALE=1` shows every message accented, bracketed and longer:
  text still plain is text not yet translatable, cut-off text has too
  little room.
- What YouTube Music itself sends (titles, shelf names) is never
  translated — only the app's own words are.

---

## Porting from upstream ytm-rs

0. To read upstream history without paying for it in disk: clone shallow
   (`git clone --depth 1 https://github.com/grapedjuice/aeri.git` — the
   upstream repo ytm-rs was renamed aeri; the old `ytm-rs` URLs still
   redirect, but the checkout says aeri and its commits are the ones the
   port messages name), and only deepen as far as the log you need
   (`git fetch --deepen 100`, or `--unshallow` for all of it). `git log -S`
   on a shallow clone finds nothing — deepen first, then search.
1. Read the upstream diff: `git -C <ytm-rs> show <commit> -- src/`.
2. Never copy a whole file over the fork's version — the fork's files carry
   BitChord features upstream doesn't have. Apply the change surgically.
3. A cherry-pick's conflicts resolved to the upstream side is the classic
   way features get silently lost; when in doubt, keep the fork's hunk and
   re-apply upstream's change on top of it.
4. Upstream commits assume every *earlier* upstream commit is already in.
   When a ported change references something the fork doesn't have
   (`crate::backdrop`, `find::ListFind`, a struct field…), port the
   supporting piece too, never leave a stub.
5. Prefer commit messages like `fix/feat/port: <upstream message>`
   for hand-ported work; a bare cherry-pick with the upstream message is a
   sign the conflicts weren't resolved by hand.
6. `locales/` ports the same way — never hand-edit a language file here; a
   translation change belongs upstream (see *User-facing strings*).

---

## Porting from BitChord-PC

The sister fork is a TypeScript app (pnpm workspace), not Rust: a port means
re-creating the *look* in egui, not applying a diff. To read it without paying
for it in disk, clone it shallow — `git clone --depth 1
https://github.com/TeamBitChord/BitChord-PC.git` (~70 MB). Where the pieces
live:

- `app/src/shell/` — the player bar, the full-screen player, the quality badge
  (`QualityBadge.tsx`), the lyrics panel and every smaller player piece.
- `app/src/components/` — `Menu.tsx` (the contextual menu that morphs out of
  its trigger), `Dialog.tsx`, `Toaster.tsx`.
- `app/src/styles/tokens.css` — the springs (`--spring-hero/soft/close`) as
  CSS `linear()` stop tables, and `global.css` — the `@keyframes` the
  animations run under.
- `app/src/data/spotify/` + `app/src/playback/` — the Spotify canvas and the
  animated art download.

Port the timings 1:1 — read the seconds, the easing curves and the delays
straight out of their CSS (the `linear()` stops embed verbatim as `[f32; N]`
tables, read between the stops; the keyframes' percentages name the curve's
waypoints) and keep their glyph geometry (an svg's own viewBox and width/height
are the size it wears). Their interplay rules come along: what hides while
something else shows, what gates on Reduce motion (`motion-reduce:` classes),
what wins when two states meet. Commit messages read
`port: <subject> (BitChord-PC)`.

A port from either side lands on the fork's own carriers — egui idioms, not
DOM: animations go through `theme::speed()` (a zero is Reduce motion — land at
once, never stall), painter-range transforms (`arrive.rs` is the pattern) and
`ctx.data` state, never through a timer. Where egui can't express a piece of
theirs at the call sites (their anchor button hides under its menu; egui
callers paint their own buttons), take the nearest read and say so in the
commit.

Already ported: the now-playing flight (`fullScreenTransition`), the quality
wave and the Mixing ripple, the quality badge, the lyrics panel's Spotify
canvas (and its player reads the flat MP4s Spotify usually serves), the
quality-merge crossfade over 0.75 s, and the Addons search scope; the menu
morph once that PR lands.

---

## Porting from the Android app (TeamBitChord/BitChord)

The phone app is a Kotlin/Compose project, not CSS and not a diff either:
like BitChord-PC, a port re-creates the *look* in egui. Clone it shallow —
`git clone --depth 1 https://github.com/TeamBitChord/BitChord.git` (~150 MB;
delete it after reading, this disk is small). Where the pieces live:

- `app/src/main/java/com/music/bitchord/ui/components/floatingtabbar/` —
  the dock's engine: `FloatingTabBar.kt` (the inline/expanded fold, the
  shared-element morph, the tab enter/exit fade+blur) and
  `GlassSelectionPill.kt` (the selection pill's physics — travel, lift,
  squash, glass-to-flat hand-off — every constant named and tuned in
  liquid_glass_easy's terms).
- `app/src/main/java/com/music/bitchord/ui/components/GlassNavBar.kt` —
  how the app wires the dock: which tabs, the sizes, the standalone Search.
- `sharedUi/src/jvmSharedMain/kotlin/com/music/bitchord/ui/` — the player
  side (the `PlayerDock` the expanded player's artwork flies to).

Read the numbers straight out of the Kotlin (dp read as points, 1:1) and the
spring constants verbatim; `PillMotion` in `src/ui/dock.rs` is the pattern for
carrying their physics over. Commit messages read
`port: <subject> (BitChord)`.

Already ported: the dock, as the vertical sidebar (`src/ui/dock.rs`, the
`dock` sidebar style) — the fold (vertical only: it grows down its own
line, never sideways, and no item carries a label), the selection pill,
the drag scrub and the covers; the foot (the update's badge and Settings)
keeps its rows whatever the fold is doing; the divergences (hover instead
of scroll, Search/Home always visible with the page's own, pinned covers)
are listed at the top of that file; and the now-playing corner toggles'
selection circle (`src/ui/nowplaying.rs`, `CornerPill` under the
`corner_pill` shell) — the same `GlassPillMotion` on a two-segment trip,
minus the drag and the glass-to-flat hand-off, for the circle wears its
glass at rest.
---

## Porting from Sonora

[Sonora](https://github.com/sonorahq/sonora) is a GPUI Rust client, so a
port means re-creating the look in egui, not applying a diff. Read it without
paying for it in disk: clone shallow. Where the pieces live:

- `crates/views/src/screens/settings/` — its settings screens; `accounts.rs`
  is the streaming services page Settings › Music sources takes its layout
  from.
- `crates/views/src/shared/marks.rs` — the services' brand colours and which
  icon file each mark draws.
- `assets/icons/common/` — the icon files, with `LICENSE` naming what each
  mark is and where it comes from (the brand marks are Simple Icons, CC0).

The marks themselves are already flattened into `src/ui/marks.rs` by
`scripts/svg2marks.py` (see `docs/repo-map.md`): adding one means pointing
that script at a Sonora checkout and regenerating, never tracing an SVG by
hand.

---

## The fork's own behavior contracts

Deliberate divergences a port or a cleanup must not quietly take out
(they read like bugs if you don't know they're asked for):

- **Liquid for everything.** Every glass surface the material system builds
  (`ui/glass.rs`'s `tokens()`) wears `EdgeStyle::Beveled` — the classic
  Liquid Glass machined 3D rim — never 0.5's flat Prism hairline. The
  `every_material_wears_the_liquid_bevel` test in `ui/glass.rs` is the
  checklist: a new `Material` constructor that doesn't take the bevel fails
  it, not the UI. egui-prismglass 0.5 defaults the tokens' `edge` to
  `Beveled`, but the field is public and a preset or a port could set it —
  this is the contract that says it stays liquid.
- **Pages that wear no art sit on a static fill, not the animated
  background.** `shell::background` paints the Kawarp pass only where a
  page's own artwork is worn (`App::page_wears_art`: artist, album,
  playlist — and Now playing the track's); home, search and the rest are
  flat black (the theme's floor in light mode), with `page_line_color`
  matching. The idle backdrop over those pages never changes colour, and
  the per-frame pass over it was the homepage lag that only "disable
  heavy blur" used to hide.
- **A panel's backdrop blur is skipped where the page behind it is flat, and
  sampled — not streamed — where it can't have moved** (`glass.rs`'s two
  page flags, both mirrored by `shell::background`): a frost of one colour
  reads exactly as the fallback film, so the sidebar and the queue drawer
  don't pay for the grab pass there; and where the page stands still — no
  input, no motion under the panel, the background's own drift the only
  mover, bounded by its 100 ms tick — the frost serves the provider's
  captured composite back instead of re-running the grab and the blur
  pyramid (`vendor/egui-prismglass`'s `blur_glow`), the exact pixels the
  live pass would have produced over an unchanged page. The island,
  dialogs, menus and cards always keep their live blur.
- **The player island's frost is sampled, not streamed** (`island_glass.rs`):
  the pill re-reads the page under it only where that page can have moved —
  input this frame, the pill's own glide, a zoom or a new tint, the frames
  the bar wasn't drawn in (now playing over it, the window hidden), the
  background swelling with the music, the artwork crossfading to new art, the
  page's own input-less motions (a shelf's glide — a flick's coast, an arrow's
  page-on — or a thumbnail fading in; frames with no input event in them,
  landing on one that asks for no repaint) —
  and otherwise once every 100 ms, the drift's own pace; the blur and the
  upload are spared again when the read comes back the same. The readback
  path splits by what can leave the frame thread: the checksum, the blurs
  and the frost run on a worker thread of their own, over channels of plain
  bytes, while the GL operations stay on the frame thread's paint callbacks,
  the only place the context is current — the read itself, issued a frame
  ahead into a pack buffer (issuing it never stalls the render pipeline; a
  synchronous `read_pixels` waited for the whole queue on integrated GPUs,
  which was the browse pages' scrolling lag with the glass on), the map,
  taken only once a GL fence proves the DMA landed (never blocking, never
  half-written bytes), the copy off the mapped buffer, and the upload of the
  finished frost. All of it ran on every frame, on the frame thread, before,
  and was most of what the browse view cost; a port or a cleanup must not
  put the worker's work back on the frame thread, or the GL calls anywhere
  else.
- **Now playing's spectrum drops out the instant its close flight
  begins** (`nowplaying::overlay`): its strip is pinned to the sheet's
  foot and floored at 160 pt, so easing out over the 100 ms sink would
  tower over the 56 pt minibar pill the sheet collapses into. The rest
  of the close animation is untouched.
- **The lyrics screen's Spotify canvas is the artwork, not a frosted
  film behind the words.** `nowplaying::canvas_art` draws it in the
  artwork's own place — the sleeve column beside the lyrics, the
  centred artwork area behind them on narrow layouts — carried top to
  bottom, contain-fitted so the whole clip shows, aspect kept (never
  cropped, never stretched), decoded at the area's own width with no
  blur and no dimming, the sleeve's info, seek and transport layered
  over it and the still art standing down for it. BitChord-PC's
  `CanvasBackdrop` frosts its canvas behind the panel; a port of that
  piece must not quietly bring the frost back — the
  `the_canvas_fits_whole_and_keeps_its_shape` test in `nowplaying.rs`
  is the checklist for the fit.

---

## The listening history and the Recap

Every play is noted in `history.db` in the data folder (`src/history.rs`:
SQLite, written on its own thread from messages the UI sends, cleared and
exported from Settings › Storage). The Recap page reads it (`src/recap.rs`
works out the stats off the UI thread; `src/ui/recap*.rs` the page, its
four-slide story and the share cards; `src/raster.rs` turns the cards into
PNGs). The fork's own Home rows and recommendation signals
(`src/listening.rs`) are rows of the same file: plays and skips live only
there (`listening_signals` is the signals table, the liked songs through
the `songs` table), so nothing of the listening feature is stored as JSON —
a store from before the move is brought over on its first load, its plays
waiting in a `<scope>.pending.json` until their account is known and then
imported once. A change here must not quietly take the queries back into a
file, nor the recording out of `history.rs`. An account's plays carry its
`history_key` (`webmusic::Session::history_key`, a hash of the account's
datasyncId), `NULL` signed out; the queries filter by the same value. The
signals are keyed by the store's own scope (the SAPISID `scope_key`, `""`
signed out), which is what the files were named for — switching accounts
switches both.

`recently_played` answers from a cache (`listening.rs`), dropped by
`note_left`, `ban`, a real account switch (`set_account` — the same key
said again, which `sync_history` does every frame, keeps it), a landed
seed, a history clear (`history_cleared`) and expiring after a few seconds:
the hero asks for it every frame it shows (the greeting card's rows, the
deck's last track), and the query behind it walks the account's whole
history on the UI thread — that walk per frame was the first slide's
frame drops. A new asker on the frame path takes the cache, never the
query.

---

## Fixing PR review comments

- **Commit and push first.** CodeRabbit resolves its own threads once the
  fix lands in a push — resolve nothing by hand before that; a thread
  closed with no visible commit reads as if the comment was dismissed
  with no code change. GitHub-side comments that CodeRabbit does not own
  still need a reply-and-resolve after the fixing push.
- **CodeRabbit reviews on a free-tier quota.** Its check can come back
  `neutral` with "Review rate limited" instead of a review, and an
  `@coderabbitai review` comment posted inside the limit window sits
  unanswered too — that is the limit at work, not a lost ping, so don't
  keep posting them. The quota clears on its own (a matter of hours); one
  `@coderabbitai review` after it does re-reviews the newest head, and
  that confirming pass resolves the threads it finds fixed. Until then
  the PR waits on its review — the CI checks are independent of
  CodeRabbit and can go green in the meantime.
- **A PR whose branch has fallen behind main (mergeable: false) takes a
  merge of main into it, never a rebase.** The review threads anchor to the
  pushed commits; the merge keeps them, and the conflicts are resolved by
  hand like a port's: keep the fork's hunk and re-apply main's change on
  it, so neither feature is lost. Rewriting commits already pushed to the
  PR — splitting, reordering, amending, anything that force-pushes — is
  the same loss: GitHub re-anchors only the threads it can find again, so
  don't rewrite what a review has already sat on.
- **The same port carried by two open PRs (overlapping batches) takes its
  fixes on both branches** — each is reviewed on its own diff. When one
  of the two merges first, the survivor takes its merge of main, and each
  of the duplicated port's colliding hunks is resolved by hand: main's
  copy is the base — it carries the review round the branch's own copy
  never got — and every change that exists only on the branch in that
  hunk is re-applied on top of it, a review fix main lacks or any other
  branch-only edit, so neither side is lost. Watch the auto-merge for
  both-added duplicates (the same field, function or test added on both
  sides in different places): it keeps both, and the crate no longer
  compiles.
- **One logical change per commit.** Do not bundle unrelated fixes (for
  example a retry, a seek fix, a reopen fix and a lint allow) into one
  "resolve review" commit. Split by concern.
- **Merge only when everything is green.** The PR merges after every
  GitHub Actions check passes on the newest push and CodeRabbit's review
  has no open findings — never while a check is still running or a
  comment unanswered, and never by pushing to `main` instead.
- **Do not weaken tests or lints to pass the gate.** Do not add crate-level
  `#![allow(warnings)]` / `#![allow(clippy::all)]` / `#![allow(deprecated)]`
  to hide pre-existing diagnostics, and do not make a test skip just to make
  it pass. Fix the cause. If a lint is pre-existing upstream debt, document
  it and track it for removal instead of silencing the whole crate.

---

## Code style

**Match the surrounding code.** Follow the naming, structure and comment
style of the files you are touching. Don't reformat code you aren't
changing — no drive-by rewraps, no import sorting, no `cargo fmt` over
whole files. The diff should read as only the change that was asked for.

**Don't trade features for speed.** Keep every existing animation and
visual. A frame is only "spared" when nothing the listener sees is lost.

**Comments say why, not what.** A comment earns its line by explaining
something the code can't: the reason for a wait, a guard, a reorder.
Read like this:

```rust
// wait until the cover is in, otherwise the open spring jumps
let cover = app.cover_loaded(&song);

// paused while the player covers the page, so the bars stop eating frames
let playing = is_playing && !obscured;
```

Not like this:

```rust
/// NOTE: This function is responsible for retrieving the `cover` resource
/// and subsequently performing the initialization routine.
```

The second kind restates the code and rots the moment the code moves;
the first kind is the reason the line exists.
