/**
 * Turns a video into the boot screen's "NVID" background: a header and one JPEG per frame
 * (nova-render `video.rs`). The window's own video decoder does the work.
 */

const MAX_SECONDS = 30;
/** 60 frames a second at most. */
const DELAY_MS = 17;
const MAX_BYTES = 240 * 1024 * 1024;
/** Tried in turn until the video fits: the largest size, then the JPEG quality. */
const STEPS = [
  { w: 960, h: 540, quality: 0.7 },
  { w: 960, h: 540, quality: 0.45 },
  { w: 768, h: 432, quality: 0.45 },
  { w: 640, h: 360, quality: 0.45 },
  { w: 640, h: 360, quality: 0.3 },
  { w: 480, h: 270, quality: 0.3 },
];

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

export async function convertVideo(file: Blob, progress: (message: string) => void): Promise<Uint8Array> {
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

    /** Frame `i` as a JPEG at one step's size and quality. */
    const grab = async (i: number, { w, h, quality }: (typeof STEPS)[number]): Promise<Uint8Array> => {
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
      const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, "image/jpeg", quality));
      if (!blob) throw new Error("The video could not be converted.");
      return new Uint8Array(await blob.arrayBuffer());
    };
    const equal = (a: Uint8Array, b: Uint8Array) => a.length === b.length && a.every((byte, at) => byte === b[at]);

    // Guess the step from a few frames, so a big video is not converted over and over.
    progress("Checking the video's size…");
    let first = 0;
    for (; first < STEPS.length - 1; first++) {
      let bytes = 0;
      const samples = Math.min(8, Math.floor(count / 2));
      for (let n = 0; n < samples; n++) {
        const i = Math.floor((n * count) / samples);
        const one = await grab(i, STEPS[first]);
        const two = await grab(i + 1, STEPS[first]);
        bytes += one.length + (equal(one, two) ? 0 : two.length);
      }
      if (samples === 0 || (bytes / (samples * 2)) * count <= MAX_BYTES * 0.95) break;
    }

    for (let step = first; step < STEPS.length; step++) {
      const frames: Uint8Array[] = [];
      let previous: Uint8Array = new Uint8Array(0);
      let total = 20;
      let fits = true;
      for (let i = 0; i < count && fits; i++) {
        const jpeg = await grab(i, STEPS[step]);
        // A video slower than 60 frames a second repeats frames: those are stored empty.
        const same = i > 0 && equal(jpeg, previous);
        const frame = same ? new Uint8Array(0) : jpeg;
        previous = jpeg;
        frames.push(frame);
        total += 4 + frame.length;
        // Give up early on a step that is clearly going to be too big.
        const tooBig = step < STEPS.length - 1 && i >= 120 && (total / (i + 1)) * count > MAX_BYTES * 1.15;
        fits = total <= MAX_BYTES && !tooBig;
        if (i % 30 === 0) progress(`Converting the video… ${Math.round((i / count) * 100)}%`);
      }
      if (fits) return pack(canvas.width, canvas.height, frames, total);
      progress("The video is large; trying again at a smaller size…");
    }
    throw new Error("The video is too detailed to fit on the boot drive. Try a shorter one.");
  } finally {
    video.removeAttribute("src");
    URL.revokeObjectURL(url);
  }
}

function pack(width: number, height: number, frames: Uint8Array[], total: number): Uint8Array {
  const out = new Uint8Array(total);
  const view = new DataView(out.buffer);
  out.set([0x4e, 0x56, 0x49, 0x44], 0); // "NVID"
  [width, height, DELAY_MS, frames.length].forEach((v, i) => view.setUint32(4 + i * 4, v, true));
  let at = 20;
  for (const frame of frames) {
    view.setUint32(at, frame.length, true);
    out.set(frame, at + 4);
    at += 4 + frame.length;
  }
  return out;
}
