//! Draws libmpv's video frames into an egui paint callback.
//!
//! libmpv cannot draw straight into a rectangle of the window: it draws into a whole framebuffer.
//! So it draws into a texture of our own, as big as the video area, and that texture is then
//! copied (blitted) into the video area of the window. libmpv keeps the picture's proportions
//! inside that texture, so a video that does not fit gets black bars.

use std::sync::{Arc, Mutex, Weak};

use eframe::egui_glow;
use eframe::glow::{self, HasContext};

use crate::mpv::RenderContext;

/// The video picture of one player.
pub(crate) struct Video {
    render: Arc<RenderContext>,
    target: Arc<Mutex<Target>>,
}

/// The offscreen framebuffer libmpv draws into.
#[derive(Default)]
struct Target {
    fbo: Option<glow::NativeFramebuffer>,
    texture: Option<glow::NativeTexture>,
    width: i32,
    height: i32,
    /// Whether anything has been drawn into the texture yet.
    drawn: bool,
}

impl Video {
    pub(crate) fn new(render: RenderContext) -> Self {
        Self {
            render: Arc::new(render),
            target: Arc::new(Mutex::new(Target::default())),
        }
    }

    /// Adds the video to `painter`, filling `rect`.
    pub(crate) fn paint(&self, painter: &egui::Painter, rect: egui::Rect) {
        // The callback only holds a weak reference: the `Player` owns the render context, so it
        // is freed (before libmpv itself) when the `Player` is dropped.
        let render = Arc::downgrade(&self.render);
        let target = Arc::clone(&self.target);
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, gl_painter| {
                draw(&render, &target, &info, gl_painter);
            })),
        });
    }
}

/// Runs inside egui's paint pass, on the thread that owns the GL context.
fn draw(
    render: &Weak<RenderContext>,
    target: &Mutex<Target>,
    info: &egui::PaintCallbackInfo,
    painter: &egui_glow::Painter,
) {
    let Some(render) = render.upgrade() else {
        return;
    };
    let Ok(mut target) = target.lock() else {
        return;
    };
    let viewport = info.viewport_in_pixels();
    if viewport.width_px <= 0 || viewport.height_px <= 0 {
        return;
    }
    // SAFETY: egui runs paint callbacks on the thread that owns the current GL context.
    unsafe {
        draw_gl(
            painter.gl(),
            &render,
            &mut target,
            viewport.left_px,
            viewport.from_bottom_px,
            viewport.width_px,
            viewport.height_px,
        );
    }
}

/// Lets libmpv draw the current frame into our texture if there is a new one, then copies the
/// texture into the window at (`left`, `from_bottom`), measured in pixels from the bottom left.
///
/// # Safety
/// The GL context must be current on this thread.
unsafe fn draw_gl(
    gl: &glow::Context,
    render: &RenderContext,
    target: &mut Target,
    left: i32,
    from_bottom: i32,
    width: i32,
    height: i32,
) {
    // SAFETY: (for all GL calls below) the context is current, per this function's contract.
    // Remember where egui was drawing, because libmpv changes the bound framebuffers.
    let previous_draw = unsafe { gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING) };
    // SAFETY: the context is current, as above.
    let previous_read = unsafe { gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING) };

    // SAFETY: the context is current, which is what `ensure` requires.
    let Ok(resized) = (unsafe { target.ensure(gl, width, height) }) else {
        return;
    };
    let Some(fbo) = target.fbo else {
        return;
    };

    // Ask libmpv every time (it must hear that the last frame was taken), draw only when needed.
    let frame_ready = render.frame_ready();
    if frame_ready || resized || !target.drawn {
        render.render(fbo.0.get() as i32, width, height, glow::RGBA8 as i32);
        target.drawn = true;
    }

    // SAFETY: the context is current; `fbo` is our own and the previous bindings came from this context.
    unsafe {
        let srgb = gl.is_enabled(glow::FRAMEBUFFER_SRGB);
        // libmpv may have left the scissor box anywhere; egui sets its own again afterwards.
        gl.disable(glow::SCISSOR_TEST);
        // A plain copy: no colour conversion on the way into the window.
        gl.disable(glow::FRAMEBUFFER_SRGB);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, previous_draw);
        gl.blit_framebuffer(
            0,
            0,
            width,
            height,
            left,
            from_bottom,
            left + width,
            from_bottom + height,
            glow::COLOR_BUFFER_BIT,
            glow::NEAREST,
        );
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, previous_read);
        if srgb {
            gl.enable(glow::FRAMEBUFFER_SRGB);
        }
    }
}

impl Target {
    /// Makes sure a framebuffer of exactly this size exists. Returns `true` if it was created
    /// (or re-created) now, in which case it holds no picture yet.
    ///
    /// # Safety
    /// The GL context must be current on this thread.
    unsafe fn ensure(&mut self, gl: &glow::Context, width: i32, height: i32) -> Result<bool, String> {
        if self.fbo.is_some() && self.width == width && self.height == height {
            return Ok(false);
        }
        // SAFETY: the context is current (caller), and the objects deleted here are our own.
        unsafe {
            if let Some(fbo) = self.fbo.take() {
                gl.delete_framebuffer(fbo);
            }
            if let Some(texture) = self.texture.take() {
                gl.delete_texture(texture);
            }
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                width,
                height,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            let fbo = match gl.create_framebuffer() {
                Ok(fbo) => fbo,
                Err(error) => {
                    gl.delete_texture(texture);
                    return Err(error);
                }
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            self.texture = Some(texture);
            self.fbo = Some(fbo);
        }
        self.width = width;
        self.height = height;
        self.drawn = false;
        Ok(true)
    }
}
