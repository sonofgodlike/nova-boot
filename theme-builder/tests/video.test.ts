import { describe, expect, it } from "vitest";
import { pack, stripRows, stripsFor, videoSteps, VIDEO_QUALITIES } from "../src/video";

const u32 = (b: Uint8Array, at: number) => new DataView(b.buffer, b.byteOffset).getUint32(at, true);
const text = (b: Uint8Array, at: number) => String.fromCharCode(...b.subarray(at, at + 4));

describe("video packing", () => {
  it("packs one strip per frame as version 1", () => {
    const out = pack(4, 2, 1, [[new Uint8Array([1, 2, 3])], [new Uint8Array(0)]]);
    expect(text(out, 0)).toBe("NVID");
    expect([u32(out, 4), u32(out, 8), u32(out, 12), u32(out, 16)]).toEqual([4, 2, 17, 2]);
    expect(u32(out, 20)).toBe(3);
    expect([...out.subarray(24, 27)]).toEqual([1, 2, 3]);
    expect(u32(out, 27)).toBe(0);
    expect(out.length).toBe(31);
  });

  it("packs strips as version 2: strips after the count, then each frame's strips in order", () => {
    const a = new Uint8Array([9, 9]);
    const b = new Uint8Array([7]);
    const out = pack(3840, 2160, 2, [[a, b], [new Uint8Array(0), a]]);
    expect(text(out, 0)).toBe("NVI2");
    expect([u32(out, 4), u32(out, 8), u32(out, 12), u32(out, 16), u32(out, 20)]).toEqual([3840, 2160, 17, 2, 2]);
    let at = 24;
    const read = () => {
      const len = u32(out, at);
      const bytes = [...out.subarray(at + 4, at + 4 + len)];
      at += 4 + len;
      return bytes;
    };
    expect([read(), read(), read(), read()]).toEqual([[9, 9], [7], [], [9, 9]]);
    expect(at).toBe(out.length);
  });

  it("refuses frames with the wrong number of strips", () => {
    expect(() => pack(8, 8, 2, [[new Uint8Array(1)]])).toThrow();
  });

  it("cuts strips as the boot screen reads them", () => {
    expect([0, 1, 2, 3].map((i) => stripRows(30, 4, i))).toEqual([[0, 7], [7, 15], [15, 22], [22, 30]]);
    expect([0, 1, 2, 3].map((i) => stripRows(2160, 4, i))).toEqual([[0, 540], [540, 1080], [1080, 1620], [1620, 2160]]);
    expect([stripsFor(1080), stripsFor(1440), stripsFor(2160), stripsFor(540)]).toEqual([1, 4, 4, 1]);
  });
});

describe("video quality", () => {
  it("offers 1080p (the default), 1440p and 4K", () => {
    expect(VIDEO_QUALITIES.map((q) => [q.id, q.w, q.h])).toEqual([["1080p", 1920, 1080], ["1440p", 2560, 1440], ["4k", 3840, 2160]]);
  });

  it("starts at the chosen size and steps down to the old smallest step", () => {
    for (const q of VIDEO_QUALITIES) {
      const steps = videoSteps(q.id);
      expect(steps[0]).toEqual({ w: q.w, h: q.h, quality: 0.7 });
      expect(steps[steps.length - 1]).toEqual({ w: 480, h: 270, quality: 0.3 });
      // Never bigger, never better than the step before.
      for (let i = 1; i < steps.length; i++) {
        expect(steps[i].w).toBeLessThanOrEqual(steps[i - 1].w);
        expect(steps[i].w * steps[i].quality).toBeLessThan(steps[i - 1].w * steps[i - 1].quality);
      }
    }
    expect(videoSteps("1080p").map((s) => s.w)).not.toContain(2560);
    expect(videoSteps("4k").map((s) => s.w)).toContain(1920);
  });
});
