//! The screen in graphics mode (GOP): picks a mode and copies a rendered
//! [`Canvas`] onto it, whatever the framebuffer's pixel format and stride.

use alloc::vec::Vec;
use nova_render::canvas::{pack, pick_mode, Canvas, ModeSync, PixelOrder};
use uefi::boot::{self, ScopedProtocol};
use uefi::Handle;
use uefi::proto::console::gop::{BltOp, BltPixel, BltRegion, GraphicsOutput, Mode, ModeInfo};

use crate::{console, fs};

/// Largest width or height drawn; a bigger mode is refused rather than
/// allocating hundreds of megabytes for its canvases.
const MAX_SIDE: u32 = 8192;

pub struct Gfx {
    gop: ScopedProtocol<GraphicsOutput>,
    /// The mode drawn in, to switch back to when something else (the text
    /// console, a started app) changed it. `None` if the firmware's list of
    /// modes does not contain the current one.
    mode: Option<Mode>,
    /// Resolution, stride and pixel format of that mode.
    key: ModeKey,
    /// Whether the next blit must set the mode even if it looks unchanged.
    sync: ModeSync,
    width: u32,
    height: u32,
    /// Reused pixel buffer for framebuffers that are drawn with Blt.
    blt: Vec<BltPixel>,
}

/// Opens the console's graphics output (the first one if the console output
/// has none) and picks its mode: the current one if it is at least 1024x768,
/// else the largest offered up to 1920x1080. `None` when there is no
/// graphics output or its mode is unusable.
pub fn open() -> Option<Gfx> {
    // On EDK2 and AMI the console output is the ConSplitter, which draws on
    // every screen; the first GOP handle may be a graphics chip with no monitor.
    let console = console::stdout_handle();
    if let Some(gfx) = console.and_then(open_on) {
        return Some(gfx);
    }
    let first = boot::get_handle_for_protocol::<GraphicsOutput>().ok()?;
    if Some(first) == console {
        return None;
    }
    open_on(first)
}

/// Opens the graphics output on `handle` and picks its mode (see [`open`]).
fn open_on(handle: Handle) -> Option<Gfx> {
    let mut gop = fs::open::<GraphicsOutput>(handle).ok()?;
    let modes: Vec<Mode> = gop.modes().collect();
    let offered: Vec<(u32, u32)> = modes.iter().map(|m| resolution(m.info())).collect();
    if let Some(i) = pick_mode(resolution(&gop.current_mode_info()), &offered) {
        // If the switch fails the current mode is still there to draw in.
        let _ = gop.set_mode(&modes[i]);
    }
    let info = gop.current_mode_info();
    let (width, height) = resolution(&info);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let key = mode_key(&info);
    let mode = modes.iter().find(|m| mode_key(m.info()) == key).copied();
    Some(Gfx { gop, mode, key, sync: ModeSync::default(), width, height, blt: Vec::new() })
}

impl Gfx {
    /// Width and height of the screen in pixels; canvases for
    /// [`blit`](Self::blit) must have this size.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Shows `c` on the whole screen. Returns `false` (nothing shown) if `c`
    /// is not the screen's size, the screen's mode was changed and cannot be
    /// set back, or the firmware refused the copy.
    pub fn blit(&mut self, c: &Canvas) -> bool {
        let Some(info) = self.restore_mode() else { return false };
        if (c.width, c.height) != (self.width, self.height) {
            return false;
        }
        let order = match raw_pixel_format(&info) {
            0 => Some(PixelOrder::Rgb),
            1 => Some(PixelOrder::Bgr),
            // Bitmask, BltOnly or a value newer than the spec: the firmware converts.
            _ => None,
        };
        if let (Some(order), Ok(stride)) = (order, u32::try_from(info.stride())) {
            let mut fb = self.gop.frame_buffer();
            let base = fb.as_mut_ptr();
            let needed = (stride as usize).checked_mul(self.height as usize * 4);
            let big_enough = needed.is_some_and(|n| stride >= self.width && fb.size() >= n);
            // Otherwise (for example a ConSplitter reporting no framebuffer) Blt it.
            if !base.is_null() && base as usize % 4 == 0 && big_enough {
                // SAFETY: the firmware maps `size` bytes at `base` for the
                // current mode, which restore_mode just checked; nothing else
                // writes to it while this slice lives.
                let out = unsafe {
                    core::slice::from_raw_parts_mut(base.cast::<u32>(), fb.size() / 4)
                };
                pack(c, order, stride, out);
                return true;
            }
        }
        self.blt.clear();
        self.blt.extend(c.pixels.iter().map(|&p| BltPixel::from(p)));
        self.gop
            .blt(BltOp::BufferToVideo {
                buffer: &self.blt,
                src: BltRegion::Full,
                dest: (0, 0),
                dims: (self.width as usize, self.height as usize),
            })
            .is_ok()
    }

    /// Says that text mode is taking over (an entry starts, a message is
    /// shown): the console or the app may change the mode behind the cached
    /// info, so the next blit sets our mode again whatever the info says.
    pub fn text_mode_used(&mut self) {
        self.sync.text_mode_used();
    }

    /// Fills the whole screen with black.
    pub fn clear(&mut self) {
        let (w, h) = resolution(&self.gop.current_mode_info());
        let _ = self.gop.blt(BltOp::VideoFill {
            color: BltPixel::new(0, 0, 0),
            dest: (0, 0),
            dims: (w as usize, h as usize),
        });
    }

    /// Switches back to our mode if it was changed, or always on the first
    /// blit after text mode (see [`ModeSync`]). Returns the mode's info, read
    /// again after any switch, if the screen is in our mode now.
    fn restore_mode(&mut self) -> Option<ModeInfo> {
        let matches = mode_key(&self.gop.current_mode_info()) == self.key;
        if self.sync.needs_set_mode(matches) {
            self.gop.set_mode(&self.mode?).ok()?;
        }
        let info = self.gop.current_mode_info();
        (mode_key(&info) == self.key).then_some(info)
    }
}

/// What makes two modes the same for drawing: width, height, stride and
/// pixel format. (The bitmask and version are ignored, so a firmware whose
/// mode list differs from its current-mode info in those is not reset.)
type ModeKey = (u32, u32, usize, u32);

fn mode_key(info: &ModeInfo) -> ModeKey {
    let (w, h) = resolution(info);
    (w, h, info.stride(), raw_pixel_format(info))
}

fn resolution(info: &ModeInfo) -> (u32, u32) {
    let (w, h) = info.resolution();
    (w as u32, h as u32)
}

/// The mode's pixel format as the firmware reported it: 0 RGB, 1 BGR,
/// 2 bitmask, 3 Blt only. Read raw because `ModeInfo::pixel_format` panics
/// on values the spec does not define.
fn raw_pixel_format(info: &ModeInfo) -> u32 {
    // SAFETY: ModeInfo is repr(transparent) over the spec's repr(C)
    // EFI_GRAPHICS_OUTPUT_MODE_INFORMATION: version, horizontal and vertical
    // resolution, pixel format, a 4 x u32 bitmask and pixels per scan line,
    // all u32 (transmute checks the 36-byte size). Any bit pattern is a valid [u32; 9].
    let words: [u32; 9] = unsafe { core::mem::transmute(*info) };
    words[3]
}
