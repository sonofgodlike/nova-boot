//! GIF backgrounds: the bootloader shows animated PNGs, so a GIF added as the background is
//! converted to one when it is added.
//!
//! Every GIF frame is composed onto the picture so far as a GIF player does (its transparent pixels
//! leave what is under them, then it is disposed of as the frame says: kept, cleared to transparent,
//! or put back as it was), and each composed picture becomes one APNG frame with the GIF's delay.
//! An APNG frame holds only the part that changed from the frame before (replacing it, the rest kept),
//! and frames that change nothing add their delay to the one before, so the file stays small.

use nova_render::assets::MAX_CLIP_BYTES;
use nova_render::theme::{MAX_IMAGE_BYTES, MAX_IMAGE_H, MAX_IMAGE_W};
use std::num::NonZeroU64;

/// The most bytes a GIF the app converts may have.
pub const MAX_GIF_BYTES: usize = 64 * 1024 * 1024;

const MB: usize = 1024 * 1024;

/// One composed picture (RGBA, straight alpha) and how long it shows, in hundredths of a second.
struct Shown {
    rgba: Vec<u8>,
    delay_cs: u32,
}

/// A GIF delay in hundredths of a second as browsers play it: 0 and 1 show for 10.
fn gif_delay(cs: u16) -> u32 {
    if cs <= 1 { 10 } else { cs as u32 }
}

/// The smallest rectangle (x, y, w, h) holding every pixel where `a` and `b` differ; 1x1 at the
/// origin when they are the same.
fn changed(a: &[u8], b: &[u8], w: usize, h: usize) -> (usize, usize, usize, usize) {
    let differs = |x: usize, y: usize| a[(y * w + x) * 4..(y * w + x) * 4 + 4] != b[(y * w + x) * 4..(y * w + x) * 4 + 4];
    let row_differs = |y: usize| a[y * w * 4..(y + 1) * w * 4] != b[y * w * 4..(y + 1) * w * 4];
    let Some(top) = (0..h).find(|&y| row_differs(y)) else { return (0, 0, 1, 1) };
    let bottom = (0..h).rev().find(|&y| row_differs(y)).unwrap_or(top);
    let col_differs = |x: usize| (top..=bottom).any(|y| differs(x, y));
    let left = (0..w).find(|&x| col_differs(x)).unwrap_or(0);
    let right = (0..w).rev().find(|&x| col_differs(x)).unwrap_or(left);
    (left, top, right - left + 1, bottom - top + 1)
}

/// The GIF in `bytes` (named `name` in messages) as an animated PNG, or a plain PNG when it has
/// one picture. Refused in plain words when it is not a GIF, is larger than the bootloader shows
/// (3840x2160), its frames take more than 192 MB decoded, or the PNG would be over 20 MB.
pub fn gif_to_png(name: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let damaged = || format!("{name} is damaged or not a GIF image");
    if bytes.len() > MAX_GIF_BYTES {
        return Err(format!("{name} is too large: at most {} MB", MAX_GIF_BYTES / MB));
    }
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    options.set_memory_limit(gif::MemoryLimit::Bytes(NonZeroU64::new(MAX_CLIP_BYTES as u64).expect("not zero")));
    let mut d = options.read_info(bytes).map_err(|_| damaged())?;
    let (w, h) = (d.width() as usize, d.height() as usize);
    if w == 0 || h == 0 {
        return Err(damaged());
    }
    if w > MAX_IMAGE_W as usize || h > MAX_IMAGE_H as usize {
        return Err(format!("{name} is {w}x{h}; the boot screen shows images up to {MAX_IMAGE_W}x{MAX_IMAGE_H}"));
    }
    let size = w * h * 4;
    let too_long = || format!("{name} has too many frames for its size: they take more than {} MB once decoded. Use a shorter or smaller GIF.", MAX_CLIP_BYTES / MB);
    let mut canvas = vec![0u8; size];
    let mut shown: Vec<Shown> = Vec::new();
    let mut decoded = 0usize;
    while let Some(f) = d.read_next_frame().map_err(|_| damaged())? {
        // The part of the frame inside the picture; a GIF frame may reach past its edges.
        let (fx, fy, fw, fh) = (f.left as usize, f.top as usize, f.width as usize, f.height as usize);
        let (x1, y1) = ((fx + fw).min(w), (fy + fh).min(h));
        let saved = (f.dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        for y in fy.min(h)..y1 {
            for x in fx.min(w)..x1 {
                let s = ((y - fy) * fw + (x - fx)) * 4;
                let Some(px) = f.buffer.get(s..s + 4) else { return Err(damaged()) };
                if px[3] != 0 {
                    canvas[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(px);
                }
            }
        }
        let delay_cs = gif_delay(f.delay);
        match shown.last_mut() {
            Some(last) if last.rgba == canvas => last.delay_cs += delay_cs,
            _ => {
                decoded += size;
                if decoded > MAX_CLIP_BYTES {
                    return Err(too_long());
                }
                shown.push(Shown { rgba: canvas.clone(), delay_cs });
            }
        }
        match (f.dispose, saved) {
            (gif::DisposalMethod::Background, _) => {
                for y in fy.min(h)..y1 {
                    canvas[(y * w + fx.min(w)) * 4..(y * w + x1) * 4].fill(0);
                }
            }
            (gif::DisposalMethod::Previous, Some(saved)) => canvas = saved,
            _ => {}
        }
    }
    if shown.is_empty() {
        return Err(damaged());
    }
    let png = encode(&shown, w as u32, h as u32).map_err(|e| format!("cannot convert {name} to a PNG: {e}"))?;
    if png.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "{name} is {} MB once converted to an animated PNG; the boot screen takes at most {} MB. Use a shorter or smaller GIF.",
            png.len().div_ceil(MB),
            MAX_IMAGE_BYTES / MB
        ));
    }
    Ok(png)
}

fn encode(shown: &[Shown], w: u32, h: u32) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::High);
    if shown.len() == 1 {
        e.write_header()?.write_image_data(&shown[0].rgba)?;
        return Ok(out);
    }
    // Loops for ever, as GIF backgrounds do; the first frame is the default image too.
    e.set_animated(shown.len() as u32, 0)?;
    let mut writer = e.write_header()?;
    let (wu, hu) = (w as usize, h as usize);
    for (i, s) in shown.iter().enumerate() {
        let (x, y, fw, fh) = if i == 0 { (0, 0, wu, hu) } else { changed(&shown[i - 1].rgba, &s.rgba, wu, hu) };
        // The longest delay one frame can say; past it, as long as that.
        writer.set_frame_delay(s.delay_cs.min(u16::MAX as u32) as u16, 100)?;
        writer.reset_frame_position()?;
        writer.set_frame_dimension(fw as u32, fh as u32)?;
        writer.set_frame_position(x as u32, y as u32)?;
        writer.set_dispose_op(png::DisposeOp::None)?;
        writer.set_blend_op(png::BlendOp::Source)?;
        let mut data = Vec::with_capacity(fw * fh * 4);
        for row in y..y + fh {
            data.extend_from_slice(&s.rgba[(row * wu + x) * 4..(row * wu + x + fw) * 4]);
        }
        writer.write_image_data(&data)?;
    }
    writer.finish()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_render::assets::{decode_clip, decode_image};
    use nova_render::theme::Rgb;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    /// A GIF of `w` x `h` with frames (x, y, w, h, RGBA pixels, delay in cs, disposal).
    fn make_gif(w: u16, h: u16, frames: &[(u16, u16, u16, u16, Vec<[u8; 4]>, u16, gif::DisposalMethod)]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut out, w, h, &[]).unwrap();
            for (x, y, fw, fh, px, delay, dispose) in frames {
                let mut rgba: Vec<u8> = px.iter().flatten().copied().collect();
                let mut f = gif::Frame::from_rgba_speed(*fw, *fh, &mut rgba, 10);
                (f.left, f.top, f.delay, f.dispose) = (*x, *y, *delay, *dispose);
                e.write_frame(&f).unwrap();
            }
        }
        out
    }

    /// The pixel (x, y) of a clip frame as RGB.
    fn at(frame: &[u32], w: usize, x: usize, y: usize) -> [u8; 3] {
        let p = frame[y * w + x];
        [(p >> 16) as u8, (p >> 8) as u8, p as u8]
    }

    /// A tiny GIF with a moving dot, a transparent pixel, every disposal and odd delays plays in the
    /// bootloader's decoder as a browser plays it.
    #[test]
    fn tiny_gif_becomes_an_apng_the_bootloader_plays() {
        use gif::DisposalMethod::{Background, Keep, Previous};
        let gif = make_gif(
            4,
            3,
            &[
                // Red everywhere but one transparent pixel at (3, 2).
                (0, 0, 4, 3, [vec![RED; 11], vec![CLEAR]].concat(), 5, Keep),
                // A blue pixel at (1, 1), then cleared to transparent.
                (1, 1, 1, 1, vec![BLUE], 0, Background),
                // A blue pixel at (2, 1) over a transparent one at (3, 1), then put back.
                (2, 1, 2, 1, vec![BLUE, CLEAR], 20, Previous),
                // Nothing new over what frame 2 put back.
                (0, 0, 1, 1, vec![CLEAR], 7, Keep),
                // Nothing new again: its delay adds to the frame before.
                (0, 0, 1, 1, vec![CLEAR], 3, Keep),
            ],
        );
        let png = gif_to_png("dot.gif", &gif).unwrap();
        let bg = Rgb(0, 255, 0);
        let clip = decode_clip(&png, bg).expect("an animated PNG");
        assert_eq!((clip.width, clip.height), (4, 3));
        // 50 ms; 0 shows as 100 ms like a browser; 200 ms; 70 ms + 30 ms of the frame that changed nothing.
        assert_eq!(clip.delays_ms, [50, 100, 200, 100]);
        let f = &clip.frames;
        assert_eq!(f.len(), 4);
        let (red, blue, green) = ([255, 0, 0], [0, 0, 255], [0, 255, 0]);
        // Transparent shows the background colour.
        assert_eq!((at(&f[0], 4, 0, 0), at(&f[0], 4, 3, 2), at(&f[0], 4, 1, 1)), (red, green, red));
        assert_eq!((at(&f[1], 4, 1, 1), at(&f[1], 4, 2, 1)), (blue, red));
        // Frame 2 is drawn after frame 1 was cleared at (1, 1); its transparent pixel leaves red.
        assert_eq!((at(&f[2], 4, 1, 1), at(&f[2], 4, 2, 1), at(&f[2], 4, 3, 1)), (green, blue, red));
        // Frame 2 was put back as it was before it.
        assert_eq!((at(&f[3], 4, 1, 1), at(&f[3], 4, 2, 1)), (green, red));
        // The still image is the first frame.
        let still = decode_image(&png).unwrap();
        assert_eq!(still.rgba[..4], RED);
        // Later frames hold only what changed: smaller than full frames.
        assert!(png.len() < 400, "{} bytes", png.len());
    }

    #[test]
    fn one_picture_is_a_plain_png() {
        let gif = make_gif(2, 2, &[(0, 0, 2, 2, vec![BLUE; 4], 10, gif::DisposalMethod::Keep)]);
        let png = gif_to_png("still.gif", &gif).unwrap();
        assert!(decode_clip(&png, Rgb(0, 0, 0)).is_none());
        assert_eq!(decode_image(&png).unwrap().rgba, [BLUE; 4].concat());
    }

    #[test]
    fn refusals_are_in_plain_words() {
        assert_eq!(gif_to_png("x.gif", b"GIF89a nope").unwrap_err(), "x.gif is damaged or not a GIF image");
        assert_eq!(gif_to_png("x.gif", b"").unwrap_err(), "x.gif is damaged or not a GIF image");
        let wide = make_gif(3841, 1, &[(0, 0, 1, 1, vec![RED], 10, gif::DisposalMethod::Keep)]);
        assert_eq!(gif_to_png("wide.gif", &wide).unwrap_err(), "wide.gif is 3841x1; the boot screen shows images up to 3840x2160");
        // 3840x2160 frames are 33 MB each decoded: six fit in 192 MB, seven do not.
        let frames: Vec<_> = (0..7u16).map(|i| (i, 0, 1, 1, vec![if i % 2 == 0 { RED } else { BLUE }], 10, gif::DisposalMethod::Keep)).collect();
        let long = make_gif(3840, 2160, &frames);
        let err = gif_to_png("long.gif", &long).unwrap_err();
        assert!(err.starts_with("long.gif has too many frames for its size"), "{err}");
    }

    #[test]
    fn changed_finds_the_smallest_rectangle() {
        let a = vec![0u8; 5 * 4 * 4];
        let mut b = a.clone();
        assert_eq!(changed(&a, &b, 5, 4), (0, 0, 1, 1));
        b[(1 * 5 + 3) * 4] = 9;
        b[(2 * 5 + 1) * 4 + 3] = 9;
        assert_eq!(changed(&a, &b, 5, 4), (1, 1, 3, 2));
    }
}
