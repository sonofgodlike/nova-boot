// Pure editing logic: geometry for selecting, dragging and resizing theme elements, and edits to
// the preview's sample entries. No DOM and no Tauri here, so all of it is unit-tested.
//
// The geometry mirrors the renderer (bootloader/nova-render/src/layout.rs and scene.rs), so what
// the editor hit-tests and outlines is where the preview draws.

import type { Len, Problem, Rect, TextEl, Theme, ViewEntry } from "./model";

export type ElementId = "background" | "menu" | "title" | "countdown" | "hint" | "icons" | "animation" | "buttons" | "labels" | "pointer";
export type TextId = "title" | "countdown" | "hint";
export type Handle = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

/** Frame width and height in pixels. */
export type Size = readonly [number, number];

/** A resolved rectangle in frame pixels (`PxRect` in canvas.rs). */
export interface PxRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Measures `text` in `font` at `size` px like nova-render's `measure`: advance width and line height. */
export type TextMeasurer = (font: string, size: number, text: string) => { width: number; height: number };

/** The seconds the preview's countdown shows. */
export const PREVIEW_COUNTDOWN = 5;

const I32_MIN = -2147483648;
const I32_MAX = 2147483647;
const toI32 = (v: number) => Math.min(I32_MAX, Math.max(I32_MIN, v));

/** `round(pct / 100 * axis) + px`, as layout.rs `resolve` (pct is an f32 there; non-finite counts as 0). */
export function resolve(len: Len, axis: number): number {
  const pct = Number.isFinite(len.pct) ? Math.fround(len.pct) : 0;
  const v = (pct / 100) * axis;
  const rounded = v >= 0 ? Math.floor(v + 0.5) : Math.ceil(v - 0.5);
  return toI32(rounded + len.px);
}

export function rectPx(r: Rect, [w, h]: Size): PxRect {
  return { x: resolve(r.x, w), y: resolve(r.y, h), w: resolve(r.w, w), h: resolve(r.h, h) };
}

/** `len` moved by `deltaPx` (rounded to whole pixels): the percentage part stays as it is. */
export function moveLen(len: Len, deltaPx: number, _axis: number): Len {
  return { pct: len.pct, px: toI32(len.px + Math.round(deltaPx)) };
}

/** The same length as a percentage of `axis` only, rounded to 0.1%. */
export function toPercent(len: Len, axis: number): Len {
  if (!(axis > 0)) return { ...len };
  const pct = Math.round((len.pct + (len.px * 100) / axis) * 10) / 10;
  return { pct: pct === 0 ? 0 : pct, px: 0 };
}

export function moveRect(r: Rect, dx: number, dy: number, size: Size): Rect {
  return { x: moveLen(r.x, dx, size[0]), y: moveLen(r.y, dy, size[1]), w: { ...r.w }, h: { ...r.h } };
}

/**
 * `r` resized by dragging `handle` by (dx, dy). The edges the handle does not touch stay where
 * they are; width and height never go below `min` px. Only the px parts change.
 */
export function resizeRect(r: Rect, handle: Handle, dx: number, dy: number, size: Size, min: number): Rect {
  const px = rectPx(r, size);
  const out: Rect = { x: { ...r.x }, y: { ...r.y }, w: { ...r.w }, h: { ...r.h } };
  dx = Math.round(dx);
  dy = Math.round(dy);
  if (handle.includes("e")) out.w.px += Math.max(min, px.w + dx) - px.w;
  if (handle.includes("s")) out.h.px += Math.max(min, px.h + dy) - px.h;
  if (handle.includes("w")) {
    const w = Math.max(min, px.w - dx);
    out.x.px += px.w - w;
    out.w.px += w - px.w;
  }
  if (handle.includes("n")) {
    const h = Math.max(min, px.h - dy);
    out.y.px += px.h - h;
    out.h.px += h - px.h;
  }
  return out;
}

/** The text a text element shows in the preview. */
export function shownText(id: TextId, el: TextEl): string {
  return id === "countdown" ? el.text.split("%d").join(String(PREVIEW_COUNTDOWN)) : el.text;
}

/**
 * Where an element is drawn, in frame pixels: the menu's rect, or a text element's box (top at
 * `y`, anchored at `x` by `align`, as scene.rs `draw_element`). `null` for the background, the
 * icons and switched-off text.
 */
export function elementBox(theme: Theme, size: Size, id: ElementId, measure: TextMeasurer): PxRect | null {
  if (id === "menu") return rectPx(theme.menu.rect, size);
  if (id !== "title" && id !== "countdown" && id !== "hint") return null;
  const el = theme[id];
  if (!el) return null;
  const { width, height } = measure(el.font, el.size, shownText(id, el));
  const x = resolve(el.x, size[0]);
  const left = el.align === "left" ? x : el.align === "center" ? x - Math.trunc(width / 2) : x - width;
  return { x: left, y: resolve(el.y, size[1]), w: width, h: height };
}

const inside = (r: PxRect, x: number, y: number) => x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h;

/** The element drawn on top at frame pixel (x, y), or `null` where only the background shows. */
export function hitTest(theme: Theme, size: Size, x: number, y: number, measure: TextMeasurer): ElementId | null {
  // Reverse draw order: hint, countdown and title are drawn over the menu.
  for (const id of ["hint", "countdown", "title", "menu"] as const) {
    const box = elementBox(theme, size, id, measure);
    if (box && inside(box, x, y)) return id;
  }
  return null;
}

/** The resize handle of `box` within `reach` px of (x, y): corners first, then edge midpoints. */
export function handleAt(box: PxRect, x: number, y: number, reach: number): Handle | null {
  const { x: l, y: t } = box;
  const r = box.x + box.w;
  const b = box.y + box.h;
  const mx = l + box.w / 2;
  const my = t + box.h / 2;
  const points: [Handle, number, number][] = [
    ["nw", l, t], ["ne", r, t], ["sw", l, b], ["se", r, b],
    ["n", mx, t], ["s", mx, b], ["w", l, my], ["e", r, my],
  ];
  for (const [h, px, py] of points) {
    if (Math.abs(x - px) <= reach && Math.abs(y - py) <= reach) return h;
  }
  return null;
}

/**
 * The frame pixel under the pointer at (clientX, clientY), for a canvas element at `view` that
 * shows a `size` frame scaled to fit and centred (`object-fit: contain`).
 */
export function toFramePoint(
  view: { left: number; top: number; width: number; height: number },
  size: Size,
  clientX: number,
  clientY: number,
): [number, number] {
  const scale = frameScale(view, size);
  const offX = (view.width - size[0] * scale) / 2;
  const offY = (view.height - size[1] * scale) / 2;
  return [(clientX - view.left - offX) / scale, (clientY - view.top - offY) / scale];
}

/** How much a `size` frame is scaled to fit `view` (screen px per frame px). */
export function frameScale(view: { width: number; height: number }, size: Size): number {
  const s = Math.min(view.width / size[0], view.height / size[1]);
  return s > 0 ? s : 1;
}

/** `theme` with element `id` moved by (dx, dy) px; elements without a position are left as they are. */
export function moveElement(theme: Theme, id: ElementId, dx: number, dy: number, size: Size): Theme {
  const out = structuredClone(theme);
  if (id === "menu") {
    out.menu.rect = moveRect(theme.menu.rect, dx, dy, size);
  } else if (id === "title" || id === "countdown" || id === "hint") {
    const el = out[id];
    if (el) {
      el.x = moveLen(el.x, dx, size[0]);
      el.y = moveLen(el.y, dy, size[1]);
    }
  }
  return out;
}

const TEXT_DEFAULTS: Record<TextId, { text: string; y: number; size: number }> = {
  title: { text: "Choose a system", y: 20, size: 36 },
  countdown: { text: "Starting in %d s", y: 80, size: 20 },
  hint: { text: "Arrow keys to choose, Enter to start", y: 90, size: 16 },
};

/** A new text element for when `id` is switched on, centred, white, in `font`. */
export function defaultTextEl(id: TextId, font: string): TextEl {
  const d = TEXT_DEFAULTS[id];
  return { text: d.text, x: { pct: 50, px: 0 }, y: { pct: d.y, px: 0 }, font, size: d.size, color: "#ffffff", align: "center" };
}

/** An edit to the preview's sample entries; see `editEntries`. */
export interface EntryEdit {
  add?: ViewEntry;
  remove?: number;
  move?: [number, number];
  rename?: [number, string];
  icon?: [number, string | null];
}

const validIndex = (list: readonly unknown[], i: number) => Number.isInteger(i) && i >= 0 && i < list.length;

/**
 * A copy of `list` with the given edits, applied in this order: add (at the end), remove, move
 * (from, to), rename (index, title), icon (index, icon class or null). Edits with indices outside
 * the list are ignored.
 */
export function editEntries(list: ViewEntry[], op: EntryEdit): ViewEntry[] {
  const out = list.map((e) => ({ ...e }));
  if (op.add) out.push({ ...op.add });
  if (op.remove !== undefined && validIndex(out, op.remove)) out.splice(op.remove, 1);
  if (op.move) {
    const [from, to] = op.move;
    if (validIndex(out, from) && validIndex(out, to)) {
      const [e] = out.splice(from, 1);
      out.splice(to, 0, e);
    }
  }
  if (op.rename && validIndex(out, op.rename[0])) out[op.rename[0]].title = op.rename[1];
  if (op.icon && validIndex(out, op.icon[0])) out[op.icon[0]].icon = op.icon[1];
  return out;
}

/** `value` rounded and kept within [min, max]; `null` when it is not a number. */
export function clampInt(value: number, min: number, max: number): number | null {
  if (!Number.isFinite(value)) return null;
  return Math.min(max, Math.max(min, Math.round(value)));
}

/**
 * Index of the selected preview entry after `editEntries(list, op)`, where `length` is the new
 * list's length: a moved entry keeps its selection, a removal selects the next entry.
 */
export function selectedAfter(selected: number, op: EntryEdit, length: number): number {
  let s = selected;
  if (op.remove !== undefined && Number.isInteger(op.remove) && op.remove >= 0 && op.remove < s) s -= 1;
  if (op.move) {
    const [from, to] = op.move;
    const ok = (i: number) => Number.isInteger(i) && i >= 0 && i < length;
    if (ok(from) && ok(to)) {
      if (s === from) s = to;
      else if (from < s && to >= s) s -= 1;
      else if (from > s && to <= s) s += 1;
    }
  }
  return Math.max(0, Math.min(s, length - 1));
}

/** A text whose size the backend measures: what a title, countdown or hint shows. */
export interface TextItem {
  font: string;
  size: number;
  text: string;
}

/** The texts the preview draws for `theme`'s title, countdown and hint, in that order. */
export function textsToMeasure(theme: Theme): TextItem[] {
  const out: TextItem[] = [];
  for (const id of ["title", "countdown", "hint"] as const) {
    const el = theme[id];
    if (el) out.push({ font: el.font, size: el.size, text: shownText(id, el) });
  }
  return out;
}

/**
 * A measurer that answers with `sizes[i]` (`[width, height]`, measured by nova-render) for
 * `items[i]`, and asks `fallback` for any other text, e.g. one edited since the last measurement.
 */
export function measurerFrom(items: TextItem[], sizes: [number, number][], fallback: TextMeasurer): TextMeasurer {
  const known = new Map<string, [number, number]>();
  items.forEach((it, i) => {
    if (sizes[i]) known.set(JSON.stringify([it.font, it.size, it.text]), sizes[i]);
  });
  return (font, size, text) => {
    const hit = known.get(JSON.stringify([font, size, text]));
    return hit ? { width: hit[0], height: hit[1] } : fallback(font, size, text);
  };
}

/** `theme` as Save writes it to theme.json: indented JSON ending in a newline. */
export function themeJson(theme: Theme): string {
  return JSON.stringify(theme, null, 2) + "\n";
}

/**
 * Whether `theme` differs from `saved` (`themeJson` of the theme when it was last saved or
 * opened). An edit that is undone makes it clean again; the preview's sample entries are not part
 * of the theme and do not count.
 */
export function isDirty(theme: Theme, saved: string): boolean {
  return themeJson(theme) !== saved;
}

/** `name` for a newly added font, numbered when a font of the theme already has it. */
export function uniqueFamily(theme: Theme, name: string): string {
  const base = name.trim() || "Font";
  const taken = new Set(theme.fonts.map((f) => f.family));
  if (!taken.has(base)) return base;
  let n = 2;
  while (taken.has(`${base} ${n}`)) n++;
  return `${base} ${n}`;
}

/** The last part of a folder path, to name the theme by. */
export function folderName(dir: string): string {
  const parts = dir.split(/[\\/]/).filter((p) => p !== "");
  return parts.length > 1 ? parts[parts.length - 1] : dir;
}

/** One line per problem: the field, then what is wrong with it. */
export function problemLines(problems: Problem[]): string[] {
  return problems.map((p) => (p.path ? `${p.path}: ${p.message}` : p.message));
}

/** The menu items' rectangles as the renderer places them (layout.rs `place`). */
export interface Placed {
  /** The visible items' rectangles, first visible first. */
  rects: PxRect[];
  /** Index of the first visible item. */
  first: number;
  /** Items per row: grid columns as drawn (fewer when they do not fit), 1 for list and row. */
  cols: number;
}

/** Where `count` items of `theme`'s menu sit at `size` with `selected` scrolled into view. */
export function placeItems(theme: Theme, size: Size, count: number, selected: number): Placed {
  const m = theme.menu;
  const menu = rectPx(m.rect, size);
  const pad = m.panel ? m.panel.padding : 0;
  const area = { x: menu.x + pad, y: menu.y + pad, w: menu.w - 2 * pad, h: menu.h - 2 * pad };
  if (count === 0 || area.w <= 0 || area.h <= 0) return { rects: [], first: 0, cols: 1 };
  const ih = Math.max(1, m.item_height);
  const sp = m.spacing;
  const step = ih + sp;
  const fit = (along: number) => Math.max(1, Math.floor((along + sp) / step));
  const sel = Math.min(Math.max(0, selected), count - 1);
  let cols = 1;
  let first: number;
  let visible: number;
  if (m.layout === "grid") {
    cols = Math.min(Math.max(1, m.columns), fit(area.w), count);
    const rows = Math.ceil(count / cols);
    const shownRows = Math.min(rows, fit(area.h));
    const row = Math.floor(sel / cols);
    const firstRow = row < shownRows ? 0 : row + 1 - shownRows;
    first = firstRow * cols;
    visible = Math.min(shownRows * cols, count - first);
  } else {
    visible = Math.min(count, fit(m.layout === "list" ? area.h : area.w));
    first = sel < visible ? 0 : sel + 1 - visible;
  }
  const across = m.layout === "grid" ? cols : visible;
  const x0 = area.x + Math.trunc((area.w - (across * step - sp)) / 2);
  const rects: PxRect[] = [];
  for (let i = first; i < first + visible; i++) {
    if (m.layout === "list") rects.push({ x: area.x, y: area.y + (i - first) * step, w: area.w, h: ih });
    else if (m.layout === "row") rects.push({ x: x0 + (i - first) * step, y: area.y, w: ih, h: ih });
    else {
      const row = Math.floor(i / cols) - Math.floor(first / cols);
      rects.push({ x: x0 + (i % cols) * step, y: area.y + row * step, w: ih, h: ih });
    }
  }
  return { rects, first, cols };
}

/** The menu entry drawn at frame pixel (x, y) (inside the menu rect), or `null`. */
export function entryAt(theme: Theme, size: Size, count: number, selected: number, x: number, y: number): number | null {
  if (!inside(rectPx(theme.menu.rect, size), x, y)) return null;
  const p = placeItems(theme, size, count, selected);
  const i = p.rects.findIndex((r) => inside(r, x, y));
  return i < 0 ? null : p.first + i;
}

export type ArrowKey = "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight";

/**
 * The entry selected after pressing `key` on the boot screen: Up/Left go back one and Down/Right
 * forward one, except in a grid, where Up and Down go a whole row. Stops at the ends.
 */
export function moveSelection(theme: Theme, size: Size, count: number, selected: number, key: ArrowKey): number {
  if (count === 0) return 0;
  const cols = theme.menu.layout === "grid" ? placeItems(theme, size, count, selected).cols : 1;
  const step = { ArrowUp: -cols, ArrowDown: cols, ArrowLeft: -1, ArrowRight: 1 }[key];
  const next = selected + step;
  return next < 0 || next >= count ? selected : next;
}
