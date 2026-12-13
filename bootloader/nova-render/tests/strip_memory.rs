//! The bootloader decodes video strips on other cores from a fixed arena per core (16 MB in
//! nova-boot's `arena.rs`): a 4K strip must decode in under half of that.

extern crate alloc;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../src/testjpeg.rs"]
#[allow(dead_code)]
mod testjpeg;

struct Peak;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Peak {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
        PEAK.fetch_max(now, Ordering::SeqCst);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::SeqCst);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Peak = Peak;

/// Bytes allocated at most by decoding one strip (output buffer not counted), for 4:4:4 and 4:2:0.
#[test]
fn a_4k_strip_decodes_in_little_memory() {
    use zune_core::bytestream::ZCursor;
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::DecoderOptions;
    let (w, h) = (3840u32, 540u32);
    for subsample in [false, true] {
        let jpeg = testjpeg::encode(w, h, subsample, &|x, y| [(x / 8) as u8, (y / 8) as u8, 128]);
        let mut out = vec![0u8; (w * h * 3) as usize];
        let before = NOW.load(Ordering::SeqCst);
        PEAK.store(before, Ordering::SeqCst);
        let options = DecoderOptions::default().set_max_width(3840).set_max_height(2160).jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&jpeg[..]), options);
        d.decode_headers().unwrap();
        d.decode_into(&mut out).unwrap();
        drop(d);
        let used = PEAK.load(Ordering::SeqCst) - before;
        println!("4K strip, subsampled {subsample}: {} KB at most", used / 1024);
        assert!(used < 8 * 1024 * 1024, "{used} bytes");
    }
}
