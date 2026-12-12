/**
 * Turns a video into the boot screen's "NVID" background: a header and one JPEG per frame
 * (nova-render `video.rs`). The window's own video decoder does the work.
 */

const MAX_SECONDS = 30;
const FPS = 15;
const MAX_W = 960;
const MAX_H = 540;
const MAX_BYTES = 40 * 1024 * 1024;
const QUALITIES = [0.75, 0.55, 0.35];

export function pickVideo(): Promise<File | null> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = "video/mp4,video/webm,.mp4,.webm,.m4v,.mov";
    input.addEventListener("change", () => resolve(input.files?.[0] ?? null));
    input.addEventListener("cancel", () => resolve(null));
    input.click();
  });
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

export async function convertVideo(file: File, progress: (message: string) => void): Promise<Uint8Array> {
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

    const scale = Math.min(1, MAX_W / video.videoWidth, MAX_H / video.videoHeight);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(2, Math.round((video.videoWidth * scale) / 2) * 2);
    canvas.height = Math.max(2, Math.round((video.videoHeight * scale) / 2) * 2);
    const context = canvas.getContext("2d");
    if (!context) throw new Error("The video could not be converted.");
    const count = Math.max(1, Math.floor(Math.min(length, MAX_SECONDS) * FPS));

    for (const quality of QUALITIES) {
      const frames: Uint8Array[] = [];
      let total = 20;
      for (let i = 0; i < count && total <= MAX_BYTES; i++) {
        const seeked = once(video, "seeked");
        video.currentTime = (i + 0.5) / FPS;
        await seeked;
        context.drawImage(video, 0, 0, canvas.width, canvas.height);
        const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, "image/jpeg", quality));
        if (!blob) throw new Error("The video could not be converted.");
        const jpeg = new Uint8Array(await blob.arrayBuffer());
        frames.push(jpeg);
        total += 4 + jpeg.length;
        if (i % FPS === 0) progress(`Converting the video… ${Math.round((i / count) * 100)}%`);
      }
      if (total <= MAX_BYTES) return pack(canvas.width, canvas.height, frames, total);
      progress("The video is large; trying again at lower quality…");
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
  [width, height, Math.round(1000 / FPS), frames.length].forEach((v, i) => view.setUint32(4 + i * 4, v, true));
  let at = 20;
  for (const frame of frames) {
    view.setUint32(at, frame.length, true);
    out.set(frame, at + 4);
    at += 4 + frame.length;
  }
  return out;
}
