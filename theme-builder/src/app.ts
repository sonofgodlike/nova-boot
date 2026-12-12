// Screens, panels and the live preview. Pure editing logic lives in editor.ts.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask } from "@tauri-apps/plugin-dialog";
import {
  clampInt,
  defaultTextEl,
  editEntries,
  elementBox,
  folderName,
  frameScale,
  handleAt,
  hitTest,
  isDirty,
  measurerFrom,
  moveElement,
  PREVIEW_COUNTDOWN,
  problemLines,
  resizeRect,
  selectedAfter,
  textsToMeasure,
  themeJson,
  toFramePoint,
  toPercent,
  uniqueFamily,
  type ElementId,
  type EntryEdit,
  type Handle,
  type TextId,
  type TextMeasurer,
} from "./editor";
import {
  defaultEntries,
  LIMITS,
  PREVIEW_SIZES,
  type Box,
  type Len,
  type Problem,
  type TextEl,
  type Theme,
  type ViewEntry,
} from "./model";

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
  /** Text elements and the menu panel as they were when switched off, to restore when switched on. */
  stash: { title?: TextEl; countdown?: TextEl; hint?: TextEl; panel?: Box };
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

type DialogKind = "image" | "font" | "theme" | "target";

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
  const background = await pick("image");
  if (!background) return;
  const t = await invoke<NewTheme>("new_theme", { background });
  showEditor(JSON.parse(t.themeJson) as Theme, t.dir, "New theme", null);
  say("New theme. Save it to choose the folder it lives in.");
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
  const theme = JSON.parse(o.themeJson) as Theme;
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
async function writeTheme(command: string, s: Session, json: string, target: string): Promise<WriteResult> {
  const args = { dir: s.dir, themeJson: json, target };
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

/** Copies a picked image or font into the theme's folder; `null` when the dialog was cancelled. */
async function addFile(s: Session, kind: "image" | "font"): Promise<AddedFile | null> {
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
  const added = await addFile(s, "image");
  if (!added || session !== s) return;
  s.theme.background.image = added.file;
  renderProperties();
  changed();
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

  wireCanvas();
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
  };
  lastFrame = null;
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
  // A size switch is waiting for its frame: the old frame stays until it arrives.
  if (lastFrame.width !== w || lastFrame.height !== h || canvas.width !== w || canvas.height !== h) return;
  const ctx = canvas.getContext("2d")!;
  ctx.putImageData(lastFrame, 0, 0);
  const box = elementBox(session.theme, session.size, session.element, measure);
  if (!box) return;
  // Line widths are in frame pixels; the frame is scaled to fit, so divide by the scale.
  const px = 1 / frameScale(frameView(canvas), session.size);
  ctx.save();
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

function boxFields(get: () => Box): HTMLElement[] {
  return [
    row("Colour", colourInput(get().color, (v) => (get().color = v))),
    row("Opacity %", intInput(get().opacity, 0, 100, (v) => (get().opacity = v))),
    row("Corner radius", intInput(get().radius, 0, U16_MAX, (v) => (get().radius = v))),
    row("Padding", intInput(get().padding, 0, U16_MAX, (v) => (get().padding = v))),
  ];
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
        row("Fit", selectInput(["fill", "fit", "stretch", "center"], bg.fit, (v) => (bg.fit = v as typeof bg.fit))),
        row("Colour", colourInput(bg.color, (v) => (bg.color = v))),
        row("Dim %", intInput(bg.dim, 0, 100, (v) => (bg.dim = v))),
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
        row("Layout", selectInput(["list", "row"], m.layout, (v) => (m.layout = v as typeof m.layout))),
        row("Item height", intInput(m.item_height, 0, U16_MAX, (v) => (m.item_height = v))),
        row("Spacing", intInput(m.spacing, 0, U16_MAX, (v) => (m.spacing = v))),
        row("Font", fontInput(t, m.font, (v) => (m.font = v))),
        row("Text size", textSizeInput(m.size, (v) => (m.size = v))),
        row("Text colour", colourInput(m.color, (v) => (m.color = v))),
        row("Selected text", colourInput(m.selected_color, (v) => (m.selected_color = v))),
        node("h3", {}, "Highlight"),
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
  }
  panel.replaceChildren(node("h2", {}, elementLabel(s.element)), ...fields, ...entryFields(s));
}

/** A button that runs `action`, showing any failure in the status bar. */
function actionButton(text: string, action: () => Promise<void>): HTMLButtonElement {
  const b = node("button", { type: "button", textContent: text });
  b.addEventListener("click", run(action));
  return b;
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
  return { background: "Background", menu: "Menu", icons: "Icons", title: "Title", countdown: "Countdown", hint: "Hint" }[id];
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
    row(id === "countdown" ? "Text (%d = seconds)" : "Text", textInput(e.text, (v) => (cur().text = v))),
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
    selected.addEventListener("change", () => {
      s.selected = i;
      changed();
    });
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
// Preview: one request in flight at a time; changes made meanwhile collapse into one more request.

let inFlight = false;
let pending = false;

export function requestPreview(): void {
  if (inFlight) {
    pending = true;
    return;
  }
  void drawPreview();
}

async function drawPreview(): Promise<void> {
  if (!session) return;
  inFlight = true;
  const s = session;
  const [width, height] = s.size;
  const status = el("editor-status");
  try {
    // The theme as drawn: later edits wait for the next request, and the text is measured from the same JSON.
    const themeJson = JSON.stringify(s.theme);
    const rgba = await invoke<ArrayBuffer>("render_preview", {
      themeJson,
      themeDir: s.dir,
      entries: s.entries,
      selected: s.selected,
      countdown: s.countdown,
      width,
      height,
    });
    const items = textsToMeasure(s.theme);
    try {
      const sizes = await invoke<[number, number][]>("measure_preview_text", { themeJson, themeDir: s.dir, items });
      measure = measurerFrom(items, sizes, approximate);
    } catch {
      measure = approximate;
    }
    const canvas = el<HTMLCanvasElement>("preview");
    canvas.width = width;
    canvas.height = height;
    lastFrame = new ImageData(new Uint8ClampedArray(rgba), width, height);
    drawCanvas();
    // Missing or broken fonts and images are left out of the picture, as on the boot screen: list them.
    showProblems(await invoke<Problem[]>("preview_problems"));
  } catch (e) {
    if (Array.isArray(e)) showProblems(e as Problem[]);
    else status.textContent = describeError(e);
  } finally {
    inFlight = false;
    if (pending) {
      pending = false;
      requestPreview();
    }
  }
}

/** The preview commands fail with a list of problems; anything else is shown as is. */
function describeError(e: unknown): string {
  if (Array.isArray(e)) return problemLines(e as Problem[]).join("\n");
  return message(e);
}
