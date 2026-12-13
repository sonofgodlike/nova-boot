// Screens, panels and the live preview. Pure editing logic lives in editor.ts.

import { convertVideo, isVideo, VIDEO_QUALITIES, type VideoQuality } from "./video";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask } from "@tauri-apps/plugin-dialog";
import {
  clampInt,
  defaultTextEl,
  editEntries,
  elementBox,
  entryAt,
  folderName,
  frameScale,
  handleAt,
  hitTest,
  isDirty,
  measurerFrom,
  moveElement,
  moveSelection,
  PREVIEW_COUNTDOWN,
  problemLines,
  resizeRect,
  selectedAfter,
  textsToMeasure,
  themeJson,
  toFramePoint,
  toPercent,
  uniqueFamily,
  type ArrowKey,
  type ElementId,
  type EntryEdit,
  type Handle,
  type TextId,
  type TextMeasurer,
} from "./editor";
import {
  defaultEffect,
  defaultEntries,
  pointerOf,
  EASINGS,
  LIMITS,
  MOTION_LIMITS,
  POINTER_LIMITS,
  PREVIEW_SIZES,
  withDefaults,
  type Box,
  type Glass,
  type Button,
  type Effect,
  type EffectKind,
  type Label,
  type Len,
  type Problem,
  type Rect,
  type TextEl,
  type Theme,
  type ViewEntry,
} from "./model";
import {
  bezierText,
  clampPoint,
  EASING_NAMES,
  launch,
  motionArgs,
  newClock,
  parseEasing,
  pause,
  replay,
  resume,
  selectionChanged,
  usesClock,
  type Bezier,
  type Clock,
} from "./motion";
import { applyPreset, PRESETS } from "./presets";
import {
  ACTION_CHOICES,
  ACTION_LABELS,
  actionChoice,
  actionFor,
  defaultButton,
  defaultLabel,
  editList,
  extraThemePath,
  themeFolderName,
  WIDGET_LIMITS,
  type ActionChoice,
  type ListEdit,
} from "./widgets";

/** What the editor shows: the theme, the folder its files are in, and the sample menu. */
interface Session {
  theme: Theme;
  /** Folder the theme's files are in: the app's working folder for a new theme until it is saved. */
  dir: string;
  /** Folder Save writes to without asking: where the theme was opened from or last saved. */
  savedTo: string | null;
  /** `themeJson` of the theme as last opened or saved, to tell whether there are unsaved changes. */
  saved: string;
  /** What was wrong in theme.json when it was opened (replaced with stand-ins); listed until saved. */
  openProblems: Problem[];
  name: string;
  entries: ViewEntry[];
  selected: number;
  countdown: number | null;
  size: readonly [number, number];
  /** Element selected in the left list or on the canvas. */
  element: ElementId;
  /** Text elements, the menu panel and the live background as they were when switched off, to restore when switched on. */
  stash: { title?: TextEl; countdown?: TextEl; hint?: TextEl; panel?: Box; effect?: Effect };
  /** The preview's animation clock (motion.ts). */
  clock: Clock;
  /** The theme as it was before the first preset was applied, until the theme is saved. */
  beforePreset: Theme | null;
}

/** Smallest menu width/height a resize leaves, in frame pixels. */
const MIN_MENU = 20;
/** Handle size and grab reach, in screen pixels. */
const HANDLE = 8;
const U16_MAX = 65535;
const I32_MAX = 2147483647;
/** Percent inputs are kept within ±this. */
const PCT_LIMIT = 1000;

function el<T extends HTMLElement>(id: string): T {
  const e = document.getElementById(id);
  if (!e) throw new Error(`missing #${id}`);
  return e as T;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

// ---------------------------------------------------------------------------------------------
// Files: the backend shows the dialogs and only uses what was picked in them (files.rs).

type DialogKind = "image" | "background" | "font" | "theme" | "target";

/** Shows one of the app's file dialogs; `null` when cancelled. */
function pick(kind: DialogKind): Promise<string | null> {
  return invoke<string | null>("pick", { kind });
}

interface NewTheme {
  dir: string;
  themeJson: string;
}

interface Opened {
  dir: string;
  /** The theme to edit, repaired when theme.json had problems; `null` when it is not usable at all. */
  themeJson: string | null;
  originalJson: string;
  problems: Problem[];
}

interface AddedFile {
  file: string;
  family: string | null;
}

type WriteResult = { kind: "done"; missing: string[] } | { kind: "needsConfirm"; existing: string[] } | { kind: "invalid"; problems: Problem[] };

let session: Session | null = null;

/** Shows `text` where the user is looking: the start screen or the editor's status bar. */
function say(text: string): void {
  el(session ? "editor-status" : "start-status").textContent = text;
}

/** Runs a button's action, showing any failure in words. */
function run(action: () => Promise<void>): () => void {
  return () => {
    say("");
    action().catch((e) => say(describeError(e)));
  };
}

function dirty(): boolean {
  return session !== null && isDirty(session.theme, session.saved);
}

/** True when there are no unsaved changes, or the user agrees to lose them. */
async function discardChanges(): Promise<boolean> {
  if (!session || !dirty()) return true;
  return ask(`"${session.name}" has changes that are not saved. Discard them?`, {
    title: "Unsaved changes",
    kind: "warning",
    okLabel: "Discard changes",
    cancelLabel: "Keep editing",
  });
}

async function newTheme(): Promise<void> {
  if (!(await discardChanges())) return;
  const background = await pick("background");
  if (!background) return;
  say("Adding the background…");
  const t = await invoke<NewTheme>("new_theme", { background });
  showEditor(withDefaults(JSON.parse(t.themeJson) as Theme), t.dir, "New theme", null);
  say("New theme. Save it to choose the folder it lives in.");
  if (isVideo(background) && session) await setVideoBackground(session, background);
}

async function openTheme(): Promise<void> {
  if (!(await discardChanges())) return;
  const dir = await pick("theme");
  if (!dir) return;
  const o = await invoke<Opened>("open_theme", { dir });
  if (o.themeJson === null) {
    say([`${folderName(o.dir)} cannot be opened:`, ...problemLines(o.problems)].join("\n"));
    return;
  }
  // Settings added since the theme was written get their defaults, which change nothing.
  const theme = withDefaults(JSON.parse(o.themeJson) as Theme);
  // A repaired theme starts with unsaved changes: nothing is written until the user saves.
  const saved = o.problems.length > 0 ? o.originalJson : themeJson(theme);
  showEditor(theme, o.dir, folderName(o.dir), o.dir, saved, o.problems);
  if (o.problems.length > 0) say("theme.json had problems (listed above); they were replaced with default values. Save to keep the fixes.");
}

/** Asks before files in `target` are replaced; true to go ahead. */
function confirmReplace(target: string, existing: string[]): Promise<boolean> {
  const list = existing.length > 6 ? [...existing.slice(0, 6), `and ${existing.length - 6} more`] : existing;
  return ask(`${target} already has:\n\n${list.join("\n")}\n\nReplace them with this theme's files? Other files there are left alone.`, {
    title: "Replace files?",
    kind: "warning",
    okLabel: "Replace",
    cancelLabel: "Cancel",
  });
}

/** Writes the theme with `command` ("save_theme" or "export_theme"), asking before replacing files. */
async function writeTheme(command: string, s: Session, json: string, target: string, create = false): Promise<WriteResult> {
  const args = { dir: s.dir, themeJson: json, target, ...(create ? { create } : {}) };
  let r = await invoke<WriteResult>(command, { ...args, overwrite: false });
  if (r.kind === "needsConfirm") {
    if (!(await confirmReplace(target, r.existing))) return r;
    r = await invoke<WriteResult>(command, { ...args, overwrite: true });
  }
  return r;
}

/** Saves into the theme's folder, or the first time into a folder the user picks. */
async function save(): Promise<void> {
  const s = session;
  if (!s) return;
  const json = themeJson(s.theme);
  const target = s.savedTo ?? (await pick("target"));
  if (!target) return;
  const r = await writeTheme("save_theme", s, json, target);
  if (r.kind !== "done") {
    say("Not saved.");
    return;
  }
  s.dir = target;
  s.savedTo = target;
  s.saved = json;
  s.name = folderName(target);
  s.openProblems = [];
  s.beforePreset = null;
  showPresets();
  showName();
  say(r.missing.length > 0 ? `Saved to ${target}, without these files, which were missing: ${r.missing.join(", ")}` : `Saved to ${target}`);
  requestPreview();
}

async function exportTheme(): Promise<void> {
  const s = session;
  if (!s) return;
  const json = themeJson(s.theme);
  const target = await pick("target");
  if (!target) return;
  const r = await writeTheme("export_theme", s, json, target);
  if (r.kind === "invalid") {
    showProblems(r.problems);
    say("Not exported: fix the problems listed under the top bar first.");
  } else if (r.kind === "done") {
    say(`Exported to ${target}. On the PC, its files go in \\EFI\\nova-boot\\theme\\ on the EFI system partition.`);
  } else {
    say("Not exported.");
  }
}

/** Exports into `EFI\nova-boot\themes\<name>\` on a drive the user picks: one more theme the boot screen can switch to. */
async function exportExtraTheme(): Promise<void> {
  const s = session;
  if (!s) return;
  const name = window.prompt("Name of the extra theme (the boot screen lists it by this name):", s.name);
  if (name === null) return;
  const folder = themeFolderName(name);
  if (!folder) {
    say("Choose another name: that one cannot be a folder name on the boot drive.");
    return;
  }
  say("Choose the boot drive (or its EFI\\nova-boot folder).");
  const target = await pick("target");
  if (!target) {
    say("");
    return;
  }
  const path = extraThemePath(target, folder);
  const r = await writeTheme("export_theme", s, themeJson(s.theme), path, true);
  if (r.kind === "invalid") {
    showProblems(r.problems);
    say("Not exported: fix the problems listed under the top bar first.");
  } else if (r.kind === "done") {
    say(`Exported to ${path}. A button with the action "Next theme" or "Theme list" switches to it on the boot screen.`);
  } else {
    say("Not exported.");
  }
}

/** Copies a picked image or font into the theme's folder; `null` when the dialog was cancelled. */
async function addFile(s: Session, kind: "image" | "background" | "font"): Promise<AddedFile | null> {
  const source = await pick(kind);
  if (!source) return null;
  return invoke<AddedFile>("add_file", { dir: s.dir, source, kind });
}

async function addFont(): Promise<void> {
  const s = session;
  if (!s) return;
  if (s.theme.fonts.length >= LIMITS.maxFonts) {
    say(`A theme can have at most ${LIMITS.maxFonts} fonts.`);
    return;
  }
  const added = await addFile(s, "font");
  if (!added || session !== s) return;
  const family = uniqueFamily(s.theme, added.family ?? "Font");
  s.theme.fonts.push({ file: added.file, family });
  renderProperties();
  changed();
  say(`Added the font "${family}". Pick it in a Font list.`);
}

async function setBackground(): Promise<void> {
  const s = session;
  if (!s) return;
  const source = await pick("background");
  if (!source) return;
  if (isVideo(source)) return setVideoBackground(s, source);
  if (/\.gif$/i.test(source)) say("Converting the GIF to an animated PNG…");
  const added = await invoke<AddedFile>("add_file", { dir: s.dir, source, kind: "background" });
  if (session !== s) return;
  s.theme.background.image = added.file;
  if (/\.gif$/i.test(source)) say(`The GIF was converted to ${added.file}, an animated PNG the boot screen can play.`);
  renderProperties();
  changed();
}

/** The size videos are converted at (an app setting, not part of the theme). */
let videoQuality: VideoQuality = "1080p";

/** Picks the size the next video is converted at; sharper sizes make larger files. */
function videoQualityInput(): HTMLSelectElement {
  const input = node("select");
  for (const q of VIDEO_QUALITIES) input.add(new Option(q.label, q.id));
  input.value = videoQuality;
  input.title = "Size the next video is converted at. Larger is sharper on big screens but makes a bigger file.";
  input.addEventListener("change", () => (videoQuality = input.value as VideoQuality));
  return input;
}

/** Makes a picked video of at most 30 seconds the looping background. */
async function setVideoBackground(s: Session, source: string): Promise<void> {
  try {
    say("Reading the video…");
    const data = await invoke<ArrayBuffer>("read_video", { source });
    const type = /\.webm$/i.test(source) ? "video/webm" : "video/mp4";
    const bytes = await convertVideo(new Blob([data], { type }), say, videoQuality);
    const added = await invoke<AddedFile>("add_video", bytes, {
      headers: { dir: encodeURIComponent(s.dir), name: encodeURIComponent(source.replace(/^.*[\\/]/, "")) },
    });
    if (session !== s) return;
    s.theme.background.image = added.file;
    say("The video is now the background. It loops on the boot screen.");
    renderProperties();
    changed();
  } catch (e) {
    say(e instanceof Error ? e.message : String(e));
  }
}

async function chooseIcon(iconClass: string): Promise<void> {
  const s = session;
  if (!s) return;
  const added = await addFile(s, "image");
  if (!added || session !== s) return;
  s.theme.icons[iconClass] = added.file;
  renderProperties();
  changed();
}

export function startApp(): void {
  el("start").hidden = false;
  el("start-new").addEventListener("click", run(newTheme));
  el("start-open").addEventListener("click", run(openTheme));
  el("top-new").addEventListener("click", run(newTheme));
  el("top-open").addEventListener("click", run(openTheme));
  el("top-font").addEventListener("click", run(addFont));
  el("top-save").addEventListener("click", run(save));
  el("top-export").addEventListener("click", run(exportTheme));
  el("top-export-extra").addEventListener("click", run(exportExtraTheme));
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "s") {
      e.preventDefault();
      if (session) run(save)();
    }
  });
  void getCurrentWindow().onCloseRequested(async (event) => {
    if (!dirty()) return;
    const question = `"${session!.name}" has changes that are not saved. Close without saving?`;
    try {
      const close = await ask(question, { title: "Unsaved changes", kind: "warning", okLabel: "Close without saving", cancelLabel: "Keep editing" });
      if (!close) event.preventDefault();
    } catch {
      // The native dialog failed: still ask, so the window can always be closed.
      if (!window.confirm(question)) event.preventDefault();
    }
  });

  const sizes = el<HTMLSelectElement>("preview-size");
  for (const [w, h] of PREVIEW_SIZES) sizes.add(new Option(`${w} x ${h}`, `${w}x${h}`));
  sizes.addEventListener("change", () => {
    if (!session) return;
    session.size = PREVIEW_SIZES[sizes.selectedIndex];
    requestPreview();
  });

  const presets = el<HTMLSelectElement>("top-presets");
  presets.addEventListener("change", () => {
    const id = presets.value;
    presets.selectedIndex = 0;
    if (id) run(() => choosePreset(id))();
  });
  showPresets();

  el("anim-play").addEventListener("click", togglePlay);
  el("anim-replay").addEventListener("click", replayEntrance);
  el("anim-launch").addEventListener("click", previewLaunch);

  wireCanvas();
}

// ---------------------------------------------------------------------------------------------
// Presets: complete looks (presets.ts). The theme before the first one is kept until saving.

/** The Presets list: a heading, every look, and a way back while there is one. */
function showPresets(): void {
  const list = el<HTMLSelectElement>("top-presets");
  const back = session?.beforePreset ? [new Option("Restore the look before presets", "restore")] : [];
  const heading = new Option("Presets…", "");
  heading.disabled = true;
  list.replaceChildren(heading, ...PRESETS.map((p) => new Option(`${p.name}: ${p.about}`, p.id)), ...back);
  list.selectedIndex = 0;
}

async function choosePreset(id: string): Promise<void> {
  const s = session;
  if (!s) return;
  if (id === "restore") {
    if (!s.beforePreset) return;
    s.theme = s.beforePreset;
    s.beforePreset = null;
    say("The look from before the presets is back.");
  } else {
    const preset = PRESETS.find((p) => p.id === id);
    if (!preset) return;
    const question =
      `Apply the "${preset.name}" look? It replaces the menu, text styles, background colour and live effect, and the animation settings. ` +
      "Your fonts, background image, icons and texts stay. Until you save, Presets > Restore brings back the current look.";
    if (dirty() && !(await ask(question, { title: "Apply a preset", kind: "warning", okLabel: "Apply", cancelLabel: "Cancel" }))) return;
    if (session !== s) return;
    s.beforePreset ??= structuredClone(s.theme);
    s.theme = applyPreset(s.theme, preset);
    say(`Applied "${preset.name}". Presets > Restore brings back the look from before, until you save.`);
  }
  s.clock = replay(s.clock, s.selected, performance.now());
  showPresets();
  renderElementList();
  renderProperties();
  changed();
}

/** The theme's name in the top bar, marked while it has unsaved changes. */
function showName(): void {
  if (!session) return;
  el("theme-name").textContent = dirty() ? `${session.name} (unsaved changes)` : session.name;
}

/**
 * Lists `problems` under the top bar, after what was wrong in theme.json when it was opened (until
 * the theme is saved); hidden when there are none.
 */
function showProblems(problems: Problem[]): void {
  const opened = session?.openProblems ?? [];
  const lines = [
    ...(opened.length > 0 ? ["When opened, theme.json had these problems; default values replace them until you save:"] : []),
    ...problemLines(opened),
    ...problemLines(problems),
  ];
  el("problem-list").replaceChildren(...lines.map((line) => node("li", {}, line)));
  el("problems").hidden = lines.length === 0;
}

/**
 * Switches to the editor for `theme`, whose files are in `dir`; `savedTo` is the folder it was
 * opened from (`null` for a new theme), `saved` the theme as on disk and `openProblems` what was
 * wrong in it. Replaces the whole session, so every panel is drawn again.
 */
function showEditor(theme: Theme, dir: string, name: string, savedTo: string | null, saved = themeJson(theme), openProblems: Problem[] = []): void {
  session = {
    theme,
    dir,
    savedTo,
    saved,
    openProblems,
    name,
    entries: defaultEntries(),
    selected: 0,
    countdown: PREVIEW_COUNTDOWN,
    size: PREVIEW_SIZES[0],
    element: "menu",
    stash: {},
    clock: newClock(performance.now(), 0),
    beforePreset: null,
  };
  lastFrame = null;
  showPresets();
  showPlaying();
  el<HTMLSelectElement>("preview-size").selectedIndex = 0;
  showName();
  showProblems([]);
  el("start-status").textContent = "";
  el("editor-status").textContent = "";
  el("start").hidden = true;
  el("editor").hidden = false;
  renderElementList();
  renderProperties();
  requestPreview();
}

/** After any edit: redraw the selection now and the preview as soon as one request is free. */
function changed(): void {
  showName();
  drawCanvas();
  requestPreview();
}

function select(id: ElementId): void {
  if (!session) return;
  session.element = id;
  renderElementList();
  renderProperties();
  drawCanvas();
}

function renderElementList(): void {
  if (!session) return;
  const s = session;
  const items: [ElementId, string, boolean][] = [
    ["background", "Background", true],
    ["menu", "Menu", true],
    ["icons", "Icons", true],
    ["title", "Title", s.theme.title !== null],
    ["countdown", "Countdown", s.theme.countdown !== null],
    ["hint", "Hint", s.theme.hint !== null],
    ["buttons", `Buttons (${s.theme.buttons?.length ?? 0})`, true],
    ["labels", `Labels (${s.theme.labels?.length ?? 0})`, true],
    ["animation", "Animation", true],
    ["pointer", "Mouse pointer", pointerOf(s.theme).enabled],
  ];
  const list = el("element-list");
  list.replaceChildren(
    ...items.map(([key, label, on]) => {
      const li = document.createElement("li");
      const button = document.createElement("button");
      button.type = "button";
      button.className = "element";
      button.textContent = on ? label : `${label} (off)`;
      button.setAttribute("aria-pressed", String(key === s.element));
      button.addEventListener("click", () => select(key));
      li.append(button);
      return li;
    }),
  );
}

// ---------------------------------------------------------------------------------------------
// Canvas: selection outline, handles, drag to move/resize, arrow-key nudges.

/** The last preview frame, kept so the selection outline can be redrawn over it without a render. */
let lastFrame: ImageData | null = null;
/** 1, or 0.5 while the preview plays at half size. */
let lastScale = 1;

let measureCtx: CanvasRenderingContext2D | null = null;

/**
 * Approximates nova-render's `measure` with the webview's canvas text metrics (the theme's font
 * files are not loaded in the webview). Only used for text edited since the last preview, until
 * the backend's measurements for it arrive with the next frame.
 */
const approximate: TextMeasurer = (font, size, text) => {
  measureCtx ??= document.createElement("canvas").getContext("2d");
  if (!measureCtx) return { width: 0, height: 0 };
  measureCtx.font = `${size}px "${font.replace(/"/g, "")}", sans-serif`;
  const m = measureCtx.measureText(text);
  const height = m.fontBoundingBoxAscent + m.fontBoundingBoxDescent;
  return { width: Math.round(m.width), height: Math.round(Number.isFinite(height) && height > 0 ? height : size * 1.2) };
};

/** Text sizes for picking and outlines: nova-render's, measured with each preview frame. */
let measure: TextMeasurer = approximate;

function frameView(canvas: HTMLCanvasElement) {
  const r = canvas.getBoundingClientRect();
  return { left: r.left, top: r.top, width: r.width, height: r.height };
}

/** The preview frame with the selected element outlined (and the menu's resize handles). */
function drawCanvas(): void {
  const canvas = el<HTMLCanvasElement>("preview");
  if (!session || !lastFrame) return;
  const [w, h] = session.size;
  const [fw, fh] = [Math.floor(w * lastScale), Math.floor(h * lastScale)];
  // A size switch is waiting for its frame: the old frame stays until it arrives.
  if (lastFrame.width !== fw || lastFrame.height !== fh || canvas.width !== fw || canvas.height !== fh) return;
  const ctx = canvas.getContext("2d")!;
  ctx.putImageData(lastFrame, 0, 0);
  const box = elementBox(session.theme, session.size, session.element, measure);
  if (!box) return;
  // Line widths are in frame pixels; the frame is scaled to fit, so divide by the scale.
  const px = 1 / frameScale(frameView(canvas), session.size);
  ctx.save();
  // Outlines are worked out in full-size frame pixels.
  ctx.setTransform(lastScale, 0, 0, lastScale, 0, 0);
  ctx.lineWidth = 3 * px;
  ctx.strokeStyle = "#000";
  ctx.strokeRect(box.x, box.y, box.w, box.h);
  ctx.lineWidth = px;
  ctx.strokeStyle = "#fff";
  ctx.strokeRect(box.x, box.y, box.w, box.h);
  if (session.element === "menu") {
    const half = (HANDLE / 2) * px;
    const xs = [box.x, box.x + box.w / 2, box.x + box.w];
    const ys = [box.y, box.y + box.h / 2, box.y + box.h];
    for (const x of xs) {
      for (const y of ys) {
        if (x === xs[1] && y === ys[1]) continue;
        ctx.fillStyle = "#fff";
        ctx.fillRect(x - half, y - half, 2 * half, 2 * half);
        ctx.lineWidth = px;
        ctx.strokeStyle = "#000";
        ctx.strokeRect(x - half, y - half, 2 * half, 2 * half);
      }
    }
  }
  ctx.restore();
}

const CURSORS: Record<Handle, string> = {
  n: "ns-resize", s: "ns-resize", e: "ew-resize", w: "ew-resize",
  ne: "nesw-resize", sw: "nesw-resize", nw: "nwse-resize", se: "nwse-resize",
};

interface Drag {
  pointer: number;
  start: [number, number];
  /** The theme when the drag started; each move is applied to it with the total offset. */
  from: Theme;
  id: ElementId;
  handle: Handle | null;
  moved: boolean;
}

function wireCanvas(): void {
  const canvas = el<HTMLCanvasElement>("preview");
  canvas.tabIndex = 0;
  let drag: Drag | null = null;

  const point = (e: PointerEvent) => toFramePoint(frameView(canvas), session!.size, e.clientX, e.clientY);
  const handleUnder = (x: number, y: number): Handle | null => {
    if (!session || session.element !== "menu") return null;
    const box = elementBox(session.theme, session.size, "menu", measure)!;
    return handleAt(box, x, y, HANDLE / frameScale(frameView(canvas), session.size));
  };

  canvas.addEventListener("pointerdown", (e) => {
    if (!session || e.button !== 0) return;
    canvas.focus();
    const [x, y] = point(e);
    const handle = handleUnder(x, y);
    const id = handle ? "menu" : (hitTest(session.theme, session.size, x, y, measure) ?? "background");
    // A click on a menu entry chooses it, as the arrow keys do on the boot screen.
    const entry = handle ? null : entryAt(session.theme, session.size, session.entries.length, session.selected, x, y);
    if (entry !== null) chooseEntry(entry);
    if (id !== session.element) select(id);
    if (id === "background") return;
    canvas.setPointerCapture(e.pointerId);
    drag = { pointer: e.pointerId, start: [x, y], from: structuredClone(session.theme), id, handle, moved: false };
    e.preventDefault();
  });

  canvas.addEventListener("pointermove", (e) => {
    if (!session) return;
    const [x, y] = point(e);
    if (drag && drag.pointer === e.pointerId && (e.buttons & 1) === 0) {
      // The button was released where no pointerup reached the canvas.
      endDrag(e);
      return;
    }
    if (!drag || drag.pointer !== e.pointerId) {
      const handle = handleUnder(x, y);
      canvas.style.cursor = handle ? CURSORS[handle] : hitTest(session.theme, session.size, x, y, measure) ? "move" : "default";
      return;
    }
    const dx = Math.round(x - drag.start[0]);
    const dy = Math.round(y - drag.start[1]);
    if (!drag.moved && dx === 0 && dy === 0) return;
    drag.moved = true;
    if (drag.handle) {
      const theme = structuredClone(drag.from);
      theme.menu.rect = resizeRect(drag.from.menu.rect, drag.handle, dx, dy, session.size, MIN_MENU);
      session.theme = theme;
    } else {
      session.theme = moveElement(drag.from, drag.id, dx, dy, session.size);
    }
    changed();
  });

  function endDrag(e: PointerEvent): void {
    if (!session || !drag || drag.pointer !== e.pointerId) return;
    const d = drag;
    drag = null;
    if (!d.moved) return;
    // A dropped element is stored in percent so the theme keeps its layout at any screen size.
    const [w, h] = session.size;
    if (d.id === "menu") {
      const r = session.theme.menu.rect;
      r.x = toPercent(r.x, w);
      r.y = toPercent(r.y, h);
      if (d.handle) {
        r.w = toPercent(r.w, w);
        r.h = toPercent(r.h, h);
      }
    } else if (d.id === "title" || d.id === "countdown" || d.id === "hint") {
      const t = session.theme[d.id];
      if (t) {
        t.x = toPercent(t.x, w);
        t.y = toPercent(t.y, h);
      }
    }
    renderProperties();
    changed();
  }
  canvas.addEventListener("pointerup", endDrag);
  canvas.addEventListener("pointercancel", endDrag);
  canvas.addEventListener("lostpointercapture", endDrag);

  canvas.addEventListener("keydown", (e) => {
    if (!session) return;
    const s = session;
    if (e.key === "Enter" && !e.altKey && !e.ctrlKey) {
      e.preventDefault();
      previewLaunch();
      return;
    }
    const arrow = ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(e.key);
    // Plain arrows choose an entry as on the boot screen; Alt+arrows nudge the selected element.
    if (arrow && !e.altKey && !e.ctrlKey && !e.metaKey) {
      e.preventDefault();
      if (!drag) chooseEntry(moveSelection(s.theme, s.size, s.entries.length, s.selected, e.key as ArrowKey));
      return;
    }
    if (!e.altKey) return;
    // Alt+Left would otherwise go back a page in the webview.
    if (arrow) e.preventDefault();
    const step = e.shiftKey ? 10 : 1;
    const delta: Record<string, [number, number]> = {
      ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step],
    };
    const d = delta[e.key];
    if (!d || drag || !elementBox(session.theme, session.size, session.element, measure)) return;
    e.preventDefault();
    session.theme = moveElement(session.theme, session.element, d[0], d[1], session.size);
    renderProperties();
    changed();
  });
}

// ---------------------------------------------------------------------------------------------
// Right panel: the selected element's fields and the preview entries.

/** A new `tag` element with `props` set on it and `children` appended. */
function node<K extends keyof HTMLElementTagNameMap>(tag: K, props: Record<string, unknown> = {}, ...children: (Node | string)[]): HTMLElementTagNameMap[K] {
  const n = document.createElement(tag);
  Object.assign(n, props);
  n.append(...children);
  return n;
}

/** A labelled line of inputs; several inputs form a named group. */
function row(label: string, ...inputs: HTMLElement[]): HTMLElement {
  const name = node("span", { className: "secondary" }, label);
  const line = node("span", { className: "inputs" }, ...inputs);
  if (inputs.length === 1) return node("label", { className: "field" }, name, line);
  const group = node("div", { className: "field" }, name, line);
  group.setAttribute("role", "group");
  group.setAttribute("aria-label", label);
  return group;
}

/** A whole-number input kept within [min, max]; applied when committed (Enter, blur or the spinner). */
function intInput(value: number, min: number, max: number, apply: (v: number) => void): HTMLInputElement {
  const input = node("input", { type: "number", min: String(min), max: String(max), step: "1", value: String(value) });
  input.addEventListener("change", () => {
    const v = clampInt(input.valueAsNumber, min, max);
    if (v === null) {
      input.value = String(value);
      return;
    }
    value = v;
    input.value = String(v);
    apply(v);
    changed();
  });
  return input;
}

/** Percent and pixel inputs for a length. */
function lenInputs(get: () => Len, set: (l: Len) => void): HTMLElement[] {
  const pct = node("input", { type: "number", step: "0.1", min: String(-PCT_LIMIT), max: String(PCT_LIMIT), value: String(get().pct), title: "Percent of the screen" });
  pct.addEventListener("change", () => {
    const v = pct.valueAsNumber;
    if (!Number.isFinite(v)) {
      pct.value = String(get().pct);
      return;
    }
    const rounded = Math.min(PCT_LIMIT, Math.max(-PCT_LIMIT, Math.round(v * 10) / 10));
    pct.value = String(rounded);
    set({ ...get(), pct: rounded });
    changed();
  });
  pct.setAttribute("aria-label", "percent");
  const px = intInput(get().px, -I32_MAX, I32_MAX, (v) => set({ ...get(), px: v }));
  px.title = "Pixels added";
  px.setAttribute("aria-label", "pixels");
  return [pct, node("span", { className: "secondary" }, "% +"), px, node("span", { className: "secondary" }, "px")];
}

function colourInput(value: string, apply: (v: string) => void): HTMLInputElement {
  const input = node("input", { type: "color", value });
  input.addEventListener("input", () => {
    apply(input.value);
    changed();
  });
  return input;
}

function textInput(value: string, apply: (v: string) => void): HTMLInputElement {
  const input = node("input", { type: "text", value });
  input.addEventListener("input", () => {
    apply(input.value);
    changed();
  });
  return input;
}

function selectInput(options: readonly string[], value: string, apply: (v: string) => void, labels?: readonly string[]): HTMLSelectElement {
  const input = node("select");
  options.forEach((o, i) => input.add(new Option(labels?.[i] ?? o, o)));
  input.value = value;
  input.addEventListener("change", () => {
    apply(input.value);
    changed();
  });
  return input;
}

function checkInput(label: string, checked: boolean, apply: (v: boolean) => void): HTMLElement {
  const input = node("input", { type: "checkbox", checked });
  input.addEventListener("change", () => {
    apply(input.checked);
    changed();
  });
  return node("label", { className: "check" }, input, label);
}

/** Font names to offer: the theme's families, plus `current` when it names none of them. */
function fontInput(theme: Theme, current: string, apply: (v: string) => void): HTMLSelectElement {
  const families = theme.fonts.map((f) => f.family);
  if (!families.includes(current)) families.push(current);
  return selectInput(families, current, apply);
}

function textSizeInput(value: number, apply: (v: number) => void): HTMLInputElement {
  return intInput(value, LIMITS.minText, LIMITS.maxText, apply);
}

/** The glass a box had before it was switched off, to bring back when it is switched on again. */
const lastGlass = new WeakMap<Box, Glass>();

const FROSTED: Glass = { blur: 24, tint: "#ffffff", tint_opacity: 12, shine: 40, border: "#ffffff", border_opacity: 30 };

function boxFields(get: () => Box, glass = true): HTMLElement[] {
  const fields = [
    row("Colour", colourInput(get().color, (v) => (get().color = v))),
    row("Opacity %", intInput(get().opacity, 0, 100, (v) => (get().opacity = v))),
    row("Corner radius", intInput(get().radius, 0, U16_MAX, (v) => (get().radius = v))),
    row("Padding", intInput(get().padding, 0, U16_MAX, (v) => (get().padding = v))),
  ];
  if (glass) fields.push(...glassFields(get));
  return fields;
}

/** The frosted glass switch and its settings (blur, tint, shine, border). */
function glassFields(get: () => Box): HTMLElement[] {
  const box = get();
  const fields = [
    checkInput("Frosted glass", !!box.glass, (on) => {
      if (on) {
        box.glass = lastGlass.get(box) ?? { ...FROSTED };
      } else {
        if (box.glass) lastGlass.set(box, box.glass);
        box.glass = null;
      }
      renderProperties();
    }),
  ];
  const g = box.glass;
  if (g) {
    fields.push(
      row("Blur", intInput(g.blur, 0, 64, (v) => (g.blur = v))),
      row("Tint", colourInput(g.tint, (v) => (g.tint = v))),
      row("Tint opacity %", intInput(g.tint_opacity, 0, 100, (v) => (g.tint_opacity = v))),
      row("Shine %", intInput(g.shine, 0, 100, (v) => (g.shine = v))),
      row("Border", colourInput(g.border, (v) => (g.border = v))),
      row("Border opacity %", intInput(g.border_opacity, 0, 100, (v) => (g.border_opacity = v))),
    );
  }
  return fields;
}

function renderProperties(): void {
  const panel = propertiesPanel();
  if (!session) return;
  const s = session;
  const t = s.theme;
  const fields: HTMLElement[] = [];
  switch (s.element) {
    case "background": {
      const bg = t.background;
      fields.push(
        row("Image", node("span", { className: "secondary file" }, bg.image ?? "none")),
        actionButton("Set background…", setBackground),
        row("Video quality", videoQualityInput()),
        row("Fit", selectInput(["fill", "fit", "stretch", "center"], bg.fit, (v) => (bg.fit = v as typeof bg.fit))),
        row("Colour", colourInput(bg.color, (v) => (bg.color = v))),
        row("Dim %", intInput(bg.dim, 0, 100, (v) => (bg.dim = v))),
        ...effectFields(s),
      );
      break;
    }
    case "menu": {
      const m = t.menu;
      const r = () => s.theme.menu.rect;
      fields.push(
        row("X", ...lenInputs(() => r().x, (l) => (r().x = l))),
        row("Y", ...lenInputs(() => r().y, (l) => (r().y = l))),
        row("Width", ...lenInputs(() => r().w, (l) => (r().w = l))),
        row("Height", ...lenInputs(() => r().h, (l) => (r().h = l))),
        row("Layout", selectInput(["list", "row", "grid"], m.layout, (v) => {
          m.layout = v as typeof m.layout;
          renderProperties();
        })),
        ...(m.layout === "grid" ? [row("Columns", intInput(m.columns, 1, MOTION_LIMITS.maxColumns, (v) => (m.columns = v)))] : []),
        row("Item height", intInput(m.item_height, 0, U16_MAX, (v) => (m.item_height = v))),
        row("Spacing", intInput(m.spacing, 0, U16_MAX, (v) => (m.spacing = v))),
        row("Font", fontInput(t, m.font, (v) => (m.font = v))),
        row("Text size", textSizeInput(m.size, (v) => (m.size = v))),
        row("Text colour", colourInput(m.color, (v) => (m.color = v))),
        row("Selected text", colourInput(m.selected_color, (v) => (m.selected_color = v))),
        node("h3", {}, "Highlight"),
        row("Style", selectInput(
          ["fill", "outline", "underline", "bar", "glow", "pill", "pop", "shine", "bounce"],
          m.highlight_style,
          (v) => (m.highlight_style = v as typeof m.highlight_style),
          ["Fill", "Outline (2 px)", "Underline (3 px)", "Bar at the left (4 px)", "Glow (soft halo)", "Pill (stretches as it slides)", "Pop (grows briefly)", "Shine (light sweep)", "Bounce (overshoots)"],
        )),
        ...boxFields(() => m.highlight),
        node("h3", {}, "Panel"),
        checkInput("Panel behind the menu", m.panel !== null, (on) => {
          if (on) {
            m.panel = s.stash.panel ?? { color: "#000000", opacity: 60, radius: 12, padding: 16 };
          } else {
            if (m.panel) s.stash.panel = m.panel;
            m.panel = null;
          }
          renderProperties();
        }),
      );
      if (m.panel) fields.push(...boxFields(() => m.panel!));
      break;
    }
    case "icons": {
      const m = t.menu;
      fields.push(
        checkInput("Show icons", m.show_icons, (v) => (m.show_icons = v)),
        row("Icon size", intInput(m.icon_size, 0, U16_MAX, (v) => (m.icon_size = v))),
        node("h3", {}, "Icon files"),
        ...LIMITS.iconClasses.map((c) => iconRow(t, c)),
      );
      break;
    }
    case "title":
    case "countdown":
    case "hint":
      fields.push(...textFields(s, s.element));
      break;
    case "animation":
      fields.push(...animationFields(s));
      break;
    case "buttons":
      fields.push(...buttonFields(s));
      break;
    case "labels":
      fields.push(...labelFields(s));
      break;
    case "pointer":
      fields.push(...pointerFields(s));
      break;
  }
  panel.replaceChildren(node("h2", {}, elementLabel(s.element)), ...fields, ...entryFields(s));
}

/** A button that runs `action`, showing any failure in the status bar. */
function actionButton(text: string, action: () => Promise<void>): HTMLButtonElement {
  const b = node("button", { type: "button", textContent: text });
  b.addEventListener("click", run(action));
  return b;
}

/** The mouse pointer: on/off, style, colour, size and an optional image. The preview draws it in the middle of the menu. */
function pointerFields(s: Session): HTMLElement[] {
  const p = (s.theme.pointer = pointerOf(s.theme));
  const style = selectInput(["arrow", "dot", "ring"], p.style, (v) => (p.style = v as typeof p.style), ["Arrow", "Dot", "Ring"]);
  const file = node("span", { className: "secondary file" }, p.image ?? "none");
  const choose = actionButton("Choose image…", async () => {
    const added = await addFile(s, "image");
    if (!added || session !== s) return;
    p.image = added.file;
    renderProperties();
    changed();
  });
  const remove = node("button", { type: "button", textContent: "Remove", disabled: p.image === null });
  remove.addEventListener("click", () => {
    p.image = null;
    renderProperties();
    changed();
  });
  return [
    checkInput("Mouse pointer", p.enabled, (on) => {
      p.enabled = on;
      renderElementList();
    }),
    node("p", { className: "secondary" }, "Shown in the preview in the middle of the menu. It hides after 3 seconds without movement on the boot screen, and without a mouse nothing changes."),
    row("Style", style),
    row("Colour", colourInput(p.color, (v) => (p.color = v))),
    row("Size", intInput(p.size, POINTER_LIMITS.min, POINTER_LIMITS.max, (v) => (p.size = v))),
    node("h3", {}, "Image"),
    row("File", file, choose, remove),
    node("p", { className: "secondary" }, "An image replaces the style; its top left corner is the click point."),
  ];
}

/** An icon class's file, with buttons to choose another and to remove it. */
function iconRow(t: Theme, iconClass: string): HTMLElement {
  const file = node("span", { className: "secondary file" }, t.icons[iconClass] ?? "none");
  const choose = actionButton("Choose…", () => chooseIcon(iconClass));
  choose.setAttribute("aria-label", `Choose ${iconClass} icon`);
  const remove = node("button", { type: "button", textContent: "Remove", disabled: !(iconClass in t.icons) });
  remove.setAttribute("aria-label", `Remove ${iconClass} icon`);
  remove.addEventListener("click", () => {
    if (!session) return;
    delete session.theme.icons[iconClass];
    renderProperties();
    changed();
  });
  return row(iconClass, file, choose, remove);
}

function elementLabel(id: ElementId): string {
  return { background: "Background", menu: "Menu", icons: "Icons", title: "Title", countdown: "Countdown", hint: "Hint", animation: "Animation", buttons: "Buttons", labels: "Labels", pointer: "Mouse pointer" }[id];
}

type WidgetKind = "buttons" | "labels";

/** Applies `op` to the theme's buttons or labels and shows the result. */
function editWidgets(s: Session, kind: WidgetKind, op: ListEdit<Button | Label>): void {
  // `add` holds a button for "buttons" and a label for "labels".
  if (kind === "buttons") s.theme.buttons = editList(s.theme.buttons, op as ListEdit<Button>, WIDGET_LIMITS.maxButtons);
  else s.theme.labels = editList(s.theme.labels, op as ListEdit<Label>, WIDGET_LIMITS.maxLabels);
  renderElementList();
  renderProperties();
  changed();
}

/** Up, Down and Remove for item `i` of `n` buttons or labels. */
function widgetControls(s: Session, kind: WidgetKind, i: number, n: number): HTMLElement {
  const what = kind === "buttons" ? "button" : "label";
  const button = (text: string, disabled: boolean, op: ListEdit<Button | Label>) => {
    const b = node("button", { type: "button", textContent: text, disabled });
    b.setAttribute("aria-label", `${text} ${what} ${i + 1}`);
    b.addEventListener("click", () => editWidgets(s, kind, op));
    return b;
  };
  return node("span", { className: "entry-line" }, button("Up", i === 0, { move: [i, i - 1] }), button("Down", i === n - 1, { move: [i, i + 1] }), button("Remove", false, { remove: i }));
}

/** The picture of a button or label: its file, Choose… and Remove. */
function widgetImageRow(s: Session, get: () => { image: string | null }): HTMLElement {
  const image = get().image;
  const file = node("span", { className: "secondary file" }, image ?? "none");
  const choose = actionButton("Choose…", async () => {
    const added = await addFile(s, "image");
    if (!added || session !== s) return;
    get().image = added.file;
    renderProperties();
    changed();
  });
  const remove = node("button", { type: "button", textContent: "Remove", disabled: image === null });
  remove.addEventListener("click", () => {
    get().image = null;
    renderProperties();
    changed();
  });
  return row("Image", file, choose, remove);
}

/** Position and size, in percent of the screen plus pixels. */
function rectFields(get: () => { rect: Rect }): HTMLElement[] {
  const r = () => get().rect;
  return [
    row("X", ...lenInputs(() => r().x, (l) => (r().x = l))),
    row("Y", ...lenInputs(() => r().y, (l) => (r().y = l))),
    row("Width", ...lenInputs(() => r().w, (l) => (r().w = l))),
    row("Height", ...lenInputs(() => r().h, (l) => (r().h = l))),
  ];
}

/** A text input where an empty text means none. */
function optionalText(value: string | null, apply: (v: string | null) => void): HTMLInputElement {
  const input = textInput(value ?? "", (v) => apply(v === "" ? null : v));
  input.maxLength = WIDGET_LIMITS.maxChars;
  return input;
}

function buttonFields(s: Session): HTMLElement[] {
  const list = s.theme.buttons ?? [];
  const fields: HTMLElement[] = [
    node("p", { className: "secondary note" }, "On the boot screen Tab moves between the menu and the buttons, Enter presses one and Escape goes back to the menu. A picture shows left of the text, scaled to the button's height."),
  ];
  list.forEach((b, i) => {
    const cur = () => s.theme.buttons![i];
    const action = selectInput(ACTION_CHOICES, actionChoice(b.action), (v) => {
      const old = cur().action;
      cur().action = actionFor(v as ActionChoice, old.kind === "boot" ? old.title : (s.entries[0]?.title ?? ""));
      renderProperties();
    }, ACTION_CHOICES.map((c) => ACTION_LABELS[c]));
    fields.push(node("h3", {}, `Button ${i + 1}`), widgetControls(s, "buttons", i, list.length), row("Action", action));
    if (b.action.kind === "boot") {
      const title = textInput(b.action.title, (v) => {
        const a = cur().action;
        if (a.kind === "boot") a.title = v;
      });
      title.maxLength = WIDGET_LIMITS.maxChars;
      fields.push(row("Entry title", title));
    }
    fields.push(
      row("Text ({time} = clock)", optionalText(b.text, (v) => (cur().text = v))),
      widgetImageRow(s, cur),
      ...rectFields(cur),
      row("Font", fontInput(s.theme, b.font, (v) => (cur().font = v))),
      row("Text size", textSizeInput(b.size, (v) => (cur().size = v))),
      row("Text colour", colourInput(b.color, (v) => (cur().color = v))),
      node("p", { className: "secondary note" }, "Box"),
      ...boxFields(() => cur().box),
      node("p", { className: "secondary note" }, "When focused (Tab) or under the mouse"),
      row("Text colour", colourInput(b.focus_color, (v) => (cur().focus_color = v))),
      ...boxFields(() => cur().focus_box),
    );
  });
  const add = node("button", { type: "button", textContent: "Add button", disabled: list.length >= WIDGET_LIMITS.maxButtons });
  add.addEventListener("click", () => editWidgets(s, "buttons", { add: defaultButton(s.theme) }));
  fields.push(add);
  return fields;
}

function labelFields(s: Session): HTMLElement[] {
  const list = s.theme.labels ?? [];
  const fields: HTMLElement[] = [node("p", { className: "secondary note" }, "Text and pictures placed anywhere; not clickable. A picture shows left of the text, scaled to the label's height.")];
  list.forEach((l, i) => {
    const cur = () => s.theme.labels![i];
    fields.push(
      node("h3", {}, `Label ${i + 1}`),
      widgetControls(s, "labels", i, list.length),
      row("Text ({time} = clock)", optionalText(l.text, (v) => (cur().text = v))),
      widgetImageRow(s, cur),
      ...rectFields(cur),
      row("Align", selectInput(["left", "center", "right"], l.align, (v) => (cur().align = v as Label["align"]))),
      row("Font", fontInput(s.theme, l.font, (v) => (cur().font = v))),
      row("Text size", textSizeInput(l.size, (v) => (cur().size = v))),
      row("Text colour", colourInput(l.color, (v) => (cur().color = v))),
      checkInput("Box behind it", l.box !== null, (on) => {
        cur().box = on ? { color: "#000000", opacity: 50, radius: 8, padding: 6 } : null;
        renderProperties();
      }),
    );
    if (l.box) fields.push(...boxFields(() => cur().box!));
  });
  const add = node("button", { type: "button", textContent: "Add label", disabled: list.length >= WIDGET_LIMITS.maxLabels });
  add.addEventListener("click", () => editWidgets(s, "labels", { add: defaultLabel(s.theme) }));
  fields.push(add);
  return fields;
}

function textFields(s: Session, id: TextId): HTMLElement[] {
  const t = s.theme;
  const fields: HTMLElement[] = [
    checkInput("Show", t[id] !== null, (on) => {
      if (on) {
        t[id] = s.stash[id] ?? defaultTextEl(id, t.fonts[0]?.family ?? t.menu.font);
      } else {
        if (t[id]) s.stash[id] = t[id]!;
        t[id] = null;
      }
      renderElementList();
      renderProperties();
    }),
  ];
  const e = t[id];
  if (!e) return fields;
  const cur = () => s.theme[id]!;
  fields.push(
    row(id === "countdown" ? "Text (%d = seconds, {time} = clock)" : "Text ({time} = clock, like 09:41)", textInput(e.text, (v) => (cur().text = v))),
    row("X", ...lenInputs(() => cur().x, (l) => (cur().x = l))),
    row("Y", ...lenInputs(() => cur().y, (l) => (cur().y = l))),
    row("Align", selectInput(["left", "center", "right"], e.align, (v) => (cur().align = v as TextEl["align"]))),
    row("Font", fontInput(t, e.font, (v) => (cur().font = v))),
    row("Size", textSizeInput(e.size, (v) => (cur().size = v))),
    row("Colour", colourInput(e.color, (v) => (cur().color = v))),
  );
  return fields;
}

function entryFields(s: Session): HTMLElement[] {
  const edit = (op: EntryEdit) => {
    s.entries = editEntries(s.entries, op);
    s.selected = selectedAfter(s.selected, op, s.entries.length);
    renderProperties();
    changed();
  };
  const icons = ["", ...LIMITS.iconClasses];
  const rows = s.entries.map((entry, i) => {
    const selected = node("input", { type: "radio", name: "preview-selected", checked: i === s.selected, title: "Selected" });
    selected.addEventListener("change", () => chooseEntry(i));
    const title = textInput(entry.title, (v) => (s.entries = editEntries(s.entries, { rename: [i, v] })));
    title.setAttribute("aria-label", `Entry ${i + 1} title`);
    const icon = selectInput(icons, entry.icon ?? "", (v) => (s.entries = editEntries(s.entries, { icon: [i, v || null] })), ["no icon", ...LIMITS.iconClasses]);
    icon.setAttribute("aria-label", `Entry ${i + 1} icon`);
    const button = (text: string, label: string, disabled: boolean, op: EntryEdit) => {
      const b = node("button", { type: "button", textContent: text, disabled, title: label });
      b.setAttribute("aria-label", `${label} entry ${i + 1}`);
      b.addEventListener("click", () => edit(op));
      return b;
    };
    return node(
      "li",
      { className: "entry" },
      node("span", { className: "entry-line" }, selected, title),
      node(
        "span",
        { className: "entry-line" },
        icon,
        button("Up", "Move up", i === 0, { move: [i, i - 1] }),
        button("Down", "Move down", i === s.entries.length - 1, { move: [i, i + 1] }),
        button("Remove", "Remove", false, { remove: i }),
      ),
    );
  });
  const add = node("button", { type: "button", textContent: "Add entry" });
  add.addEventListener("click", () => edit({ add: { title: "New entry", icon: null } }));
  return [
    node("h2", { className: "section" }, "Preview entries"),
    node("p", { className: "secondary note" }, "Sample menu for the preview only; the radio button marks the selected entry."),
    node("ul", { className: "entries" }, ...rows),
    add,
  ];
}

/** The live background: kind, speed, density, colours and seed. */
function effectFields(s: Session): HTMLElement[] {
  const bg = s.theme.background;
  const kinds = ["none", "gradient", "starfield", "matrix", "snow"];
  const labels = ["None", "Gradient (drifting colours, hides the image)", "Starfield", "Falling characters", "Snow"];
  const fields: HTMLElement[] = [
    node("h3", {}, "Live effect"),
    row("Effect", selectInput(kinds, bg.effect?.kind ?? "none", (v) => {
      if (v === "none") {
        if (bg.effect) s.stash.effect = bg.effect;
        bg.effect = null;
      } else {
        const old = bg.effect ?? s.stash.effect ?? defaultEffect(v as EffectKind);
        bg.effect = { ...old, kind: v as EffectKind };
      }
      renderProperties();
    }, labels)),
  ];
  const e = bg.effect;
  if (!e) return fields;
  const colours = e.colors.map((c, i) => {
    const input = colourInput(c, (v) => (e.colors[i] = v));
    input.setAttribute("aria-label", `Effect colour ${i + 1}`);
    const remove = node("button", { type: "button", textContent: "Remove" });
    remove.setAttribute("aria-label", `Remove effect colour ${i + 1}`);
    remove.addEventListener("click", () => {
      e.colors.splice(i, 1);
      renderProperties();
      changed();
    });
    return node("span", { className: "inputs" }, input, remove);
  });
  const add = node("button", { type: "button", textContent: "Add colour", disabled: e.colors.length >= MOTION_LIMITS.maxEffectColors });
  add.addEventListener("click", () => {
    e.colors.push("#ffffff");
    renderProperties();
    changed();
  });
  fields.push(
    row("Speed %", intInput(e.speed, MOTION_LIMITS.minSpeed, MOTION_LIMITS.maxSpeed, (v) => (e.speed = v))),
    row("Density (1-100)", intInput(e.density, 1, 100, (v) => (e.density = v))),
    node("div", { className: "field" }, node("span", { className: "secondary" }, `Colours (up to ${MOTION_LIMITS.maxEffectColors}; none uses the effect's own)`), ...colours, add),
    row("Seed (another pattern)", intInput(e.seed, 0, 4294967295, (v) => (e.seed = v))),
  );
  return fields;
}

/** A preset easing name, or "custom" with its four control points. */
function easingInput(get: () => string, set: (v: string) => void): HTMLElement {
  const box = node("span", { className: "easing" });
  const draw = () => {
    const value = get();
    const custom = !EASING_NAMES.includes(value);
    const list = node("select");
    for (const n of [...EASING_NAMES, "custom"]) list.add(new Option(n === "custom" ? "custom (cubic-bezier)" : n, n));
    list.value = custom ? "custom" : value;
    list.setAttribute("aria-label", "Easing");
    list.addEventListener("change", () => {
      set(list.value === "custom" ? bezierText((parseEasing(value) ?? [...EASINGS["ease-out-cubic"]]) as Bezier) : list.value);
      changed();
      draw();
    });
    const parts: HTMLElement[] = [list];
    if (custom) {
      const points = (parseEasing(value) ?? [...EASINGS["ease-out-cubic"]]) as Bezier;
      ["x1", "y1", "x2", "y2"].forEach((name, i) => {
        const [lo, hi] = i % 2 === 0 ? [0, 1] : [-2, 3];
        const input = node("input", { type: "number", step: "0.01", min: String(lo), max: String(hi), value: String(points[i] / 1000), title: `${name}: ${lo} to ${hi}` });
        input.setAttribute("aria-label", name);
        input.addEventListener("change", () => {
          const v = clampPoint(i, input.valueAsNumber);
          if (v === null) {
            input.value = String(points[i] / 1000);
            return;
          }
          input.value = String(v);
          points[i] = Math.round(v * 1000);
          set(bezierText(points));
          changed();
        });
        parts.push(input);
      });
    }
    box.replaceChildren(...parts);
  };
  draw();
  return box;
}

/** Every animation setting, in the order they play. */
function animationFields(s: Session): HTMLElement[] {
  const L = MOTION_LIMITS;
  const a = () => s.theme.animation;
  const ms = (label: string, value: number, max: number, apply: (v: number) => void) => row(label, intInput(value, 0, max, apply));
  const style = (options: string[], labels: string[], value: string, apply: (v: string) => void) =>
    row("Style", selectInput(options, value, (v) => {
      apply(v);
      renderProperties();
    }, labels));
  const an = a();
  const fields: HTMLElement[] = [
    node("p", { className: "secondary note" }, "Every setting here plays in the preview as on the boot screen. Keys stop any animation at boot."),
    row("Speed % (all animations)", intInput(an.speed, L.minSpeed, L.maxSpeed, (v) => (a().speed = v))),
    node("h3", {}, "Entrance"),
    style(["none", "fade", "rise", "slide"], ["None", "Fade in", "Rise (move up)", "Slide (move right)"], an.entrance.style, (v) => {
      a().entrance.style = v as typeof an.entrance.style;
      // Show it at once.
      s.clock = replay(s.clock, s.selected, performance.now());
    }),
  ];
  if (an.entrance.style !== "none") {
    fields.push(
      ms("Duration ms", an.entrance.duration_ms, L.maxDurationMs, (v) => (a().entrance.duration_ms = v)),
      ms("Delay between entries ms", an.entrance.stagger_ms, L.maxStaggerMs, (v) => (a().entrance.stagger_ms = v)),
      ...(an.entrance.style === "fade" ? [] : [row("Distance px", intInput(an.entrance.distance, 0, L.maxDistance, (v) => (a().entrance.distance = v)))]),
      row("Easing", easingInput(() => a().entrance.easing, (v) => (a().entrance.easing = v))),
    );
  }
  fields.push(
    node("h3", {}, "Highlight glide"),
    ms("Duration ms (0 jumps)", an.highlight.duration_ms, L.maxDurationMs, (v) => (a().highlight.duration_ms = v)),
    row("Easing", easingInput(() => a().highlight.easing, (v) => (a().highlight.easing = v))),
    node("h3", {}, "Selected icon"),
    row("Scale % (100 = same size)", intInput(an.selected.icon_scale, 100, L.maxIconScale, (v) => (a().selected.icon_scale = v))),
    ms("Duration ms", an.selected.duration_ms, L.maxDurationMs, (v) => (a().selected.duration_ms = v)),
    row("Easing", easingInput(() => a().selected.easing, (v) => (a().selected.easing = v))),
    node("h3", {}, "While waiting"),
    checkInput("Breathe (the highlight fades and returns)", an.idle.style === "breathe", (on) => {
      a().idle.style = on ? "breathe" : "none";
      renderProperties();
    }),
  );
  if (an.idle.style === "breathe") {
    fields.push(
      row("Period ms", intInput(an.idle.period_ms, L.minPeriodMs, L.maxPeriodMs, (v) => (a().idle.period_ms = v))),
      row("Amount %", intInput(an.idle.amount, 0, 100, (v) => (a().idle.amount = v))),
    );
  }
  fields.push(
    node("h3", {}, "Exit (when an entry starts)"),
    style(["none", "fade", "zoom"], ["None", "Fade to black", "Zoom the icon, fade to black"], an.exit.style, (v) => (a().exit.style = v as typeof an.exit.style)),
  );
  if (an.exit.style !== "none") {
    fields.push(
      ms("Duration ms", an.exit.duration_ms, L.maxDurationMs, (v) => (a().exit.duration_ms = v)),
      row("Easing", easingInput(() => a().exit.easing, (v) => (a().exit.easing = v))),
    );
  }
  return fields;
}

let propertiesBox: HTMLElement | null = null;

function propertiesPanel(): HTMLElement {
  if (!propertiesBox) {
    const aside = document.querySelector<HTMLElement>(".properties");
    if (!aside) throw new Error("missing .properties");
    aside.replaceChildren();
    propertiesBox = aside;
  }
  return propertiesBox;
}

// ---------------------------------------------------------------------------------------------
// Animation controls: the clock (motion.ts) says what moment the preview shows.

/** The user's Play/Pause choice. */
let playing = true;
/** Timer that shows the menu again after a previewed launch. */
let relaunch: number | null = null;

function showPlaying(): void {
  const b = el<HTMLButtonElement>("anim-play");
  b.textContent = playing ? "Pause" : "Play";
  b.setAttribute("aria-pressed", String(playing));
}

function cancelRelaunch(): void {
  if (relaunch !== null) clearTimeout(relaunch);
  relaunch = null;
}

function togglePlay(): void {
  if (!session) return;
  const now = performance.now();
  playing = !playing;
  session.clock = playing ? resume(session.clock, now) : pause(session.clock, now);
  showPlaying();
  requestPreview();
}

/** Replay and launch play at once, so they also take the preview off pause. */
function play(): void {
  if (!session || playing) return;
  playing = true;
  session.clock = resume(session.clock, performance.now());
  showPlaying();
}

function replayEntrance(): void {
  if (!session) return;
  cancelRelaunch();
  play();
  session.clock = replay(session.clock, session.selected, performance.now());
  requestPreview();
}

function previewLaunch(): void {
  if (!session) return;
  cancelRelaunch();
  play();
  if (session.theme.animation.exit.style === "none") say("This theme has no exit animation: pick one under Animation > Exit.");
  session.clock = launch(session.clock, performance.now());
  requestPreview();
}

/** Selects preview entry `i`, so the highlight glides to it. */
function chooseEntry(i: number): void {
  const s = session;
  if (!s || i === s.selected || i < 0 || i >= s.entries.length) return;
  s.clock = selectionChanged(s.clock, s.selected, performance.now());
  s.selected = i;
  renderProperties();
  requestPreview();
}

// ---------------------------------------------------------------------------------------------
// Preview: one request in flight at a time; changes made meanwhile collapse into one more request.
// While something moves, the next frame is asked for as soon as one arrives (at most once per
// display refresh); when nothing moves, nothing is drawn until something changes.

let inFlight = false;
let pending = false;
/** The last frame said the picture still moves on its own. */
let animating = false;
/** Frames drawn at full size are too slow to play smoothly: play at half size. */
let playHalf = false;
/** When recent frames arrived, to work out the frame rate. */
let frameTimes: number[] = [];
/** The theme JSON whose text sizes and file problems were last asked for. */
let checkedJson = "";
/** Timer that draws again when the clock in a `{time}` text turns to the next minute. */
let minuteTimer: number | null = null;

export function requestPreview(): void {
  if (inFlight) {
    pending = true;
    return;
  }
  void drawPreview();
}

/** Shows the frame rate while playing; empty when still. */
function showRate(): void {
  const now = performance.now();
  frameTimes = frameTimes.filter((t) => now - t < 1000);
  const rate = animating && frameTimes.length > 1 ? `${frameTimes.length} frames a second${playHalf ? " (half size while playing)" : ""}` : "";
  el("anim-rate").textContent = rate;
}

async function drawPreview(): Promise<void> {
  if (!session) return;
  inFlight = true;
  const s = session;
  const [width, height] = s.size;
  const status = el("editor-status");
  const half = animating && playHalf;
  const started = performance.now();
  let busy = false;
  try {
    // The theme as drawn: later edits wait for the next request, and the text is measured from the same JSON.
    const themeJson = JSON.stringify(s.theme);
    const date = new Date();
    const buffer = await invoke<ArrayBuffer>("render_preview", {
      themeJson,
      themeDir: s.dir,
      entries: s.entries,
      selected: s.selected,
      countdown: s.countdown,
      width,
      height,
      motion: motionArgs(s.clock, started),
      clock: [date.getHours(), date.getMinutes()],
      half,
    });
    const bytes = new Uint8Array(buffer);
    busy = bytes[bytes.length - 1] === 1;
    const [fw, fh] = half ? [Math.floor(width / 2), Math.floor(height / 2)] : [width, height];
    if (themeJson !== checkedJson || !busy) {
      checkedJson = themeJson;
      const items = textsToMeasure(s.theme);
      try {
        const sizes = await invoke<[number, number][]>("measure_preview_text", { themeJson, themeDir: s.dir, items });
        measure = measurerFrom(items, sizes, approximate);
      } catch {
        measure = approximate;
      }
      // Missing or broken fonts and images are left out of the picture, as on the boot screen: list them.
      showProblems(await invoke<Problem[]>("preview_problems"));
    }
    if (session !== s) return;
    const canvas = el<HTMLCanvasElement>("preview");
    if (canvas.width !== fw) canvas.width = fw;
    if (canvas.height !== fh) canvas.height = fh;
    lastFrame = new ImageData(new Uint8ClampedArray(buffer, 0, fw * fh * 4), fw, fh);
    lastScale = half ? 0.5 : 1;
    drawCanvas();
  } catch (e) {
    busy = false;
    if (Array.isArray(e)) showProblems(e as Problem[]);
    else status.textContent = describeError(e);
  } finally {
    inFlight = false;
    const wasAnimating = animating;
    animating = busy && playing;
    if (animating) {
      frameTimes.push(performance.now());
      // Full-size frames slower than 40 ms (under 25 a second): play at half size.
      if (wasAnimating && !half && performance.now() - started > 40) playHalf = true;
    }
    showRate();
    next(s, wasAnimating);
  }
}

/** What to draw after a frame arrived. */
function next(s: Session, wasAnimating: boolean): void {
  if (minuteTimer !== null) clearTimeout(minuteTimer);
  minuteTimer = null;
  if (pending) {
    pending = false;
    requestPreview();
  } else if (animating) {
    requestAnimationFrame(() => requestPreview());
  } else if (wasAnimating && lastScale !== 1) {
    // The picture stopped while playing at half size: draw it once more at full size.
    requestPreview();
  } else if (session === s && playing && s.clock.launchedAt !== null && relaunch === null) {
    // A previewed launch has finished: show the menu again, as the next boot would.
    relaunch = window.setTimeout(() => {
      relaunch = null;
      if (session !== s || s.clock.launchedAt === null) return;
      s.clock = replay(s.clock, s.selected, performance.now());
      requestPreview();
    }, 900);
  } else if (session === s && usesClock(s.theme)) {
    const now = new Date();
    minuteTimer = window.setTimeout(requestPreview, (60 - now.getSeconds()) * 1000 - now.getMilliseconds() + 50);
  }
}

/** The preview commands fail with a list of problems; anything else is shown as is. */
function describeError(e: unknown): string {
  if (Array.isArray(e)) return problemLines(e as Problem[]).join("\n");
  return message(e);
}
