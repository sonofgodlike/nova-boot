//! The bootloader decodes video strips on other cores from a fixed arena per core (16 MB in
//! nova-boot's `arena.rs`), which only ever grows during a job: what matters is the sum of every
//! allocation a decode makes, which `jpeg_cost` must not underestimate.

extern crate alloc;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "../src/testjpeg.rs"]
#[allow(dead_code)]
mod testjpeg;

use testjpeg::Kind;

/// Counts every byte allocated, like a bump arena that never frees.
struct Total;
static TOTAL: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Total {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TOTAL.fetch_add(layout.size(), Ordering::SeqCst);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    // The default `realloc` allocates anew (counted), as the arena does.
}

#[global_allocator]
static ALLOC: Total = Total;

/// The bootloader's arena heap per core.
const HEAP_BYTES: usize = 16 * 1024 * 1024;

/// Bytes allocated in all by decoding one JPEG (output buffer not counted).
fn decode_total(jpeg: &[u8], w: u32, h: u32) -> usize {
    use zune_core::bytestream::ZCursor;
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::DecoderOptions;
    let mut out = vec![0u8; (w * h * 3) as usize];
    let before = TOTAL.load(Ordering::SeqCst);
    let options = DecoderOptions::default().set_max_width(3840).set_max_height(2160).jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    d.decode_headers().unwrap();
    d.decode_into(&mut out).unwrap();
    drop(d);
    TOTAL.load(Ordering::SeqCst) - before
}

// One test only: the counter is shared by every thread.
#[test]
fn strip_decodes_stay_within_their_estimate() {
    for (w, h) in [(3840u32, 540u32), (3840, 1080), (1920, 270), (100, 36)] {
        for (subsample, kind) in [(false, Kind::Baseline), (true, Kind::Baseline), (false, Kind::Separate), (false, Kind::Progressive), (true, Kind::Progressive)] {
            let jpeg = testjpeg::encode_as(w, h, subsample, kind, &|x, y| [(x / 8) as u8, (y / 8) as u8, 128]);
            let used = decode_total(&jpeg, w, h);
            let cost = nova_render::video::jpeg_cost(&jpeg).unwrap();
            println!("{w}x{h} subsampled {subsample} sequential {}: {} KB in all, estimate {} KB", cost.sequential, used / 1024, cost.bytes / 1024);
            assert!(used <= cost.bytes, "{w}x{h} {subsample}: {used} > {}", cost.bytes);
            assert_eq!(cost.sequential, kind != Kind::Progressive);
            // A baseline 4K strip, even a whole 4K picture in one, fits a core's arena easily.
            if kind == Kind::Baseline {
                assert!(cost.bytes < HEAP_BYTES / 4, "{w}x{h}: {}", cost.bytes);
            }
        }
    }
}
