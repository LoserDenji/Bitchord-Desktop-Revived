//! The player island's own glass: the page blurred under the pill, frost already mixed
//! in — kept out of the material system (glass.rs) because the island's backdrop is
//! the page itself, which only a read of the framebuffer can give. Sonora's bar surface
//! blurs what is behind it, pulls the blur's colours apart around their luma so they
//! come through the fill as a glow, and mixes most of the way toward the popover
//! colour. egui paints flat shapes and cannot re-filter what it has already drawn, so
//! on the OpenGL renderer (the one the app starts with) the pill's rect is read back
//! from the framebuffer whenever the page under it can have moved, blurred on the CPU
//! the way art.rs spreads covers, frosted here, and painted back — one frame behind,
//! which a blur hides. A page that hasn't moved keeps its last frost: the read, the
//! blur and the upload were most of what the browse view cost, and a still page asked
//! for them every frame (see [`REFRESH`]). The read itself runs a frame ahead through
//! a pack buffer now: `read_pixels` into a bound PBO returns before the driver's DMA
//! has finished, so the frame that issues it never waits for the render queue to
//! drain — a synchronous read stalled the whole pipeline on integrated GPUs, which was
//! the browse pages' lag with the glass on. The buffer is mapped in the next frame's
//! callback, by when the DMA has had a whole frame to land, and the frost drawn there
//! shows the page one frame behind, the same frame it always did. wgpu draws through
//! eframe's own render pass and offers no read of its target, and Settings ›
//! Appearance's heavy-blur switch turns the read off, so both leave the pill opaque
//! on the popover colour the way sonora's non-translucent bar stands. GPUI's own
//! `backdrop_blur` is the priciest thing sonora's renderer does per frame, and it
//! keeps the same kind of escape hatch.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::glow::HasContext as _;
use egui::{Color32, Rect};

/// How far the read reaches beyond the pill's edge, points: the kernel samples this
/// far around it, so its rim never has to smear whatever lies beside the pill — and
/// a patch past the frost's radius, so the full blur has room to run at any zoom.
const REACH: f32 = 24.0;
/// The blur's radius in points — sonora's bar frost (`BAR_BLUR`).
const RADIUS: f32 = 18.0;
/// How hard the frost pulls the blur's colours apart around their luma — sonora's
/// `BAR_SATURATION`: the saturation lets the colours under the fill come through as a
/// glow, so the bar still reads as glass.
const SATURATE: f32 = 1.8;
/// How far the frost mixes what passes under it toward the popover surface — sonora's
/// `BAR_FILL`, pulled in from seven tenths since this pill sits over the page raw (the
/// fork's window is never see-through at the OS, so no second wash runs under it).
const TINT: f32 = 0.5;
/// How long the last read stands while nothing else can have moved the page under
/// the pill. The frost's one slow mover of its own is the background's drift, a few
/// pixels a second — an 18-point blur shows no step between samples that far apart.
/// Everything faster (input, the pill's own glide, the page's own motions — a shelf
/// gliding it, a thumbnail fading in — the music's swell of the background, the
/// crossfade to new art, the frames the bar wasn't even drawn for) reads at full rate
/// instead of waiting this out; this only bounds the drift's frames.
const REFRESH: Duration = Duration::from_millis(100);

/// The pill's blurred backdrop: read back on the GL thread through a pack buffer,
/// blurred there, painted back by the same frame's draw callback.
#[derive(Default)]
pub struct Glass {
    /// The GL-side state, shared with the paint callbacks that touch GL: the ring of
    /// pack buffers, the frost texture and its draw program, and the read
    /// bookkeeping.
    state: Arc<Mutex<State>>,
    /// Whether reads happen at all: OpenGL only, since wgpu gives no read of the
    /// surface it renders into.
    gl: bool,
}

/// The GL side of the frost, all of it reachable only where the context is current.
#[derive(Default)]
struct State {
    /// Two pack buffers, alternated: one carries the read in flight while the other
    /// is being mapped for this frame's frost.
    pbo: [Option<eframe::glow::Buffer>; 2],
    /// Which buffer the next read is issued into.
    cur: usize,
    /// The read in flight: which buffer, and where and at what zoom it was taken.
    in_flight: Option<InFlight>,
    /// The frosted pill as a GL texture, re-filled in place; `None` until the first
    /// read lands, so the very first frames stand on the fill alone.
    frost: Option<eframe::glow::Texture>,
    /// The frost texture's allocated size, px — reallocated only when the pill's own
    /// pixel size changes (a zoom, a resize).
    frost_at: (usize, usize),
    /// The frost draw's program and vertex array, built on the first draw; `dead`
    /// when they could not be built, so the frost never draws.
    draw: Option<Draw>,
    dead: bool,
    /// What the last read read, kept to judge whether the next one can be spared.
    last: Option<Read>,
    /// The frame the pill was last drawn in: a gap since then (now playing over
    /// the bar, the window hidden) means whatever stands under it went unchecked.
    drawn: Option<u64>,
    /// The box blur's scratch, kept between the reads that come back changed.
    scratch: Scratch,
}

/// A read issued last frame, waiting for the callback that maps it.
struct InFlight {
    /// The pack buffer the DMA is filling.
    pbo: eframe::glow::Buffer,
    /// The read's own geometry, as the grab's fields carry it.
    w: usize,
    h: usize,
    /// The scale the read ran at, so the crop and the radius ride the same zoom the
    /// window draws with.
    ppp: f32,
    /// The pill's rect where the read was queued: the grab lands a frame later and
    /// the pill may have glided on, so the read is judged and recorded against where
    /// it was taken, not where the pill now stands.
    pill: Rect,
    /// The pill's top-left pixel within the read, so the crop follows it even where
    /// the screen's edges ate into the [`REACH`].
    at: (usize, usize),
}

/// The frost draw's program and vertex array.
struct Draw {
    program: eframe::glow::Program,
    vao: eframe::glow::VertexArray,
}

/// What the last grab read, kept to judge whether the next one can be spared.
struct Read {
    /// Where the pill stood when the read was taken, and at what zoom: a move or
    /// a zoom since reads anew.
    pill: Rect,
    ppp: f32,
    /// The frost's own colour that frame mixed in: a new one re-frosts the same pixels.
    tint: Color32,
    /// A checksum of the read's bytes, to spare the blur when they match.
    sum: u64,
    at: Instant,
}

/// The box blur's scratch, kept between frames: the blur runs only when a read comes
/// back changed, but each run allocated its three buffers afresh before.
#[derive(Default)]
struct Scratch {
    tmp: Vec<u8>,
    line: Vec<u8>,
    out: Vec<u8>,
}

impl Glass {
    /// `gl` says this run draws through OpenGL, the only renderer that can hand the
    /// framebuffer's own pixels back.
    pub fn new(gl: bool) -> Self {
        Self { gl, ..Default::default() }
    }

    /// Whether the page under the pill must be read again this frame. It can have
    /// moved when: input arrived (a scroll, a hover); the pill itself moved, the zoom
    /// changed or the frost's tint did; the bar wasn't drawn every frame since the
    /// last read (now playing was over it, the window hidden); the page moves at the
    /// frame's own pace (`full_rate`: the background swelling with the music, the
    /// crossfade to new art, the page's own input-less motions — a shelf's glide, a
    /// thumbnail's fade); or simply [`REFRESH`] elapsed since the last one, the
    /// drift's own pace — the frost's one slow mover none of the rest covers.
    fn reads_again(&self, ui: &egui::Ui, pill: Rect, ppp: f32, tint: Color32, full_rate: bool) -> bool {
        let s = self.state.lock().unwrap();
        // A gap since the pill was last drawn means whatever now stands under it was
        // never checked: now playing was over it, the window hidden, the pill away.
        let gap = s.drawn.is_none_or(|d| ui.ctx().cumulative_frame_nr() > d + 1);
        gap
            // A frame egui drew for input alone may still have changed the page under
            // the pill (a scroll, a hover's highlight); the frost never lags behind
            // what the user is doing.
            || ui.input(|i| !i.raw.events.is_empty())
            || full_rate
            || s.last.as_ref().is_none_or(|l| l.pill != pill || l.ppp != ppp || l.tint != tint)
            || s.last.as_ref().is_none_or(|l| l.at.elapsed() >= REFRESH)
    }

    /// Queue this frame's read, if the page under the pill can have moved, and let
    /// this frame's draw callback paint the frost from the last read that landed.
    /// Without GL or with heavy blur off, the caller paints the opaque popover
    /// surface. `Some(())` says the callbacks draw the frost themselves; `None`
    /// says the frost has nothing to show yet, and the caller stands the pill on its
    /// fill that frame.
    pub fn prepare(&mut self, ui: &egui::Ui, pill: Rect, on: bool, tint: Color32, full_rate: bool) -> Option<()> {
        if !on {
            // Drop the read in flight, the last read and the draw bookkeeping: turning
            // blur back on must not paint pixels from before it went off. The GL
            // objects are freed by the callback below, where the context is current —
            // enqueued only when there is a texture to free, so a frame that never
            // runs a callback (blur off draws no glass at all) still forgets the frost.
            let mut s = self.state.lock().unwrap();
            s.in_flight = None;
            s.last = None;
            s.drawn = None;
            s.dead = false;
            let drop_tex = s.frost.is_some();
            let state = self.state.clone();
            if drop_tex {
                let cb = eframe::egui_glow::CallbackFn::new(move |_info, painter| {
                    let gl = painter.gl();
                    let mut s = state.lock().unwrap();
                    if let Some(t) = s.frost.take() {
                        unsafe { gl.delete_texture(t) };
                    }
                    s.frost_at = (0, 0);
                });
                ui.painter().add(egui::PaintCallback { rect: pill, callback: Arc::new(cb) });
            }
            return None;
        }
        if !self.gl || pill.any_nan() || pill.width() < 40.0 || pill.height() < 20.0 {
            return None;
        }
        let ppp = ui.ctx().pixels_per_point();
        let read = self.reads_again(ui, pill, ppp, tint, full_rate);
        // A read still in flight must land even on a frame that issues none: the
        // ring would stall on it otherwise.
        let pending = self.state.lock().unwrap().in_flight.is_some();
        self.state.lock().unwrap().drawn = Some(ui.ctx().cumulative_frame_nr());
        // The read callback: consumes the read that landed (a frame after it was
        // issued, the DMA long done), frosts it into the texture, and issues the
        // next read into the other buffer of the ring — the issue itself is the only
        // GL cost on the read path now, and it never waits. A frame with neither a
        // read to issue nor one to land spares the callback wholesale.
        if read || pending {
            let state = self.state.clone();
            let cb = eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let gl = painter.gl();
                let saved = SavedGlState::capture(gl);
                {
                    let mut s = state.lock().unwrap();
                    consume(gl, &mut s, pill, tint);
                    if read {
                        issue(gl, &mut s, info.viewport_in_pixels(), pill, ppp);
                    }
                }
                saved.restore(gl);
            });
            let rect = pill.expand(REACH);
            ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(cb) });
        }
        let has_frost = self.state.lock().unwrap().frost.is_some();
        if !has_frost {
            return None;
        }
        // The draw callback: paints the frosted texture over the pill's own rect, in
        // the layer the painted image held — after the page's shadow, so the glass
        // still covers the shadow's interior, and ahead of the pill's own rim and
        // content.
        {
            let state = self.state.clone();
            let opacity = ui.opacity();
            let cb = eframe::egui_glow::CallbackFn::new(move |info, painter| {
                let gl = painter.gl();
                let screen = info.screen_size_px;
                let mut s = state.lock().unwrap();
                draw_frost(gl, &mut s, pill, ppp, screen, opacity);
            });
            ui.painter().add(egui::PaintCallback { rect: pill, callback: Arc::new(cb) });
        }
        Some(())
    }

    /// Free the pack buffers, the frost texture and the draw program. eframe hands
    /// the GL context back here while it's still current — the one moment the
    /// delete calls are legal.
    pub fn destroy(&mut self, gl: &eframe::glow::Context) {
        let mut s = self.state.lock().unwrap();
        unsafe {
            for b in s.pbo.iter_mut().flatten() {
                gl.delete_buffer(*b);
            }
            s.pbo = [None, None];
            s.in_flight = None;
            if let Some(t) = s.frost.take() {
                gl.delete_texture(t);
            }
            if let Some(d) = s.draw.take() {
                gl.delete_program(d.program);
                gl.delete_vertex_array(d.vao);
            }
        }
    }
}

/// The read that landed: map its pack buffer (the DMA had a whole frame to finish),
/// frost it into the texture when it came back changed, and record it where it was
/// taken. A map that fails, or a buffer the driver hands back empty, leaves the last
/// frost standing — a frame of stale blur beats a black pill out of zeroed bytes.
fn consume(gl: &eframe::glow::Context, s: &mut State, pill: Rect, tint: Color32) {
    let Some(f) = s.in_flight.take() else { return };
    let len = f.w * f.h * 4;
    unsafe {
        gl.bind_buffer(eframe::glow::PIXEL_PACK_BUFFER, Some(f.pbo));
        let ptr = gl.map_buffer_range(eframe::glow::PIXEL_PACK_BUFFER, 0, len as i32, eframe::glow::MAP_READ_BIT);
        let bytes = if ptr.is_null() {
            None
        } else {
            let bytes = std::slice::from_raw_parts(ptr, len).to_vec();
            gl.unmap_buffer(eframe::glow::PIXEL_PACK_BUFFER);
            Some(bytes)
        };
        gl.bind_buffer(eframe::glow::PIXEL_PACK_BUFFER, None);
        // A driver that mapped nothing back, or handed back all zero bytes, keeps the
        // frame's frost standing rather than paint a black pill out of it.
        let Some(rgba) = bytes else { return };
        if rgba.iter().all(|&v| v == 0) {
            return;
        }
        let sum = fnv1a(&rgba);
        let same = s.last.as_ref().is_some_and(|l| same_as(l, f.pill, f.ppp, tint, sum));
        if !same {
            let grab = Grab { rgba, w: f.w, h: f.h, ppp: f.ppp, pill: f.pill, at: f.at };
            if let Some(img) = blurred(grab, pill, tint, &mut s.scratch) {
                upload(gl, s, &img);
            }
        }
        s.last = Some(Read { pill: f.pill, ppp: f.ppp, tint, sum, at: Instant::now() });
    }
}

/// Whether the landed read matches the last one — the same pixels, at the same place,
/// for the same frost — so its blur and its upload can be spared.
fn same_as(last: &Read, pill: Rect, ppp: f32, tint: Color32, sum: u64) -> bool {
    last.pill == pill && last.ppp == ppp && last.tint == tint && last.sum == sum
}

/// Issue the next read into the ring's free buffer: the read returns as soon as it is
/// queued, the driver's DMA fills the buffer while the rest of the frame draws, and
/// the callback a frame later maps it — by then the DMA has long landed, so the map
/// itself never waits either.
fn issue(gl: &eframe::glow::Context, s: &mut State, vp: egui::epaint::ViewportInPixels, pill: Rect, ppp: f32) {
    if vp.width_px <= 0 || vp.height_px <= 0 {
        return;
    }
    let pbo = match s.pbo[s.cur] {
        Some(b) => b,
        None => unsafe {
            match gl.create_buffer() {
                Ok(b) => {
                    s.pbo[s.cur] = Some(b);
                    b
                }
                Err(_) => return,
            }
        },
    };
    unsafe {
        gl.bind_buffer(eframe::glow::PIXEL_PACK_BUFFER, Some(pbo));
        gl.buffer_data_size(eframe::glow::PIXEL_PACK_BUFFER, (vp.width_px * vp.height_px * 4) as i32, eframe::glow::STREAM_READ);
        gl.read_pixels(
            vp.left_px,
            vp.from_bottom_px,
            vp.width_px,
            vp.height_px,
            eframe::glow::RGBA,
            eframe::glow::UNSIGNED_BYTE,
            eframe::glow::PixelPackData::BufferOffset(0),
        );
        gl.bind_buffer(eframe::glow::PIXEL_PACK_BUFFER, None);
    }
    // The pill's corner in the read, in the same whole-pixel rounding the viewport
    // was clamped with, so the crop rides the screen's edges.
    let at = (
        ((pill.left() * ppp).round() as i32 - vp.left_px).max(0) as usize,
        ((pill.top() * ppp).round() as i32 - vp.top_px).max(0) as usize,
    );
    s.in_flight = Some(InFlight { pbo, w: vp.width_px as usize, h: vp.height_px as usize, ppp, pill, at });
    s.cur ^= 1;
}

/// One grab of the page under the pill: the mapped bytes and where they were taken.
struct Grab {
    /// RGBA, rows bottom-up the way GL reads them, the pill's rect expanded by
    /// [`REACH`].
    rgba: Vec<u8>,
    w: usize,
    h: usize,
    /// The scale the read ran at, so the crop and the radius ride the same zoom the
    /// window draws with.
    ppp: f32,
    /// The pill's rect where the read was queued.
    pill: Rect,
    /// The pill's top-left pixel within the read.
    at: (usize, usize),
}

/// A sampled FNV-1a over the read's bytes: every second pixel whole, all four of its
/// bytes — still a fraction of the blur it spares. A change the frost could show
/// spans whole rows of the read (a row's highlight, a page's art) and lands in any of
/// its channels; one narrower than the stride is narrower than the blur's own radius
/// and invisible in it anyway.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes
        .chunks_exact(4)
        .step_by(2)
        .fold(0xcbf29ce484222325, |sum, px| {
            px.iter().fold(sum, |sum, &b| (sum ^ u64::from(b)).wrapping_mul(0x100000001b3))
        })
}

/// The grab frosted down to the pill's rect: two box passes, the saturation and the
/// popover tint, then the pill's own rounded rim as the alpha, premultiplied the way
/// the draw blends it. `None` when nothing lies under the pill to frost, so the
/// caller stands the pill on its fill that frame.
fn blurred(g: Grab, pill: Rect, tint: Color32, s: &mut Scratch) -> Option<egui::ColorImage> {
    let w = ((pill.width() * g.ppp).round() as usize).max(1);
    let h = ((pill.height() * g.ppp).round() as usize).max(1);
    // The room the read still has past the pill on every side: the screen's clamps can
    // eat into `REACH`, and whole-pixel rounding moves the edges by one either way, so
    // the blur may only sample this far past the rim — a kernel wider than the room
    // clamps at the read's edge and smears what lies beside the pill into it.
    let (ox, oy) = g.at;
    let room = ox.min(oy).min(g.w.saturating_sub(ox + w)).min(g.h.saturating_sub(oy + h));
    if room == 0 {
        // Nothing to sample past the pill: stand on the fill this frame.
        return None;
    }
    let rad = ((RADIUS * g.ppp).round() as usize).max(1).min(room);
    // The grab is spent with its blur: it runs in place on the read itself.
    let mut rgba = g.rgba;
    box_blur(&mut rgba, g.w, g.h, rad, s);
    box_blur(&mut rgba, g.w, g.h, rad, s);
    // The rim's radius rides the pill's height, kept inside it like the fill's own.
    let r = ((pill.height() / 2.0 * g.ppp).round()).min(w as f32 / 2.0).max(1.0);
    let (tr, tg, tb) = (tint.r() as f32, tint.g() as f32, tint.b() as f32);
    let mut img = egui::ColorImage::new([w, h], vec![Color32::TRANSPARENT; w * h]);
    // The crop's corner came with the read, so a clamp at the screen's foot shifts it
    // instead of drifting off the pill.
    for y in 0..h {
        // The grab's rows run bottom-up; the image runs top-down.
        let sy = g.h - 1 - (oy + y);
        for x in 0..w {
            let i = (sy * g.w + ox + x) * 4;
            // Sonora's bar frost: the blurred page's colours are pulled apart around
            // their luma, so they glow through the fill, and the popover surface is
            // mixed in over them, so the pill keeps its contrast over bright art.
            let (c0, c1, c2) = (rgba[i] as f32, rgba[i + 1] as f32, rgba[i + 2] as f32);
            let luma = 0.299 * c0 + 0.587 * c1 + 0.114 * c2;
            let glow = |c: f32| (luma + (c - luma) * SATURATE).clamp(0.0, 255.0);
            let frost = |c: f32, t: f32| glow(c) * (1.0 - TINT) + t * TINT;
            let qx = (x as f32 + 0.5 - w as f32 / 2.0).abs() - (w as f32 / 2.0 - r);
            let qy = (y as f32 + 0.5 - h as f32 / 2.0).abs() - (h as f32 / 2.0 - r);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let k = ((0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u32;
            let prem = |c: u8| ((c as u32 * k) / 255) as u8;
            img.pixels[y * w + x] = Color32::from_rgba_premultiplied(
                prem(frost(c0, tr).round() as u8),
                prem(frost(c1, tg).round() as u8),
                prem(frost(c2, tb).round() as u8),
                k as u8,
            );
        }
    }
    Some(img)
}

/// The frost drawn over the pill's rect: one textured quad, scissored to the pill,
/// with the rounded rim's alpha already baked into the pixels — egui's viewport is
/// the callback's rect, so it is reset to the whole framebuffer the way the blur
/// provider's composite does it, and `gl_FragCoord` carries true window pixels.
fn draw_frost(gl: &eframe::glow::Context, s: &mut State, pill: Rect, ppp: f32, screen: [u32; 2], opacity: f32) {
    let Some(tex) = s.frost else { return };
    if s.dead {
        return;
    }
    if s.draw.is_none() && !build_draw(gl, s) {
        s.dead = true;
        return;
    }
    let Some(d) = s.draw.as_ref() else { return };
    // The pill's rect in framebuffer pixels, bottom-left the way GL addresses them.
    let x = (pill.left() * ppp).round() as i32;
    let y = (screen[1] as f32 - pill.bottom() * ppp).round() as i32;
    let w = (pill.width() * ppp).round() as i32;
    let h = (pill.height() * ppp).round() as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let saved = SavedGlState::capture(gl);
    unsafe {
        gl.viewport(0, 0, screen[0] as i32, screen[1] as i32);
        // The quad never rasterizes past the pill: the frost texture's edges must not
        // smear across the screen, which a fullscreen triangle over unclamped UVs would.
        gl.enable(eframe::glow::SCISSOR_TEST);
        gl.scissor(x, y, w, h);
        gl.enable(eframe::glow::BLEND);
        gl.blend_equation(eframe::glow::FUNC_ADD);
        gl.blend_func(eframe::glow::ONE, eframe::glow::ONE_MINUS_SRC_ALPHA);
        gl.use_program(Some(d.program));
        let loc = |name: &str| gl.get_uniform_location(d.program, name);
        gl.uniform_2_f32(loc("u_origin").as_ref(), x as f32, y as f32);
        gl.uniform_2_f32(loc("u_size").as_ref(), w as f32, h as f32);
        gl.uniform_1_f32(loc("u_opacity").as_ref(), opacity);
        gl.active_texture(eframe::glow::TEXTURE0);
        gl.bind_texture(eframe::glow::TEXTURE_2D, Some(tex));
        gl.uniform_1_i32(loc("u_frost").as_ref(), 0);
        gl.bind_vertex_array(Some(d.vao));
        gl.draw_arrays(eframe::glow::TRIANGLES, 0, 3);
    }
    saved.restore(gl);
}

/// Build the frost draw's program and vertex array: one fullscreen triangle, the
/// fragment mapping framebuffer pixels onto the frost texture's own top-down rows.
fn build_draw(gl: &eframe::glow::Context, s: &mut State) -> bool {
    let version = eframe::egui_glow::ShaderVersion::get(gl);
    let header = format!("{}\n", version.version_declaration());
    let defines = if version.is_new_shader_interface() {
        "#define FRAG frag_color\n#define TEX texture\n"
    } else {
        "#define FRAG gl_FragColor\n#define TEX texture2D\n"
    };
    unsafe {
        let Ok(program) = gl.create_program() else { return false };
        let mut shaders = Vec::new();
        for (kind, src) in [
            (eframe::glow::VERTEX_SHADER, format!("{header}{defines}{VERTEX}")),
            (eframe::glow::FRAGMENT_SHADER, format!("{header}{defines}{FROST_FRAGMENT}")),
        ] {
            match gl.create_shader(kind) {
                Ok(shader) => {
                    gl.shader_source(shader, &src);
                    gl.compile_shader(shader);
                    if !gl.get_shader_compile_status(shader) {
                        log::warn!("island frost draw: {}", gl.get_shader_info_log(shader));
                        gl.delete_shader(shader);
                        gl.delete_program(program);
                        return false;
                    }
                    gl.attach_shader(program, shader);
                    shaders.push(shader);
                }
                Err(_) => {
                    gl.delete_program(program);
                    return false;
                }
            }
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            log::warn!("island frost draw: {}", gl.get_program_info_log(program));
            gl.delete_program(program);
            return false;
        }
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }
        let Ok(vao) = gl.create_vertex_array() else {
            gl.delete_program(program);
            return false;
        };
        s.draw = Some(Draw { program, vao });
    }
    true
}

/// The fullscreen triangle the frost draws through — no attributes, the three
/// positions derived from the vertex id the way the background's grid is.
const VERTEX: &str = r#"
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
"#;

/// The frosted texture sampled at the pill's rect, premultiplied out and scaled by
/// the surface's own opacity, so the pill's fading flights keep their fade.
const FROST_FRAGMENT: &str = r#"
precision mediump float;
uniform sampler2D u_frost;
uniform vec2 u_origin;
uniform vec2 u_size;
uniform float u_opacity;
void main() {
  vec2 uv = (gl_FragCoord.xy - u_origin) / u_size;
  // The frost's rows run top-down; the framebuffer's, bottom-up.
  uv.y = 1.0 - uv.y;
  vec4 c = TEX(u_frost, uv);
  FRAG = vec4(c.rgb * u_opacity, c.a * u_opacity);
}
"#;

/// The frost into its texture, re-filled in place; a pill that changed its own pixel
/// size (a zoom, a resize) reallocates it first.
fn upload(gl: &eframe::glow::Context, s: &mut State, img: &egui::ColorImage) {
    let (w, h) = (img.width(), img.height());
    let bytes = unsafe { std::slice::from_raw_parts(img.pixels.as_ptr().cast::<u8>(), w * h * 4) };
    unsafe {
        let tex = match s.frost {
            Some(t) => t,
            None => match gl.create_texture() {
                Ok(t) => {
                    gl.bind_texture(eframe::glow::TEXTURE_2D, Some(t));
                    for (p, v) in [
                        (eframe::glow::TEXTURE_MIN_FILTER, eframe::glow::LINEAR),
                        (eframe::glow::TEXTURE_MAG_FILTER, eframe::glow::LINEAR),
                        (eframe::glow::TEXTURE_WRAP_S, eframe::glow::CLAMP_TO_EDGE),
                        (eframe::glow::TEXTURE_WRAP_T, eframe::glow::CLAMP_TO_EDGE),
                    ] {
                        gl.tex_parameter_i32(eframe::glow::TEXTURE_2D, p, v as i32);
                    }
                    s.frost = Some(t);
                    t
                }
                Err(_) => return,
            },
        };
        gl.bind_texture(eframe::glow::TEXTURE_2D, Some(tex));
        if s.frost_at == (w, h) {
            gl.tex_sub_image_2d(
                eframe::glow::TEXTURE_2D,
                0,
                0,
                0,
                w as i32,
                h as i32,
                eframe::glow::RGBA,
                eframe::glow::UNSIGNED_BYTE,
                eframe::glow::PixelUnpackData::Slice(Some(bytes)),
            );
        } else {
            gl.tex_image_2d(
                eframe::glow::TEXTURE_2D,
                0,
                eframe::glow::RGBA8 as i32,
                w as i32,
                h as i32,
                0,
                eframe::glow::RGBA,
                eframe::glow::UNSIGNED_BYTE,
                eframe::glow::PixelUnpackData::Slice(Some(bytes)),
            );
            s.frost_at = (w, h);
        }
    }
}

/// One box-blur pass, horizontal then vertical over RGBA with edge-clamped windows, a
/// running sum per line so a frame's cost doesn't scale with the radius — art.rs
/// blurs a cover once per track, this runs whenever a read comes back changed. Two
/// passes read as the wide Gaussian the glass asks for.
fn box_blur(px: &mut [u8], w: usize, h: usize, r: usize, s: &mut Scratch) {
    if w < 2 || h < 2 {
        return;
    }
    let n = (2 * r + 1) as u32;
    s.tmp.resize(px.len(), 0);
    s.line.resize((w.max(h) + 2 * r) * 4, 0);
    s.out.resize(h * 4, 0);
    let (tmp, line, out) = (&mut s.tmp, &mut s.line, &mut s.out);
    for y in 0..h {
        // A row padded with its own edge pixels, summed as the window slides.
        pad(line, &px[y * w * 4..(y + 1) * w * 4], r);
        slide(&mut tmp[y * w * 4..(y + 1) * w * 4], line, w, r, n);
    }
    for x in 0..w {
        // The same pass down the columns the horizontal one wrote.
        pad_col(line, tmp, w, h, x, r);
        slide(out, line, h, r, n);
        for i in 0..h {
            let d = (i * w + x) * 4;
            px[d..d + 4].copy_from_slice(&out[i * 4..i * 4 + 4]);
        }
    }
}

/// A line of `count` pixels into the middle of the padded buffer, its first and last
/// pixel repeated to either side, so windows clamp at the edges.
fn pad(line: &mut [u8], src: &[u8], r: usize) {
    line[r * 4..r * 4 + src.len()].copy_from_slice(src);
    let count = src.len() / 4;
    for i in 0..r {
        line[i * 4..i * 4 + 4].copy_from_slice(&src[..4]);
        line[(r + count + i) * 4..(r + count + i) * 4 + 4].copy_from_slice(&src[src.len() - 4..]);
    }
}

/// The same padding for a column of `tmp`, read out strided.
fn pad_col(line: &mut [u8], tmp: &[u8], w: usize, h: usize, x: usize, r: usize) {
    for i in 0..h {
        let s = (i * w + x) * 4;
        line[(r + i) * 4..(r + i) * 4 + 4].copy_from_slice(&tmp[s..s + 4]);
    }
    for i in 0..r {
        let first = x * 4;
        line[i * 4..i * 4 + 4].copy_from_slice(&tmp[first..first + 4]);
        let last = ((h - 1) * w + x) * 4;
        line[(r + h + i) * 4..(r + h + i) * 4 + 4].copy_from_slice(&tmp[last..last + 4]);
    }
}

/// The running-sum walk over one padded line: output `x` averages the window at it,
/// then the window slides one over by adding the pixel past its end and dropping its
/// first.
fn slide(out: &mut [u8], line: &[u8], count: usize, r: usize, n: u32) {
    let mut sum = [0u32; 4];
    for x in 0..2 * r + 1 {
        for c in 0..4 {
            sum[c] += line[x * 4 + c] as u32;
        }
    }
    for x in 0..count {
        for c in 0..4 {
            out[x * 4 + c] = (sum[c] / n) as u8;
        }
        if x + 1 < count {
            for c in 0..4 {
                sum[c] += line[(x + 2 * r + 1) * 4 + c] as u32;
                sum[c] -= line[x * 4 + c] as u32;
            }
        }
    }
}

/// The full GL state the frost's callbacks perturb: the bound pack buffer, viewport,
/// scissor box + enable, blend enable + the separate func and equation, the active
/// texture unit with the `TEXTURE_2D` binding on it, the bound program and the
/// bound VAO. Captured before, restored after, so egui's paint pass finds what it
/// left — the same list the blur provider saves.
struct SavedGlState {
    pack_buffer: Option<eframe::glow::Buffer>,
    viewport: [i32; 4],
    scissor_box: [i32; 4],
    scissor_enabled: bool,
    blend_enabled: bool,
    blend_src_rgb: i32,
    blend_dst_rgb: i32,
    blend_src_alpha: i32,
    blend_dst_alpha: i32,
    blend_equation_rgb: i32,
    blend_equation_alpha: i32,
    active_texture: i32,
    texture_2d_unit0: Option<eframe::glow::Texture>,
    program: Option<eframe::glow::Program>,
    vao: Option<eframe::glow::VertexArray>,
}

impl SavedGlState {
    fn capture(gl: &eframe::glow::Context) -> Self {
        unsafe {
            let mut viewport = [0_i32; 4];
            gl.get_parameter_i32_slice(eframe::glow::VIEWPORT, &mut viewport);
            let mut scissor_box = [0_i32; 4];
            gl.get_parameter_i32_slice(eframe::glow::SCISSOR_BOX, &mut scissor_box);
            // Read texture unit 0's binding: make it active first, restore the active
            // unit after — the same dance the blur provider's save does.
            let active_texture = gl.get_parameter_i32(eframe::glow::ACTIVE_TEXTURE);
            gl.active_texture(eframe::glow::TEXTURE0);
            let texture_2d_unit0 = gl.get_parameter_texture(eframe::glow::TEXTURE_BINDING_2D);
            gl.active_texture(active_texture as u32);
            Self {
                pack_buffer: gl.get_parameter_buffer(eframe::glow::PIXEL_PACK_BUFFER_BINDING),
                viewport,
                scissor_box,
                scissor_enabled: gl.is_enabled(eframe::glow::SCISSOR_TEST),
                blend_enabled: gl.is_enabled(eframe::glow::BLEND),
                blend_src_rgb: gl.get_parameter_i32(eframe::glow::BLEND_SRC_RGB),
                blend_dst_rgb: gl.get_parameter_i32(eframe::glow::BLEND_DST_RGB),
                blend_src_alpha: gl.get_parameter_i32(eframe::glow::BLEND_SRC_ALPHA),
                blend_dst_alpha: gl.get_parameter_i32(eframe::glow::BLEND_DST_ALPHA),
                blend_equation_rgb: gl.get_parameter_i32(eframe::glow::BLEND_EQUATION_RGB),
                blend_equation_alpha: gl.get_parameter_i32(eframe::glow::BLEND_EQUATION_ALPHA),
                active_texture,
                texture_2d_unit0,
                program: gl.get_parameter_program(eframe::glow::CURRENT_PROGRAM),
                vao: gl.get_parameter_vertex_array(eframe::glow::VERTEX_ARRAY_BINDING),
            }
        }
    }

    fn restore(&self, gl: &eframe::glow::Context) {
        unsafe {
            gl.bind_buffer(eframe::glow::PIXEL_PACK_BUFFER, self.pack_buffer);
            gl.viewport(self.viewport[0], self.viewport[1], self.viewport[2], self.viewport[3]);
            gl.scissor(self.scissor_box[0], self.scissor_box[1], self.scissor_box[2], self.scissor_box[3]);
            set_enabled(gl, eframe::glow::SCISSOR_TEST, self.scissor_enabled);
            set_enabled(gl, eframe::glow::BLEND, self.blend_enabled);
            gl.blend_func_separate(
                self.blend_src_rgb as u32,
                self.blend_dst_rgb as u32,
                self.blend_src_alpha as u32,
                self.blend_dst_alpha as u32,
            );
            gl.blend_equation_separate(
                self.blend_equation_rgb as u32,
                self.blend_equation_alpha as u32,
            );
            gl.active_texture(eframe::glow::TEXTURE0);
            gl.bind_texture(eframe::glow::TEXTURE_2D, self.texture_2d_unit0);
            gl.active_texture(self.active_texture as u32);
            gl.use_program(self.program);
            gl.bind_vertex_array(self.vao);
        }
    }
}

/// Enable or disable a GL capability to match a saved boolean.
fn set_enabled(gl: &eframe::glow::Context, capability: u32, enabled: bool) {
    unsafe {
        if enabled {
            gl.enable(capability);
        } else {
            gl.disable(capability);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One egui pass over a shared context, with `events` as the frame's input.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, mut f: impl FnMut(&egui::Ui)) {
        let mut out = ctx.run_pass(egui::RawInput { events, ..Default::default() }, |ctx| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("island"), egui::UiBuilder::new().max_rect(rect));
            f(&ui);
        });
        // No renderer sits under the test's pass to apply its texture deltas; an
        // unhandled one panics in its own drop.
        out.textures_delta.clear();
    }

    fn pill() -> Rect {
        Rect::from_min_size(egui::pos2(100.0, 700.0), egui::vec2(668.0, 64.0))
    }

    /// A grab as the read that landed would hand it over: a flat page under a
    /// pill-sized patch of screen with room for the blur on every side.
    fn grab() -> Grab {
        Grab { rgba: vec![77u8; 716 * 112 * 4], w: 716, h: 112, ppp: 1.0, pill: pill(), at: (24, 24) }
    }

    fn glass(last: Option<Read>, drawn: Option<u64>) -> Glass {
        Glass { state: Arc::new(Mutex::new(State { last, drawn, ..Default::default() })), gl: false }
    }

    /// The first frame has nothing to stand on: it reads.
    #[test]
    fn the_first_frame_reads() {
        let ctx = egui::Context::default();
        frame(&ctx, vec![], |ui| {
            assert!(glass(None, None).reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// A page that can't have moved — no input, the pill where it was, the last read
    /// fresher than the refresh — keeps its frost.
    #[test]
    fn a_still_page_between_refreshes_keeps_its_frost() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(drawn));
            assert!(!g.reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// Input may have moved the page under the pill (a scroll, a hover), so it reads.
    #[test]
    fn input_in_the_frame_reads_the_page_again() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![egui::Event::PointerMoved(egui::pos2(1.0, 1.0))], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(drawn));
            assert!(g.reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// The pill's own glide, a zoom and a new tint all change what the frost would show.
    #[test]
    fn a_moved_pill_a_new_zoom_or_a_new_tint_reads_again() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(drawn));
            let moved = Rect::from_min_size(egui::pos2(110.0, 700.0), pill().size());
            assert!(g.reads_again(ui, moved, 1.0, Color32::WHITE, false), "the pill's glide");
            assert!(g.reads_again(ui, pill(), 2.0, Color32::WHITE, false), "a zoom");
            assert!(g.reads_again(ui, pill(), 1.0, Color32::BLACK, false), "a new tint");
        });
    }

    /// Frames the bar wasn't drawn in (now playing over it, the window hidden) left
    /// whatever now stands under it unchecked, so the pill reads again when it returns.
    #[test]
    fn a_frame_the_bar_was_not_drawn_in_reads_again() {
        let ctx = egui::Context::default();
        let mut away = 0;
        frame(&ctx, vec![], |ui| away = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |_| {});
        frame(&ctx, vec![], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(away));
            assert!(g.reads_again(ui, pill(), 1.0, Color32::WHITE, false));
        });
    }

    /// The background's drift is slow enough that the frost only samples it at the
    /// refresh; the swell of the music is not, and keeps the full rate.
    #[test]
    fn the_drifts_pace_and_the_swell_judge_the_refresh() {
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |ui| {
            let read = |at: Instant| Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at };
            let stale = glass(Some(read(Instant::now() - REFRESH)), Some(drawn));
            assert!(stale.reads_again(ui, pill(), 1.0, Color32::WHITE, false), "a read older than the refresh");
            let fresh = glass(Some(read(Instant::now() - REFRESH + Duration::from_millis(5))), Some(drawn));
            assert!(!fresh.reads_again(ui, pill(), 1.0, Color32::WHITE, false), "one just inside it stands");
            let swelling = glass(Some(read(Instant::now())), Some(drawn));
            assert!(swelling.reads_again(ui, pill(), 1.0, Color32::WHITE, true), "the music's swell reads at full rate");
        });
    }

    /// The checksum catches a change the frost could show — one spanning a row's
    /// worth of pixels, in any channel — while the same read comes to the same sum.
    #[test]
    fn the_read_checksum_catches_a_frost_visible_change() {
        let page = || vec![77u8; 64 * 400 * 4];
        let a = page();
        assert_eq!(fnv1a(&a), fnv1a(&a));
        let mut b = a.clone();
        b[640..704].fill(200);
        assert_ne!(fnv1a(&a), fnv1a(&b));
        // Green alone, no red byte moving: a red-only stride never saw this.
        let mut g = a.clone();
        for px in g.chunks_exact_mut(4) {
            px[1] = 200;
        }
        assert_ne!(fnv1a(&a), fnv1a(&g));
    }

    /// A read that comes back the same spares its blur and its upload; one that
    /// changed frosts the page under the pill. The landing read is judged against
    /// where it was taken — the pill it was issued at, not where the pill glided to.
    #[test]
    fn a_read_frosts_only_when_it_changed() {
        let g = grab();
        let sum = fnv1a(&g.rgba);
        let last = |pill: Rect| Read { pill, ppp: g.ppp, tint: Color32::WHITE, sum, at: Instant::now() };
        // The same read, taken where the last one was: the frost was already showing
        // exactly these pixels, so its blur and upload are spared.
        assert!(same_as(&last(g.pill), g.pill, g.ppp, Color32::WHITE, fnv1a(&g.rgba)));
        // A changed read — the page moved under the pill between the two:
        let mut other = grab();
        other.rgba[640..704].fill(200);
        assert!(!same_as(&last(g.pill), g.pill, g.ppp, Color32::WHITE, fnv1a(&other.rgba)), "changed bytes frost again");
        // A moved pill, a new zoom or a new tint frosts the same bytes again.
        let moved = Rect::from_min_size(egui::pos2(110.0, 700.0), pill().size());
        assert!(!same_as(&last(g.pill), moved, g.ppp, Color32::WHITE, sum), "a glide frosts again");
        assert!(!same_as(&last(g.pill), g.pill, 2.0, Color32::WHITE, sum), "a zoom frosts again");
        assert!(!same_as(&last(g.pill), g.pill, g.ppp, Color32::BLACK, sum), "a new tint frosts again");
        // A changed read frosts into the texture at all — the blur ran.
        let mut s = Scratch::default();
        assert!(blurred(grab(), pill(), Color32::WHITE, &mut s).is_some());
    }

    /// A grab is recorded where it was taken, not where the pill has glided to by
    /// the time it lands: the move since the capture still reads anew, so the glide
    /// keeps the per-frame capture it always had.
    #[test]
    fn a_grab_records_where_it_was_taken() {
        // The read is issued with the pill as it stands that frame — the record it
        // will be judged against. A pill that moved on reads anew:
        let ctx = egui::Context::default();
        let mut drawn = 0;
        frame(&ctx, vec![], |ui| drawn = ui.ctx().cumulative_frame_nr());
        frame(&ctx, vec![], |ui| {
            let g = glass(Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() }), Some(drawn));
            let moved = Rect::from_min_size(egui::pos2(110.0, 700.0), pill().size());
            assert!(g.reads_again(ui, moved, 1.0, Color32::WHITE, false));
        });
    }

    /// Turning the frost off drops what it frosted, so turning it back on stands on
    /// the fill until a fresh capture lands, never on the art from before it went off.
    #[test]
    fn turning_the_frost_off_drops_its_frost() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
            let ui = egui::Ui::new(ctx.clone(), egui::Id::new("island"), egui::UiBuilder::new().max_rect(rect));

            let mut g = Glass { state: Arc::new(Mutex::new(State::default())), gl: false };
            // A frost's bookkeeping as a landed read would leave it:
            g.state.lock().unwrap().last = Some(Read { pill: pill(), ppp: 1.0, tint: Color32::WHITE, sum: 0, at: Instant::now() });
            g.state.lock().unwrap().drawn = Some(0);
            let _ = g.prepare(&ui, pill(), false, Color32::WHITE, false);
            let s = g.state.lock().unwrap();
            assert!(s.last.is_none(), "the off frame dropped the last read");
            assert!(s.drawn.is_none(), "and the draw bookkeeping");
            assert!(s.in_flight.is_none(), "and any read still in flight");
            assert!(s.frost.is_none(), "and the texture (no callback ran, none was set)");
        });
        out.textures_delta.clear();
    }
}
