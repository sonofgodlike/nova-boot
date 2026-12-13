//! A tiny baseline JPEG encoder for tests: every 8x8 block is one flat colour (only DC
//! coefficients, quantised by 1), so pictures made of 8x8 tiles encode without loss.

use alloc::vec::Vec;

struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, code: u32, len: u32) {
        for i in (0..len).rev() {
            self.acc = self.acc << 1 | (code >> i & 1);
            self.n += 1;
            if self.n == 8 {
                let byte = self.acc as u8;
                self.out.push(byte);
                if byte == 0xff {
                    self.out.push(0);
                }
                self.acc = 0;
                self.n = 0;
            }
        }
    }
    fn finish(mut self) -> Vec<u8> {
        while self.n != 0 {
            self.put(1, 1);
        }
        self.out
    }
}

/// Canonical Huffman codes (code, length) for symbols 0..counts.sum() in order.
fn codes(counts: &[u8; 16]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut code = 0u32;
    for (i, &n) in counts.iter().enumerate() {
        for _ in 0..n {
            out.push((code, i as u32 + 1));
            code += 1;
        }
        code <<= 1;
    }
    out
}

const DC_COUNTS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const AC_COUNTS: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend_from_slice(&[0xff, marker]);
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
}

/// How [`encode_as`] lays the JPEG out.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Baseline (SOF0), every component in one scan.
    Baseline,
    /// Progressive (SOF2) with a single DC scan, which (the AC coefficients all being 0) gives
    /// the same picture.
    Progressive,
    /// Baseline with each component in its own scan (no chroma subsampling).
    Separate,
}

/// Encodes `w`x`h` pixels; `ycc(x, y)` gives a pixel's (Y, Cb, Cr). With `subsample` the chroma
/// is 4:2:0 (taken at the top-left pixel of each 16x16 MCU).
pub fn encode(w: u32, h: u32, subsample: bool, ycc: &dyn Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    encode_as(w, h, subsample, Kind::Baseline, ycc)
}

/// Like [`encode`], laid out as `kind` says.
pub fn encode_as(w: u32, h: u32, subsample: bool, kind: Kind, ycc: &dyn Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    assert!(!(subsample && kind == Kind::Separate));
    let progressive = kind == Kind::Progressive;
    let mut out = alloc::vec![0xff, 0xd8];
    let mut dqt = alloc::vec![0u8];
    dqt.extend_from_slice(&[1u8; 64]);
    segment(&mut out, 0xdb, &dqt);
    let luma = if subsample { 0x22 } else { 0x11 };
    let mut sof = alloc::vec![8];
    sof.extend_from_slice(&(h as u16).to_be_bytes());
    sof.extend_from_slice(&(w as u16).to_be_bytes());
    sof.extend_from_slice(&[3, 1, luma, 0, 2, 0x11, 0, 3, 0x11, 0]);
    segment(&mut out, if progressive { 0xc2 } else { 0xc0 }, &sof);
    let mut dht = alloc::vec![0x00];
    dht.extend_from_slice(&DC_COUNTS);
    dht.extend(0..12u8);
    dht.push(0x10);
    dht.extend_from_slice(&AC_COUNTS);
    dht.push(0);
    segment(&mut out, 0xc4, &dht);

    let dc = codes(&DC_COUNTS);
    let mut pred = [0i32; 3];
    let mut block = |bits: &mut Bits, c: usize, v: u8| {
        let value = 8 * (v as i32 - 128);
        let diff = value - pred[c];
        pred[c] = value;
        let size = 32 - diff.unsigned_abs().leading_zeros();
        bits.put(dc[size as usize].0, dc[size as usize].1);
        let extra = if diff < 0 { (diff - 1) as u32 } else { diff as u32 };
        bits.put(extra & ((1u32 << size) - 1), size);
        if !progressive {
            bits.put(0, 1); // end of block
        }
    };
    let at = |x: u32, y: u32| ycc(x.min(w - 1), y.min(h - 1));
    if kind == Kind::Separate {
        for c in 0..3u8 {
            segment(&mut out, 0xda, &[1, c + 1, 0, 0, 63, 0]);
            let mut bits = Bits { out, acc: 0, n: 0 };
            for y in (0..h).step_by(8) {
                for x in (0..w).step_by(8) {
                    block(&mut bits, c as usize, at(x, y)[c as usize]);
                }
            }
            out = bits.finish();
        }
    } else {
        // Spectral selection 0..=63, or only the DC coefficient (0..=0) for the progressive scan.
        segment(&mut out, 0xda, &[3, 1, 0, 2, 0, 3, 0, 0, if progressive { 0 } else { 63 }, 0]);
        let mcu = if subsample { 16 } else { 8 };
        let mut bits = Bits { out, acc: 0, n: 0 };
        for my in (0..h).step_by(mcu) {
            for mx in (0..w).step_by(mcu) {
                for by in (0..mcu as u32).step_by(8) {
                    for bx in (0..mcu as u32).step_by(8) {
                        block(&mut bits, 0, at(mx + bx, my + by)[0]);
                    }
                }
                block(&mut bits, 1, at(mx, my)[1]);
                block(&mut bits, 2, at(mx, my)[2]);
            }
        }
        out = bits.finish();
    }
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}
