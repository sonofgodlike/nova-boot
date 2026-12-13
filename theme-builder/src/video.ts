/**
 * Turns a video into the boot screen's "NVID" background: a header and JPEGs for each frame
 * (nova-render `video.rs`). Above 1080p each frame is cut into horizontal strips ("NVI2"), which
 * the boot screen decodes on several cores at once. The window's own video decoder does the work.
 */

const MAX_SECONDS = 30;
/** 60 frames a second at most. */
const DELAY_MS = 17;
const MAX_BYTES = 240 * 1024 * 1024;

export type VideoQuality = "1080p" | "1440p" | "4k";
/** The sizes a video may be converted at; the first is the default. */
export const VIDEO_QUALITIES: readonly { id: VideoQuality; label: string; w: number; h: number }[] = [
  { id: "1080p", label: "1080p", w: 1920, h: 1080 },
  { id: "1440p", label: "1440p", w: 2560, h: 1440 },
  { id: "4k", label: "4K", w: 3840, h: 2160 },
];

type Step = { w: number; h: number; quality: number };
/** Sizes tried below the chosen one, largest first. */
const SMALLER = [
  [2560, 1440],
  [1920, 1080],
  [1600, 900],
  [1280, 720],
  [960, 540],
  [768, 432],
  [640, 360],
];

/**
 * Tried in turn until the video fits: the chosen size, then smaller sizes and lower JPEG quality,
 * down to what the app always ended with.
 */
export function videoSteps(quality: VideoQuality): Step[] {
  const top = VIDEO_QUALITIES.find((q) => q.id === quality) ?? VIDEO_QUALITIES[0];
  const steps: Step[] = [{ w: top.w, h: top.h, quality: 0.7 }, { w: top.w, h: top.h, quality: 0.45 }];
  for (const [w, h] of SMALLER) if (w < top.w) steps.push({ w, h, quality: 0.45 });
  steps.push({ w: 640, h: 360, quality: 0.3 }, { w: 480, h: 270, quality: 0.3 });
  return steps;
}

/** How many strips a frame `height` rows high is cut into. */
export function stripsFor(height: number): number {
  return height > 1080 ? 4 : 1;
}

/** Rows `[from, to)` of strip `i` of `strips`, as the boot screen reads them. */
export function stripRows(height: number, strips: number, i: number): [number, number] {
  return [Math.floor((i * height) / strips), Math.floor(((i + 1) * height) / strips)];
}

export function isVideo(path: string): boolean {
  return /\.(mp4|webm|m4v|mov)$/i.test(path);
}

function once(video: HTMLVideoElement, event: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const done = (ok: boolean) => {
      clearTimeout(timer);
      video.removeEventListener(event, good);
      video.removeEventListener("error", bad);
      if (ok) resolve();
      else reject(new Error("This video cannot be read. Try an MP4 (H.264) or WebM file."));
    };
    const good = () => done(true);
    const bad = () => done(false);
    const timer = setTimeout(bad, 10_000);
    video.addEventListener(event, good);
    video.addEventListener("error", bad);
  });
}

export async function convertVideo(file: Blob, progress: (message: string) => void, quality: VideoQuality = "1080p"): Promise<Uint8Array> {
  const steps = videoSteps(quality);
  const url = URL.createObjectURL(file);
  const video = document.createElement("video");
  video.muted = true;
  video.preload = "auto";
  try {
    const loaded = once(video, "loadeddata");
    video.src = url;
    await loaded;
    const length = video.duration;
    if (!Number.isFinite(length) || length <= 0) throw new Error("This video does not say how long it is. Save it as an MP4 first.");
    // A hair over 30 s is how many 30 s files measure.
    if (length > MAX_SECONDS + 0.1) throw new Error(`The video is ${Math.ceil(length)} seconds long; at most ${MAX_SECONDS} seconds are allowed.`);
    if (!video.videoWidth || !video.videoHeight) throw new Error("This file has no picture.");

    const canvas = document.createElement("canvas");
    const context = canvas.getContext("2d");
    if (!context) throw new Error("The video could not be converted.");
    const count = Math.max(1, Math.floor((Math.min(length, MAX_SECONDS) * 1000) / DELAY_MS));

    const strip = document.createElement("canvas");
    const stripContext = strip.getContext("2d");
    if (!stripContext) throw new Error("The video could not be converted.");
    const jpeg = async (from: HTMLCanvasElement, quality: number): Promise<Uint8Array> => {
      const blob = await new Promise<Blob | null>((r) => from.toBlob(r, "image/jpeg", quality));
      if (!blob) throw new Error("The video could not be converted.");
      return new Uint8Array(await blob.arrayBuffer());
    };

    /** Frame `i` as JPEGs (one per strip) at one step's size and quality. */
    const grab = async (i: number, { w, h, quality }: Step): Promise<Uint8Array[]> => {
      const scale = Math.min(1, w / video.videoWidth, h / video.videoHeight);
      const width = Math.max(2, Math.round((video.videoWidth * scale) / 2) * 2);
      const height = Math.max(2, Math.round((video.videoHeight * scale) / 2) * 2);
      if (canvas.width !== width || canvas.height !== height) {
        canvas.width = width;
        canvas.height = height;
      }
      const seeked = once(video, "seeked");
      video.currentTime = ((i + 0.5) * DELAY_MS) / 1000;
      await seeked;
      context.drawImage(video, 0, 0, width, height);
      const strips = stripsFor(height);
      if (strips === 1) return [await jpeg(canvas, quality)];
      const out: Uint8Array[] = [];
      for (let s = 0; s < strips; s++) {
        const [y0, y1] = stripRows(height, strips, s);
        if (strip.width !== width || strip.height !== y1 - y0) {
          strip.width = width;
          strip.height = y1 - y0;
        }
        stripContext.drawImage(canvas, 0, y0, width, y1 - y0, 0, 0, width, y1 - y0);
        out.push(await jpeg(strip, quality));
      }
      return out;
    };
    const equal = (a: Uint8Array, b: Uint8Array) => a.length === b.length && a.every((byte, at) => byte === b[at]);
    const size = (frame: Uint8Array[]) => frame.reduce((n, s) => n + s.length, 0);

    // Guess the step from a few frames, so a big video is not converted over and over.
    progress("Checking the video's size…");
    let first = 0;
    for (; first < steps.length - 1; first++) {
      let bytes = 0;
      const samples = Math.min(8, Math.floor(count / 2));
      for (let n = 0; n < samples; n++) {
        const i = Math.floor((n * count) / samples);
        const one = await grab(i, steps[first]);
        const two = await grab(i + 1, steps[first]);
        bytes += size(one) + two.reduce((sum, s, at) => sum + (equal(s, one[at]) ? 0 : s.length), 0);
      }
      if (samples === 0 || (bytes / (samples * 2)) * count <= MAX_BYTES * 0.95) break;
    }

    for (let step = first; step < steps.length; step++) {
      const frames: Uint8Array[][] = [];
      let previous: Uint8Array[] = [];
      let total = 24;
      let fits = true;
      for (let i = 0; i < count && fits; i++) {
        const strips = await grab(i, steps[step]);
        // A video slower than 60 frames a second repeats frames: repeated strips are stored empty.
        const frame = strips.map((s, at) => (i > 0 && previous[at] && equal(s, previous[at]) ? new Uint8Array(0) : s));
        previous = strips;
        frames.push(frame);
        total += 4 * frame.length + size(frame);
        // Give up early on a step that is clearly going to be too big.
        const tooBig = step < steps.length - 1 && i >= 120 && (total / (i + 1)) * count > MAX_BYTES * 1.15;
        fits = total <= MAX_BYTES && !tooBig;
        if (i % 30 === 0) progress(`Converting the video… ${Math.round((i / count) * 100)}%`);
      }
      if (fits) return pack(canvas.width, canvas.height, stripsFor(canvas.height), frames);
      progress("The video is large; trying again at a smaller size…");
    }
    throw new Error("The video is too detailed to fit on the boot drive. Try a shorter one.");
  } finally {
    video.removeAttribute("src");
    URL.revokeObjectURL(url);
  }
}

/**
 * The file: version 1 ("NVID") with one strip per frame, else version 2 ("NVI2") with the strip
 * count after the frame count. Each frame lists its strips' JPEGs; an empty one repeats that
 * strip of the frame before.
 */
export function pack(width: number, height: number, strips: number, frames: Uint8Array[][]): Uint8Array {
  if (frames.some((f) => f.length !== strips)) throw new Error("The video could not be converted.");
  const v2 = strips > 1;
  const head = v2 ? 24 : 20;
  const total = frames.reduce((n, f) => n + f.reduce((m, s) => m + 4 + s.length, 0), head);
  const out = new Uint8Array(total);
  const view = new DataView(out.buffer);
  out.set(v2 ? [0x4e, 0x56, 0x49, 0x32] : [0x4e, 0x56, 0x49, 0x44], 0); // "NVI2" or "NVID"
  [width, height, DELAY_MS, frames.length, ...(v2 ? [strips] : [])].forEach((v, i) => view.setUint32(4 + i * 4, v, true));
  let at = head;
  for (const frame of frames) {
    for (const s of frame) {
      view.setUint32(at, s.length, true);
      out.set(s, at + 4);
      at += 4 + s.length;
    }
  }
  return out;
}
