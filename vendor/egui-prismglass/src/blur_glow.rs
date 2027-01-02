//! Live-framebuffer grab-pass GPU backdrop blur backend for `glow` / `egui_glow`.
//!
//! Enabled via `feature = "blur-glow"`. Wraps [`backdrop_blur_glow::GlowBlur`] with
//! `#![forbid(unsafe_code)]`, grabbing whatever was previously rendered into the active
//! OpenGL 3.3 / GLES 3.0 / WebGL 2.0 draw framebuffer behind each glass surface, blurring it
//! on the GPU, compositing the frosted surface back, and layering `egui-prismglass`'s 3D
//! machined bevel cleanly on top.
//!
//! # Lifecycle Contract
//!
//! OpenGL resources owned by [`GlowBlurProvider`] must be released explicitly while the GL
//! context is still current by calling [`GlowBlurProvider::destroy`] from
//! `eframe::App::on_exit`.
//!
//! # Quick Setup (`eframe` + `glow`)
//!
//! ```ignore
//! eframe::run_native("My Glow App", opts, Box::new(|cc| {
//!     let blur_provider = cc.gl.as_ref().and_then(|gl| {
//!         egui_prismglass::blur_glow::install(&cc.egui_ctx, gl).ok()
//!     });
//!     Ok(Box::new(MyApp { blur_provider }))
//! }))
//! ```

#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use std::sync::{Arc, Mutex};

use backdrop_blur_core::{
    BlurError, BlurRadius, BlurRequest, CornerRadius as BlurCornerRadius, GlRegion, Presence,
    Scale, Tint,
};
use backdrop_blur_glow::{FramebufferSize, GlowBlur, current_draw_framebuffer};
use egui::{Context, Id, PaintCallback, PaintCallbackInfo, Rect, Shape, Ui};
use glow::HasContext as _;

use crate::blur::{BackdropBlurProvider, BackdropRequest, BlurCapability, set_blur_provider};
use crate::painter::{exterior_shadow_shape, glass_bevel_and_shadow_shapes};
use crate::tokens::GlassSurfaceTokens;

/// Real GPU backdrop-blur provider powered by live-framebuffer OpenGL grab-pass (`glow`).
///
/// A surface whose request says the page behind it can't have moved
/// ([`BackdropRequest::backdrop_moved`] set `false`) is served from a per-surface cache
/// instead of re-running the grab and the blur pyramid: the last captured frost — the
/// composite as it stands over the page's own pixels — is blitted back over the rect,
/// one draw, and the pixels are exactly the ones the live pass would have produced over
/// an unchanged page. A frame the surface skipped since its last serve (hidden, covered
/// by an overlay) invalidates the cache: whatever now stands behind it went unchecked.
pub struct GlowBlurProvider {
    blur: Arc<Mutex<GlowBlur>>,
    /// The per-surface frost cache (`FrostCache`), shared with the paint callbacks.
    cache: Arc<Mutex<FrostCache>>,
}

impl GlowBlurProvider {
    /// Initializes OpenGL blur programs and scratch resources against `gl`.
    ///
    /// # Errors
    ///
    /// Returns [`BlurError`] if the active GL context does not meet OpenGL 3.3 / GLES 3.0 /
    /// WebGL 2.0 minimums or shader compilation fails.
    pub fn new(gl: &glow::Context) -> Result<Self, BlurError> {
        let blur = GlowBlur::new(gl)?;
        Ok(Self {
            blur: Arc::new(Mutex::new(blur)),
            cache: Arc::new(Mutex::new(FrostCache::default())),
        })
    }

    /// Frees all GPU textures, framebuffers, and shader programs owned by this provider.
    ///
    /// Call from `eframe::App::on_exit` while the GL context is still current. Idempotent.
    pub fn destroy(&self, gl: &glow::Context) {
        let mut guard = match self.blur.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                self.blur.clear_poison();
                poisoned.into_inner()
            }
        };
        guard.destroy(gl);
        let mut cache = match self.cache.lock() {
            Ok(cache) => cache,
            Err(poisoned) => {
                self.cache.clear_poison();
                poisoned.into_inner()
            }
        };
        cache.destroy(gl);
    }
}

/// One captured frost per surface, keyed by the surface's rect and pixel scale.
#[derive(Default)]
struct FrostCache {
    entries: Vec<Entry>,
    /// The textures of evicted entries, waiting for the GL thread to delete them —
    /// the eviction itself runs where the context is not current (the entry lookup,
    /// at layout time), so the textures wait here rather than leak the way a bare
    /// drop of their entries would leave them.
    grave: Vec<glow::Texture>,
    /// The blit's program and vertex array, built on the first serve; `dead` when they
    /// could not be built, so the provider always renders live.
    draw: Option<BlitDraw>,
    dead: bool,
}

struct Entry {
    /// The surface's identity while it stands still: its rect in logical points and
    /// the pixel scale it was served at.
    key: (Rect, f32),
    /// Whether the host has ever said the page behind this surface stands still: the
    /// one thing that makes a capture worth taking, since only a still page can be
    /// served one back. A surface that always renders live (menus, dialogs, cards)
    /// never sets it, and never pays a capture.
    still: bool,
    /// The request as it was last captured, its `backdrop_moved` cleared — any change
    /// in the rest of it re-renders the frost. `None` until a capture has landed.
    served: Option<BackdropRequest>,
    /// The composite as it stands over the page's own pixels, captured right after the
    /// live pass wrote it.
    tex: Option<glow::Texture>,
    /// The texture's allocated size, px — reallocated only when the region's size
    /// changes (a resize, a zoom).
    size: (u32, u32),
    /// The captured region on the framebuffer: its origin, bottom-left px, and size.
    origin: [u32; 2],
    /// The framebuffer the capture was taken at: a resize moves where the same
    /// logical rect lands, and a capture only answers for the geometry it was
    /// captured at.
    fb: [u32; 2],
    /// The frame the surface last asked for its entry — the eviction's notion of an
    /// active surface, marked at layout time.
    frame: u64,
    /// The frame the entry's callback last drew in — the gap rule's notion of served:
    /// a frame whose callback returned without drawing (clipped away offscreen)
    /// leaves the gap, so the frame after it renders live rather than serve a
    /// capture the page may have moved behind.
    drawn: u64,
}

/// The cache blit's program and vertex array.
struct BlitDraw {
    program: glow::Program,
    vao: glow::VertexArray,
}

impl FrostCache {
    /// Mark the surface's entry asked-for this frame (the eviction's rule), and say
    /// whether this frame may be served from the cache: only when the host says the
    /// page behind the surface can't have moved, the request is the one the cache
    /// captured, and the entry's callback drew the frame before — a frame that drew
    /// nothing (a callback clipped away offscreen) leaves a gap whose unchecked page
    /// could hide behind the capture.
    fn serve(&mut self, rect: Rect, ppp: f32, frame: u64, served: &BackdropRequest, moved: bool) -> bool {
        // Read before the entry borrow: the hit check reads both.
        let dead = self.dead;
        let entry = self.entry_for(rect, ppp, frame);
        // The host vouching the page still is what makes the surface cacheable —
        // the gate `capture` waits for before it ever takes one.
        if !moved {
            entry.still = true;
        }
        let hit = !moved && !dead && entry.tex.is_some() && entry.served == Some(*served) && entry.drawn + 1 == frame;
        entry.frame = frame;
        hit
    }

    /// The entry for a surface, created when it is new; a full cache gives its room
    /// back first, dropping every entry but the ones asked for this same frame.
    fn entry_for(&mut self, rect: Rect, ppp: f32, frame: u64) -> &mut Entry {
        // Found by position, so the search's borrow ends before the fallback below
        // takes its own.
        if let Some(at) = self.entries.iter().position(|e| e.key == (rect, ppp)) {
            return &mut self.entries[at];
        }
        if self.entries.len() >= 16 {
            // The evicted entries' owned textures cannot be dropped here — this
            // runs at layout, where no context is current — so they wait in the
            // grave for the next capture or blit callback to delete them.
            let grave = &mut self.grave;
            self.entries.retain(|e| {
                if e.frame == frame {
                    true
                } else {
                    grave.extend(e.tex.take());
                    false
                }
            });
        }
        self.entries.push(Entry {
            key: (rect, ppp),
            still: false,
            served: None,
            tex: None,
            size: (0, 0),
            origin: [0, 0],
            fb: [0, 0],
            // Asked for this very frame for the first time; no capture has landed
            // for it yet, so the entry cannot serve a hit until one does.
            frame,
            drawn: 0,
        });
        self.entries.last_mut().expect("just pushed")
    }

    /// Whether the entry's capture still answers for the region as it stands this
    /// frame: the same origin and size it was captured at, on the same framebuffer.
    /// A resize or a re-clipped surface moves the region even while the surface's
    /// own key stands still, and the recorded origin would blit the frost where the
    /// page no longer is.
    fn matches(&self, key: (Rect, f32), region: GlRegion, fb_size: FramebufferSize) -> bool {
        let Some(e) = self.entries.iter().find(|e| e.key == key) else { return false };
        e.tex.is_some() && e.origin == region.origin_bl() && e.size == region.size() && e.fb == fb_size.0
    }

    /// A failed live pass leaves the entry nothing worth serving back: its last
    /// capture — taken over a page whose frost never landed this frame — must not
    /// answer the next still one either.
    fn uncapture(&mut self, key: (Rect, f32)) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.key == key) {
            e.served = None;
        }
    }

    /// Delete the evicted entries' textures — the ones the grave holds — where the
    /// context is current; called from the capture and blit callbacks and from
    /// [`FrostCache::destroy`].
    fn reap(&mut self, gl: &glow::Context) {
        if self.grave.is_empty() {
            return;
        }
        unsafe {
            for tex in self.grave.drain(..) {
                gl.delete_texture(tex);
            }
        }
    }

    /// Capture the frost the live pass just composited, as it stands over the page's
    /// own pixels: the region copied out of the live framebuffer into the entry's
    /// texture. The next frame that finds the page unchanged blits it back. Only a
    /// surface whose host has vouched for its page standing still (`still`) is ever
    /// captured — a surface that always renders live can never be served a capture
    /// back, so taking one is pure copy cost for nothing.
    fn capture(&mut self, gl: &glow::Context, target: Option<glow::Framebuffer>, region: GlRegion, key: (Rect, f32), served: BackdropRequest, fb_size: FramebufferSize, frame: u64) {
        self.reap(gl);
        if self.dead {
            return;
        }
        let size = region.size();
        let origin = region.origin_bl();
        if size[0] == 0 || size[1] == 0 {
            return;
        }
        let entry = match self.entries.iter_mut().find(|e| e.key == key) {
            Some(e) => e,
            None => return,
        };
        if !entry.still {
            return;
        }
        let saved = SavedGlState::capture(gl);
        unsafe {
            if entry.tex.is_none() {
                let Ok(tex) = gl.create_texture() else { return };
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                for (p, v) in [
                    (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                    (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
                }
                entry.tex = Some(tex);
                entry.size = (0, 0);
            }
            let tex = entry.tex.expect("set above");
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            if entry.size != (size[0], size[1]) {
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    size[0] as i32,
                    size[1] as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                entry.size = (size[0], size[1]);
            }
            // The composite's result, page and frost together, straight off the live
            // framebuffer into the capture.
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, target);
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, origin[0] as i32, origin[1] as i32, size[0] as i32, size[1] as i32);
            entry.origin = origin;
            entry.fb = fb_size.0;
            entry.served = Some(served);
            // The live pass drew and the capture landed: this frame stands served,
            // the gap rule intact.
            entry.drawn = frame;
        }
        saved.restore(gl);
    }

    /// Blit a captured frost back over its region — the one draw a still page's
    /// panels pay instead of the grab and the blur pyramid.
    fn blit(&mut self, gl: &glow::Context, fb_size: FramebufferSize, key: (Rect, f32), frame: u64) {
        self.reap(gl);
        if self.dead {
            return;
        }
        if self.draw.is_none() && !self.build(gl) {
            return;
        }
        let Some(entry) = self.entries.iter().find(|e| e.key == key) else { return };
        let Some(tex) = entry.tex else { return };
        let Some(d) = self.draw.as_ref() else { return };
        let (origin, size) = (entry.origin, entry.size);
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let saved = SavedGlState::capture(gl);
        unsafe {
            gl.viewport(0, 0, fb_size.0[0] as i32, fb_size.0[1] as i32);
            // The triangle never rasterizes past the region: the capture's edges must
            // not smear across the screen.
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(origin[0] as i32, origin[1] as i32, size.0 as i32, size.1 as i32);
            gl.disable(glow::BLEND);
            gl.use_program(Some(d.program));
            let loc = |name: &str| gl.get_uniform_location(d.program, name);
            gl.uniform_2_f32(loc("u_origin").as_ref(), origin[0] as f32, origin[1] as f32);
            gl.uniform_2_f32(loc("u_size").as_ref(), size.0 as f32, size.1 as f32);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.uniform_1_i32(loc("u_cache").as_ref(), 0);
            gl.bind_vertex_array(Some(d.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        saved.restore(gl);
        // The blit drew: this frame stands served, the gap rule intact.
        if let Some(e) = self.entries.iter_mut().find(|e| e.key == key) {
            e.drawn = frame;
        }
    }

    /// Build the blit's program and vertex array: one fullscreen triangle, the
    /// fragment mapping framebuffer pixels 1:1 onto the capture. A build failure
    /// stands the cache down — every surface renders live for the rest of the run,
    /// which is exactly what ran before the cache existed.
    fn build(&mut self, gl: &glow::Context) -> bool {
        if self.dead {
            return false;
        }
        if self.draw.is_some() {
            return true;
        }
        let version = egui_glow::ShaderVersion::get(gl);
        // The interface prologue is the island frost draw's own (island_glass.rs):
        // `out vec4 frag_color` has to be declared for the modern contexts, and
        // `gl_FragColor` is the only spelling the old ones have — one `#if`
        // carrying both, declared in the fragment shader alone where it belongs.
        let header = format!(
            "{}\n#define NEW_SHADER_INTERFACE {}\n",
            version.version_declaration(),
            version.is_new_shader_interface() as i32,
        );
        unsafe {
            let Ok(program) = gl.create_program() else {
                self.dead = true;
                return false;
            };
            let mut shaders = Vec::new();
            for (kind, src) in [
                (glow::VERTEX_SHADER, format!("{header}{BLIT_VERTEX}")),
                (glow::FRAGMENT_SHADER, format!("{header}{BLIT_FRAGMENT}")),
            ] {
                let Ok(shader) = gl.create_shader(kind) else {
                    gl.delete_program(program);
                    self.dead = true;
                    return false;
                };
                gl.shader_source(shader, &src);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    gl.delete_shader(shader);
                    gl.delete_program(program);
                    self.dead = true;
                    return false;
                }
                gl.attach_shader(program, shader);
                shaders.push(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                gl.delete_program(program);
                self.dead = true;
                return false;
            }
            for shader in shaders {
                gl.detach_shader(program, shader);
                gl.delete_shader(shader);
            }
            let Ok(vao) = gl.create_vertex_array() else {
                gl.delete_program(program);
                self.dead = true;
                return false;
            };
            self.draw = Some(BlitDraw { program, vao });
        }
        true
    }

    /// Free the captures, the evicted ones among them, and the blit's own objects.
    /// Idempotent.
    fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            for entry in &self.entries {
                if let Some(t) = entry.tex {
                    gl.delete_texture(t);
                }
            }
            for t in self.grave.drain(..) {
                gl.delete_texture(t);
            }
            if let Some(d) = self.draw.take() {
                gl.delete_program(d.program);
                gl.delete_vertex_array(d.vao);
            }
        }
        self.entries.clear();
    }
}

/// The fullscreen triangle the blit draws through — no attributes, the three
/// positions derived from the vertex id.
const BLIT_VERTEX: &str = r#"
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
"#;

/// The capture sampled 1:1 at the region — its rows run bottom-up the way GL read
/// them off the framebuffer, so no flip. The interface prologue declares the
/// modern contexts' fragment output; without it the program never compiles there
/// and the cache stands down on exactly the contexts it was meant for.
const BLIT_FRAGMENT: &str = r#"
precision mediump float;
uniform sampler2D u_cache;
uniform vec2 u_origin;
uniform vec2 u_size;
#if NEW_SHADER_INTERFACE
out vec4 frag_color;
#define FRAG frag_color
#define TEX texture
#else
#define FRAG gl_FragColor
#define TEX texture2D
#endif
void main() {
  vec2 uv = (gl_FragCoord.xy - u_origin) / u_size;
  FRAG = TEX(u_cache, uv);
}
"#;

/// The GL state the capture and the blit perturb, saved and restored around each —
/// the same list the blur's own record saves.
struct SavedGlState {
    read_fbo: Option<glow::Framebuffer>,
    viewport: [i32; 4],
    scissor_box: [i32; 4],
    scissor_enabled: bool,
    blend_enabled: bool,
    active_texture: i32,
    texture_2d_unit0: Option<glow::Texture>,
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
}

impl SavedGlState {
    fn capture(gl: &glow::Context) -> Self {
        unsafe {
            let mut viewport = [0_i32; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            let mut scissor_box = [0_i32; 4];
            gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut scissor_box);
            let active_texture = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            gl.active_texture(glow::TEXTURE0);
            let texture_2d_unit0 = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            gl.active_texture(active_texture as u32);
            Self {
                read_fbo: gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING),
                viewport,
                scissor_box,
                scissor_enabled: gl.is_enabled(glow::SCISSOR_TEST),
                blend_enabled: gl.is_enabled(glow::BLEND),
                active_texture,
                texture_2d_unit0,
                program: gl.get_parameter_program(glow::CURRENT_PROGRAM),
                vao: gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING),
            }
        }
    }

    fn restore(&self, gl: &glow::Context) {
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, self.read_fbo);
            gl.viewport(self.viewport[0], self.viewport[1], self.viewport[2], self.viewport[3]);
            gl.scissor(self.scissor_box[0], self.scissor_box[1], self.scissor_box[2], self.scissor_box[3]);
            if self.scissor_enabled {
                gl.enable(glow::SCISSOR_TEST);
            } else {
                gl.disable(glow::SCISSOR_TEST);
            }
            if self.blend_enabled {
                gl.enable(glow::BLEND);
            } else {
                gl.disable(glow::BLEND);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, self.texture_2d_unit0);
            gl.active_texture(self.active_texture as u32);
            gl.use_program(self.program);
            gl.bind_vertex_array(self.vao);
        }
    }
}

/// Initializes a [`GlowBlurProvider`] and installs it into `ctx`.
///
/// Retain the returned `Arc<GlowBlurProvider>` so you can call [`GlowBlurProvider::destroy`]
/// inside `eframe::App::on_exit`.
///
/// # Errors
///
/// Returns [`BlurError`] if the GL context is unsupported or shader compilation fails.
pub fn install(ctx: &Context, gl: &glow::Context) -> Result<Arc<GlowBlurProvider>, BlurError> {
    let provider = Arc::new(GlowBlurProvider::new(gl)?);
    set_blur_provider(ctx, provider.clone());
    Ok(provider)
}

impl BackdropBlurProvider for GlowBlurProvider {
    fn capability(&self) -> BlurCapability {
        BlurCapability::RealBackdrop {
            backend: "glow-grab-pass",
        }
    }

    fn render_glass_surface(
        &self,
        ui: &Ui,
        _id: Id,
        request: &BackdropRequest,
    ) -> Option<Vec<Shape>> {
        if !request.rect.is_positive() || request.presence <= 0.001 {
            return Some(Vec::new());
        }

        let max_r = (request.rect.width().min(request.rect.height()) * 0.5).max(0.0);
        let r = request.corner_radius.min(max_r);

        let mut shapes = Vec::with_capacity(8);

        // 1. Paint exterior-only elevation shadows strictly outside the glass silhouette.
        //    Unlike `blur-wgpu` (which samples a separate backdrop pyramid), `blur-glow` grabs
        //    live pixels directly from the draw framebuffer, so painting `Shadow::as_shape`
        //    (which fills the interior) before the grab pass would darken and muddy the blur.
        for shadow in [request.shadow, request.contact_shadow] {
            if shadow != egui::Shadow::NONE {
                shapes.push(exterior_shadow_shape(request.rect, r, shadow));
            }
        }

        // 2. Enqueue the frost: live grab-pass blur + frosted tint composite, or — where
        //    the host says the page behind the surface can't have moved and the request
        //    is the one the cache served — the blit of the captured frost.
        let blur = Arc::clone(&self.blur);
        let cache = Arc::clone(&self.cache);
        let blur_radius = BlurRadius::new(request.blur_radius);
        let tint = Tint::from_srgb_unmultiplied(request.tint.to_srgba_unmultiplied());
        let mask_radius = BlurCornerRadius::new(r);
        let presence = Presence::new(request.presence);
        // The signature the cache records and compares: the request with its `moved`
        // bit cleared, so the still-page signal never masks a real change.
        let mut served = *request;
        served.backdrop_moved = true;
        let rect = request.rect;
        let ppp = ui.ctx().pixels_per_point();
        let frame = ui.ctx().cumulative_frame_nr();
        // Mark the entry asked-for this frame (its eviction rule), and decide
        // whether this frame may be served from the cache: only while the host says
        // the page behind the surface can't have moved, the request is the one the
        // cache captured, and the entry's callback drew the frame before — a frame
        // that drew nothing (clipped away offscreen) leaves whatever now stands
        // behind it unchecked, and it renders live.
        let cached = {
            let mut guard = match cache.lock() {
                Ok(guard) => guard,
                Err(poisoned) => {
                    cache.clear_poison();
                    poisoned.into_inner()
                }
            };
            guard.serve(rect, ppp, frame, &served, request.backdrop_moved)
        };

        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            let Some((region, fb_size)) = callback_region(&info) else {
                return;
            };
            let gl = painter.gl();
            let target = current_draw_framebuffer(gl);
            // A capture only answers for the geometry it was taken at: a resize or
            // a re-clipped surface moves the region even while the surface's own
            // key stands still, and the recorded origin would blit the frost where
            // the page no longer is. A stale capture renders live and re-captures
            // at the geometry that now stands.
            let cached = cached && {
                let mut guard = match cache.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => {
                        cache.clear_poison();
                        poisoned.into_inner()
                    }
                };
                guard.matches((rect, ppp), region, fb_size)
            };
            if !cached {
                let mut guard = match blur.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => {
                        blur.clear_poison();
                        poisoned.into_inner()
                    }
                };

                let blur_req = BlurRequest {
                    source_region: region.into_region(),
                    target_rect: region.into_region(),
                    blur_radius,
                    tint,
                    corner_radius: mask_radius,
                    presence,
                };
                if guard.frost_region(gl, target, region, fb_size, &blur_req).is_ok() {
                    // Capture the composite as it stands over the page's own pixels —
                    // exactly what the blit redraws while the page behind stands
                    // still — and build the blit's own program while the pass is
                    // already live.
                    let mut guard = match cache.lock() {
                        Ok(guard) => guard,
                        Err(poisoned) => {
                            cache.clear_poison();
                            poisoned.into_inner()
                        }
                    };
                    guard.build(gl);
                    guard.capture(gl, target, region, (rect, ppp), served, fb_size, frame);
                } else {
                    // A failed pass leaves the page unfrosted where it drew nothing:
                    // the entry's last capture must not serve the next still frame
                    // over it — clearing it is needed even though a capture for the
                    // same request exists, for that capture shows a page whose frost
                    // this frame never made.
                    let mut guard = match cache.lock() {
                        Ok(guard) => guard,
                        Err(poisoned) => {
                            cache.clear_poison();
                            poisoned.into_inner()
                        }
                    };
                    guard.uncapture((rect, ppp));
                }
            } else {
                let mut guard = match cache.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => {
                        cache.clear_poison();
                        poisoned.into_inner()
                    }
                };
                guard.blit(gl, fb_size, (rect, ppp), frame);
            }
        });

        shapes.push(Shape::Callback(PaintCallback {
            rect: request.rect,
            callback: Arc::new(callback),
        }));

        // 3. Layer crisp directional 3D bevel + inner thickness highlight over the blurred surface.
        let bevel_tokens = GlassSurfaceTokens {
            tint: request.tint,
            gradient_top: request.gradient_top,
            gradient_bottom: request.gradient_bottom,
            border: request.border,
            specular_top: request.specular_top,
            specular_accent: request.specular_accent,
            inner_glow: request.inner_glow,
            shadow: request.shadow,
            contact_shadow: request.contact_shadow,
            corner_radius: r,
            blur_radius: request.blur_radius,
            border_width: request.border_width,
            prism_intensity: request.prism_intensity,
            vibrancy: request.vibrancy,
            refraction_strength: request.refraction_strength,
            chromatic_dispersion: request.chromatic_dispersion,
            grain_intensity: request.grain_intensity,
            blur_tint_alpha: 1.0,
            edge: request.edge,
        };
        shapes.extend(glass_bevel_and_shadow_shapes(
            request.rect,
            &bevel_tokens,
            false,
        ));

        Some(shapes)
    }
}

/// Converts a single `ViewportInPixels` to a clamped bottom-left [`GlRegion`], properly
/// trimming width/height when `left_px` or `from_bottom_px` extends past `0`.
fn viewport_to_gl_region(v: &egui::epaint::ViewportInPixels, ppp: f32) -> Option<GlRegion> {
    let x0 = v.left_px.max(0);
    let y0 = v.from_bottom_px.max(0);
    let x1 = v.left_px.saturating_add(v.width_px);
    let y1 = v.from_bottom_px.saturating_add(v.height_px);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(GlRegion::from_bottom_px(
        [x0 as u32, y0 as u32],
        [(x1 - x0) as u32, (y1 - y0) as u32],
        Scale::new(ppp),
    ))
}

/// Converts `egui`'s callback geometry directly into a GL bottom-left [`GlRegion`] and full
/// [`FramebufferSize`], intersecting `viewport ∩ clip_rect ∩ framebuffer`.
fn callback_region(info: &PaintCallbackInfo) -> Option<(GlRegion, FramebufferSize)> {
    let ppp = info.pixels_per_point.max(0.01);
    let viewport = viewport_to_gl_region(&info.viewport_in_pixels(), ppp)?;
    let clip = viewport_to_gl_region(&info.clip_rect_in_pixels(), ppp)?;
    let region = viewport.intersect(&clip)?.clip_to(info.screen_size_px)?;
    Some((region, FramebufferSize(info.screen_size_px)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_left_and_bottom_trim_region_size_instead_of_shifting() {
        let vp = egui::epaint::ViewportInPixels {
            left_px: -100,
            top_px: 0,
            from_bottom_px: -40,
            width_px: 300,
            height_px: 200,
        };
        let region = viewport_to_gl_region(&vp, 1.0).expect("partially visible region");
        assert_eq!(region.origin_bl(), [0, 0]);
        assert_eq!(region.size(), [200, 160]);

        let offscreen = egui::epaint::ViewportInPixels {
            left_px: -400,
            top_px: 0,
            from_bottom_px: 10,
            width_px: 300,
            height_px: 100,
        };
        assert!(viewport_to_gl_region(&offscreen, 1.0).is_none());
    }
}
