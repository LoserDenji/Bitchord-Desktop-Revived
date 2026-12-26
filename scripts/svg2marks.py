#!/usr/bin/env python3
"""Convert Sonora's streaming-service SVG marks into the BitChord marks table.

Reads the eight service SVGs out of a Sonora checkout, flattens their path
data (arcs included) into polylines in a letterboxed 0..1 square, and writes
a marks.rs with the data plus the fixed rendering code carried below.

Usage: svg2marks.py <sonora-checkout> <output.rs>

The output is a named file rather than a default under /tmp: a predictable
shared destination can be pointed elsewhere by another local user, and the
regeneration would happily write through it.
"""

import math
import os
import re
import sys

if len(sys.argv) != 3:
    sys.exit("usage: svg2marks.py <sonora-checkout> <output.rs>")
SONORA, OUT = sys.argv[1], sys.argv[2]
ICONS = os.path.join(SONORA, "assets", "icons", "common")

# (file, const, display name, brand colour) in Sonora's own ProviderMark order,
# minus YouTube Music — this app already plays from it. Tidal's mark is plain
# black or white, so it takes no colour of its own.
SERVICES = [
    ("spotify.svg", "SPOTIFY", "Spotify", "Some(Color32::from_rgb(30, 215, 96))"),
    ("subsonic.svg", "SUBSONIC", "Subsonic", "Some(Color32::from_rgb(255, 163, 26))"),
    ("plex.svg", "PLEX", "Plex", "Some(Color32::from_rgb(229, 160, 13))"),
    ("deezer.svg", "DEEZER", "Deezer", "Some(Color32::from_rgb(162, 56, 255))"),
    ("applemusic.svg", "APPLE_MUSIC", "Apple Music", "Some(Color32::from_rgb(250, 45, 72))"),
    ("tidal.svg", "TIDAL", "Tidal", "None"),
    ("jellyfin.svg", "JELLYFIN", "Jellyfin", "Some(Color32::from_rgb(0, 164, 220))"),
    ("soundcloud.svg", "SOUNDCLOUD", "SoundCloud", "Some(Color32::from_rgb(255, 85, 0))"),
]

TOKEN = re.compile(r"([MmLlHhVvCcSsQqTtAaZz])|(-?(?:\d*\.\d+|\d+\.?)(?:[eE][-+]?\d+)?)")


def tokenize(d):
    """A path's commands and numbers, in order."""
    out = []
    for cmd, num in TOKEN.findall(d):
        out.append(cmd if cmd else float(num))
    return out


def parse_viewbox(svg):
    m = re.search(r'viewBox="([^"]+)"', svg)
    if m:
        x, y, w, h = (float(v) for v in m.group(1).split())
        return x, y, w, h
    w = re.search(r'width="([\d.]+)"', svg)
    h = re.search(r'height="([\d.]+)"', svg)
    return 0.0, 0.0, float(w.group(1)), float(h.group(1))


def arc_to_cubics(a, b, rx, ry, rot_deg, large, sweep):
    """One SVG arc (endpoint parameterization) as <=90-degree cubic pieces."""
    if a == b:
        return []
    rx, ry = abs(rx), abs(ry)
    phi = math.radians(rot_deg)
    c, s = math.cos(phi), math.sin(phi)
    dx, dy = (a[0] - b[0]) / 2, (a[1] - b[1]) / 2
    x1p = c * dx + s * dy
    y1p = -s * dx + c * dy
    lam = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry)
    if lam > 1.0:  # the radii are too small: scale them up to fit
        scale = math.sqrt(lam)
        rx, ry = rx * scale, ry * scale
    numer = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    denom = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    k = math.sqrt(max(numer, 0.0) / denom) * (1 if large != sweep else -1)
    cxp, cyp = k * rx * y1p / ry, -k * ry * x1p / rx
    cx = c * cxp - s * cyp + (a[0] + b[0]) / 2
    cy = s * cxp + c * cyp + (a[1] + b[1]) / 2

    def theta(ux, uy, vx, vy):
        n = ux * vx + uy * vy
        d = math.hypot(ux, uy) * math.hypot(vx, vy)
        ang = math.acos(max(-1.0, min(1.0, n / (d or 1.0))))
        return -ang if ux * vy - uy * vx < 0 else ang

    def pt(t):
        e, f = math.cos(t), math.sin(t)
        return (cx + rx * c * e - ry * s * f, cy + rx * s * e + ry * c * f)

    def dtheta(t):
        return (-rx * c * math.sin(t) - ry * s * math.cos(t), -rx * s * math.sin(t) + ry * c * math.cos(t))

    th1 = theta(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    dth = theta((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if not sweep and dth > 0:
        dth -= 2 * math.pi
    elif sweep and dth < 0:
        dth += 2 * math.pi
    n = max(1, int(math.ceil(abs(dth) / (math.pi / 2))))
    delta = dth / n
    pieces, t, p0 = [], th1, a
    for _ in range(n):
        t1 = t + delta
        p1 = pt(t1)
        # control points along the arc's tangent, the usual 4/3 rule
        alpha = 4 / 3 * math.tan(delta / 4)
        d1 = dtheta(t)
        d2 = dtheta(t1)
        c1 = (p0[0] + alpha * d1[0], p0[1] + alpha * d1[1])
        c2 = (p1[0] - alpha * d2[0], p1[1] - alpha * d2[1])
        pieces.append((p0, c1, c2, p1))
        p0, t = p1, t1
    return pieces


STEPS = 12  # samples per curve; a 24-unit mark stays smooth past 100 px

NUMRE = re.compile(r"[+-]?(?:\d*\.\d+|\d+)(?:[eE][-+]?\d+)?")


def fix_arc_args(chunk):
    """One arc's argument run with its flags spaced apart: `0 00-.24` splits
    into flag 0, flag 0 and -.24, which a plain tokenizer reads as one number.
    A run may carry an arc's implicit repeats: every 7 arguments are one arc."""
    p, sets = 0, []

    def skip():
        nonlocal p
        while p < len(chunk) and chunk[p] in " \t\n\r,":
            p += 1

    while p < len(chunk):
        out = []
        for _ in range(3):  # rx, ry, rotation
            skip()
            m = NUMRE.match(chunk, p)
            assert m, f"arc radii at {chunk[p:]!r}"
            out.append(m.group(0))
            p = m.end()
        for _ in range(2):  # the flags: one digit each, however glued
            skip()
            assert p < len(chunk) and chunk[p] in "01", f"arc flag at {chunk[p:]!r}"
            out.append(chunk[p])
            p += 1
        for _ in range(2):  # x, y
            skip()
            m = NUMRE.match(chunk, p)
            assert m, f"arc endpoint at {chunk[p:]!r}"
            out.append(m.group(0))
            p = m.end()
        sets.append(" ".join(out))
    return " ".join(sets)


def fix_arcs(d):
    """A path with every arc's arguments space-separated, so the plain
    tokenizer never reads glued flags as one number."""
    out, i = [], 0
    while i < len(d):
        if d[i] in "Aa":
            out.append(d[i])
            i += 1
            j = i
            while j < len(d) and d[j] not in "MmLlHhVvCcSsQqTtAaZz":
                j += 1
            out.append(" " + fix_arc_args(d[i:j]) + " ")
            i = j
        else:
            out.append(d[i])
            i += 1
    return "".join(out)


def flatten(d):
    """A path's subpaths as point lists, in view-box units."""
    tokens = tokenize(fix_arcs(d))
    subpaths, cur = [], []
    x = y = sx = sy = 0.0
    i, prev, last_c2, last_q = 0, None, None, None

    def num():
        nonlocal i
        v = tokens[i]
        i += 1
        assert isinstance(v, float), f"expected a number, got {v!r}"
        return v

    def cubic(p0, c1, c2, p3):
        for j in range(STEPS + 1):
            t = j / STEPS
            u = 1 - t
            cur.append((
                u**3 * p0[0] + 3 * u * u * t * c1[0] + 3 * u * t * t * c2[0] + t**3 * p3[0],
                u**3 * p0[1] + 3 * u * u * t * c1[1] + 3 * u * t * t * c2[1] + t**3 * p3[1],
            ))

    def quad(p0, c, p2):
        for j in range(STEPS + 1):
            t = j / STEPS
            u = 1 - t
            cur.append((u * u * p0[0] + 2 * u * t * c[0] + t * t * p2[0],
                        u * u * p0[1] + 2 * u * t * c[1] + t * t * p2[1]))

    while i < len(tokens):
        if isinstance(tokens[i], float):
            # implicit repetition: the same command again, M's pairs turning
            # into linetos
            assert prev is not None, "a path starts with a number"
            C = prev.upper()
            rel = prev.islower()
            if C == "M":
                C = "L"
            assert C != "Z", "numbers follow a Z"
        else:
            cmd = tokens[i]
            i += 1
            rel, C = cmd.islower(), cmd.upper()
        if C == "Z":
            if cur:
                cur.append(cur[0])
                subpaths.append(cur)
                cur = []
            x, y = sx, sy
            last_c2 = last_q = None
        elif C == "M":
            if cur:
                subpaths.append(cur)
                cur = []
            nx, ny = num(), num()
            x, y = (x + nx, y + ny) if rel else (nx, ny)
            cur.append((x, y))
            sx, sy = x, y
            last_c2 = last_q = None
        elif C in "LHV":
            if C == "L":
                nx, ny = num(), num()
                x, y = (x + nx, y + ny) if rel else (nx, ny)
            elif C == "H":
                nx = num()
                x = x + nx if rel else nx
            else:
                ny = num()
                y = y + ny if rel else ny
            cur.append((x, y))
            last_c2 = last_q = None
        elif C in "CSQT":
            if C == "C":
                x1, y1, x2, y2, x3, y3 = (num() for _ in range(6))
                if rel:
                    x1, x2, x3 = x1 + x, x2 + x, x3 + x
                    y1, y2, y3 = y1 + y, y2 + y, y3 + y
                cubic((x, y), (x1, y1), (x2, y2), (x3, y3))
                last_c2, last_q, x, y = (x2, y2), None, x3, y3
            elif C == "S":
                x2, y2, x3, y3 = (num() for _ in range(4))
                if rel:
                    x2, x3 = x2 + x, x3 + x
                    y2, y3 = y2 + y, y3 + y
                # S reflects the last curve's second control only when that curve
                # was itself a cubic (C or S); after anything else it is the
                # current point
                r = (2 * x - last_c2[0], 2 * y - last_c2[1]) if last_c2 else (x, y)
                cubic((x, y), r, (x2, y2), (x3, y3))
                last_c2, last_q, x, y = (x2, y2), None, x3, y3
            elif C == "Q":
                x1, y1, x3, y3 = (num() for _ in range(4))
                if rel:
                    x1, x3 = x1 + x, x3 + x
                    y1, y3 = y1 + y, y3 + y
                quad((x, y), (x1, y1), (x3, y3))
                last_q, last_c2, x, y = (x1, y1), None, x3, y3
            else:  # T
                x3, y3 = num(), num()
                if rel:
                    x3, y3 = x3 + x, y3 + y
                # T reflects the last control only when that curve was a quad
                # (Q or T); after anything else it is the current point
                r = (2 * x - last_q[0], 2 * y - last_q[1]) if last_q else (x, y)
                quad((x, y), r, (x3, y3))
                last_q, last_c2, x, y = r, None, x3, y3
        else:  # A
            rx, ry, rot, large, sweep = num(), num(), num(), num(), num()
            x3, y3 = num(), num()
            if rel:
                x3, y3 = x3 + x, y3 + y
            for p0, c1, c2, p3 in arc_to_cubics((x, y), (x3, y3), rx, ry, rot, large, sweep):
                cubic(p0, c1, c2, p3)
            x, y = x3, y3
            last_c2 = last_q = None
        # what an implicit repetition of the numbers that follow continues as:
        # M's pairs turn into linetos, and Z is never repeated
        prev = ("l" if rel else "L") if C == "M" else (C.lower() if rel else C)
    if cur:
        subpaths.append(cur)
    return [p for p in subpaths if len(p) >= 3]


def simplify(points, tol=0.002):
    """A flattened ring with its near-straight runs collapsed (Douglas-Peucker):
    a mosaic of tiny squares needs its corners, not 12 samples of a side."""
    if len(points) < 4:
        return points

    def dp(a, b, idx):
        # the farthest point off the a-b chord, and how far
        best, at = 0.0, None
        ax, ay, bx, by = a[0], a[1], b[0], b[1]
        dx, dy = bx - ax, by - ay
        for j in idx:
            px, py = points[j]
            d = abs(dy * (px - ax) - dx * (py - ay)) / math.hypot(dx, dy) if (dx or dy) else math.hypot(px - ax, py - ay)
            if d > best:
                best, at = d, j
        if best <= tol or at is None:
            return []
        left = dp(a, points[at], [i for i in idx if i < at])
        right = dp(points[at], b, [i for i in idx if i > at])
        return left + [at] + right

    keep = dp(points[0], points[-1], list(range(1, len(points) - 1)))
    out = [points[i] for i in [0] + keep + [len(points) - 1]]
    return dedupe(out)


def dedupe(points):
    """A subpath without its doubled points: a curve starting where the move
    left the pen leaves two identical neighbors."""
    out = []
    for p in points:
        if not out or out[-1] != p:
            out.append(p)
    return out


def letterbox(points, vx, vy, vw, vh):
    """Into a centered 0..1 square, aspect kept (SVG's xMidYMid meet)."""
    s = 1.0 / max(vw, vh)
    ox = (1.0 - vw * s) / 2.0 - vx * s
    oy = (1.0 - vh * s) / 2.0 - vy * s
    return [(x * s + ox, y * s + oy) for x, y in points]


def fmt(v):
    # a float literal Rust takes: always one decimal at least, so 0 stays 0.0
    s = f"{v:.4f}".rstrip("0")
    return s + "0" if s.endswith(".") else s


HEADER = r"""//! The streaming services' marks: Sonora's own icon files, flattened into
//! polygons in a letterboxed 0..1 square and filled at whatever size a card
//! wears. Sonora credits the brand marks to Simple Icons (CC0) and its own
//! redraws; each mark stays the trademark of its owner and is drawn only to
//! point at that service.
//!
//! The geometry is `assets/icons/common` from
//! <https://github.com/sonorahq/sonora>, flattened by a one-off script (paths
//! and arcs sampled into polylines); regenerate it the same way if a mark
//! ever changes, never by hand.

use egui::{Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};

/// One point of a mark's flattened outline, in the letterboxed 0..1 square.
type Po = [f32; 2];

/// One streaming service as Settings draws it: its name, the brand colour its
/// mark fades to under the pointer (Tidal's mark is plain black or white, so
/// it takes the foreground instead), and its flattened mark.
pub(super) struct Service {
    pub name: &'static str,
    pub brand: Option<Color32>,
    mark: &'static [&'static [Po]],
}
"""

FOOTER = r"""
/// Every service the section lists, in Sonora's own page's order. A `static`,
/// not a `const`, so every read draws on the one table: `mark_at` keys its
/// mask cache by where the row's `Service` sits in this very instance, and a
/// `const` may be materialized anew at each of its uses.
pub(super) static SERVICES: &[Service] = &[
SERVICES_ROWS
];

/// The mark, `side_pt` points across with its top-left at `at`: a white-coverage
/// mask made once per size — one texel a screen pixel, so it stays sharp; only
/// the current scale's masks are kept, a new scale drops the old ones — and
/// tinted `color` as it paints.
pub(super) fn mark_at(ui: &Ui, at: Pos2, side_pt: f32, service: &Service, color: Color32) -> Rect {
    let ppp = ui.ctx().pixels_per_point();
    let side = (side_pt * ppp).round().max(16.0) as usize;
    // the service's index keys the cache, so two marks of one size never share it
    let idx = SERVICES.iter().position(|s| std::ptr::eq(s, service)).unwrap_or_default();
    type Masks = (f32, std::collections::HashMap<(usize, usize), TextureHandle>);
    let id = egui::Id::unique("streaming-service-mark");
    let cached = ui.ctx().data_mut(|d| {
        let (scale, masks) = d.get_temp_mut_or_default::<Masks>(id);
        if *scale != ppp {
            *scale = ppp;
            masks.clear();
        }
        masks.get(&(idx, side)).cloned()
    });
    let tex = cached.unwrap_or_else(|| {
        let t = ui.ctx().load_texture(format!("streaming-service-mark-{idx}"), mask(service.mark, side), TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Masks>(id).1.insert((idx, side), t.clone()));
        t
    });
    let rect = Rect::from_min_size(at, Vec2::splat(side_pt));
    ui.painter().image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), color);
    rect
}

/// The mark as white coverage, 4x4 samples a pixel, each inside by the
/// nonzero winding these marks fill with — the holes they draw (Spotify's
/// bars, Apple Music's beat cut-outs) stay see-through.
fn mask(mark: &'static [&'static [Po]], side: usize) -> ColorImage {
    let s = side as f32;
    const N: usize = 4;
    let pixels = (0..side * side)
        .map(|i| {
            let (px, py) = ((i % side) as f32, (i / side) as f32);
            let hits = (0..N * N)
                .filter(|j| {
                    let x = (px + ((j % N) as f32 + 0.5) / N as f32) / s;
                    let y = (py + ((j / N) as f32 + 0.5) / N as f32) / s;
                    inside(mark, x, y)
                })
                .count();
            Color32::from_white_alpha((hits * 255 / (N * N)) as u8)
        })
        .collect();
    ColorImage { size: [side, side], source_size: vec2(s, s), pixels }
}

/// Whether a point is inside by nonzero winding: the crossings a ray to its
/// right makes with every subpath's edges, counted with their direction.
fn inside(mark: &[&[Po]], x: f32, y: f32) -> bool {
    let mut winding = 0i32;
    for sub in mark {
        let n = sub.len();
        for i in 0..n {
            let (a, b) = (sub[i], sub[(i + 1) % n]);
            // the edge crosses the sample's height once, and to its right
            if (a[1] <= y) != (b[1] <= y) {
                let t = (y - a[1]) / (b[1] - a[1]);
                if a[0] + t * (b[0] - a[0]) > x {
                    winding += if b[1] > a[1] { 1 } else { -1 };
                }
            }
        }
    }
    winding != 0
}
"""


def main():
    rows, consts = [], []
    for fname, const, name, brand in SERVICES:
        svg = open(os.path.join(ICONS, fname)).read()
        # one file may carry many paths (Subsonic's swoosh is a mosaic of 35
        # layers, each a tiny shape at its own translate): the mark is their
        # union, so every one of them flattens in at its own place
        els = re.findall(r"<path\b[^>]*>", svg)
        assert els, f"{fname} has no path"
        vx, vy, vw, vh = parse_viewbox(svg)
        subs = []
        for el in els:
            d = re.search(r'\bd="([^"]+)"', el, re.S)
            assert d, f"{fname} has a path with no d"
            dx, dy = (0.0, 0.0)
            tf = re.search(r'transform="([^"]+)"', el)
            if tf:
                m = re.match(r"\s*translate\(([\d.\s,+-]+)\)\s*$", tf.group(1))
                assert m, f"{fname} carries a transform beyond translate: {tf.group(1)!r}"
                parts = m.group(1).replace(",", " ").split()
                dx = float(parts[0])
                dy = float(parts[1]) if len(parts) > 1 else 0.0
            subs.extend(letterbox([(x + dx, y + dy) for x, y in p], vx, vy, vw, vh) for p in flatten(d.group(1)))
        subs = [simplify(p) for p in subs]
        pts = sum(len(p) for p in subs)
        rows.append(f"    Service {{ name: \"{name}\", brand: {brand}, mark: &MARK_{const} }},  // {fname}: {len(subs)} shapes, {pts} points")
        consts.append("const MARK_%s: &[&[Po]] = &[" % const + "".join(
            "\n    &[" + ", ".join(f"[{fmt(x)}, {fmt(y)}]" for x, y in p) + "]," for p in subs) + "\n];")

    header, footer = HEADER, FOOTER
    file = header + "\n\n".join(consts) + "\n" + footer.replace("SERVICES_ROWS", "\n".join(rows))
    with open(OUT, "w") as f:
        f.write(file)
    print(f"wrote {OUT}: {len(rows)} services, {sum(len(c.splitlines()) for c in consts)} geometry lines")


main()
