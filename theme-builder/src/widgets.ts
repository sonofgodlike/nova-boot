// Buttons and labels (theme.rs `Button`, `Label`): new ones, list edits, the action picker, and
// where "Export as an extra theme" writes. No DOM and no Tauri here, so all of it is unit-tested.

import type { Box, Button, ButtonAction, Label, Theme } from "./model";

/** theme.rs `MAX_BUTTONS`, `MAX_LABELS`, `MAX_WIDGET_CHARS`; themes.rs `MAX_THEME_NAME`. */
export const WIDGET_LIMITS = { maxButtons: 16, maxLabels: 16, maxChars: 200, maxThemeName: 64 } as const;

/** The action picker's choices, in the order shown, with their labels. */
export const ACTION_CHOICES = ["poweroff", "restart", "firmware", "boot", "theme-next", "theme-list"] as const;
export type ActionChoice = (typeof ACTION_CHOICES)[number];
export const ACTION_LABELS: Record<ActionChoice, string> = {
  poweroff: "Power off",
  restart: "Restart",
  firmware: "Firmware settings",
  boot: "Start an entry (by title)",
  "theme-next": "Next theme",
  "theme-list": "Theme list",
};

/** Which picker choice `action` is. */
export function actionChoice(action: ButtonAction): ActionChoice {
  switch (action.kind) {
    case "theme":
      return action.next ? "theme-next" : "theme-list";
    default:
      return action.kind;
  }
}

/** The action for picker choice `choice`; a `boot` action starts the entry titled `title`. */
export function actionFor(choice: ActionChoice, title: string): ButtonAction {
  switch (choice) {
    case "boot":
      return { kind: "boot", title };
    case "theme-next":
      return { kind: "theme", next: true };
    case "theme-list":
      return { kind: "theme", next: false };
    default:
      return { kind: choice };
  }
}

const px = (v: number) => ({ pct: 0, px: v });
const box = (color: string, opacity: number): Box => ({ color, opacity, radius: 12, padding: 8 });

/** The font new buttons and labels use: the menu's. */
function fontOf(theme: Theme): string {
  return theme.menu.font;
}

/**
 * A new button with `action`, in the top right corner below the buttons already there: a dark
 * translucent box that turns white with black text when focused.
 */
export function defaultButton(theme: Theme, action: ButtonAction = { kind: "poweroff" }): Button {
  const n = theme.buttons?.length ?? 0;
  const text = ACTION_LABELS[actionChoice(action)];
  return {
    rect: { x: { pct: 100, px: -176 }, y: px(16 + n * 56), w: px(160), h: px(44) },
    image: null,
    text,
    font: fontOf(theme),
    size: 18,
    color: "#ffffff",
    box: box("#000000", 45),
    focus_color: "#000000",
    focus_box: box("#ffffff", 90),
    action,
  };
}

/** A new label: white text, top left, below the labels already there. */
export function defaultLabel(theme: Theme): Label {
  const n = theme.labels?.length ?? 0;
  return {
    rect: { x: px(16), y: px(16 + n * 40), w: px(240), h: px(32) },
    image: null,
    text: "{time}",
    font: fontOf(theme),
    size: 20,
    color: "#ffffff",
    align: "left",
    box: null,
  };
}

/** An edit to a list of buttons or labels: add one at the end, remove one, or move one. */
export interface ListEdit<T> {
  add?: T;
  remove?: number;
  move?: [number, number];
}

const valid = (list: readonly unknown[], i: number) => Number.isInteger(i) && i >= 0 && i < list.length;

/** A copy of `list` with the edit applied; `max` items at most, edits out of range are ignored. */
export function editList<T>(list: readonly T[] | undefined, op: ListEdit<T>, max: number): T[] {
  const out = structuredClone([...(list ?? [])]);
  if (op.add !== undefined && out.length < max) out.push(structuredClone(op.add));
  if (op.remove !== undefined && valid(out, op.remove)) out.splice(op.remove, 1);
  if (op.move) {
    const [from, to] = op.move;
    if (valid(out, from) && valid(out, to)) out.splice(to, 0, out.splice(from, 1)[0]);
  }
  return out;
}

/** Windows device names (theme.rs `is_reserved_name`). */
const RESERVED = /^(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])$/i;

/**
 * `name` made into a folder name the bootloader lists in `themes\` (themes.rs `valid_name`): characters
 * a FAT name cannot hold become "-", spaces and dots at the ends go, at most 64 characters; `null`
 * when nothing usable is left.
 */
export function themeFolderName(name: string): string | null {
  let out = [...name]
    .map((c) => (c.codePointAt(0)! > 0xffff || c.codePointAt(0)! < 0x20 || c.codePointAt(0) === 0x7f || '<>:"/\\|?*'.includes(c) ? "-" : c))
    .join("");
  out = out.replace(/^[ .]+|[ .]+$/g, "");
  out = [...out].slice(0, WIDGET_LIMITS.maxThemeName).join("").replace(/[ .]+$/, "");
  if (out === "" || RESERVED.test(out.split(".")[0].trimEnd())) return null;
  return out;
}

/**
 * The folder an extra theme named `folder` goes in when the user picked `target`: the drive (or any
 * folder) gets `EFI\nova-boot\themes\<folder>`, a picked `nova-boot` folder `themes\<folder>`, and a
 * picked `themes` folder `<folder>` directly. Uses the separator `target` uses.
 */
export function extraThemePath(target: string, folder: string): string {
  const sep = target.includes("\\") || !target.includes("/") ? "\\" : "/";
  const base = target.replace(/[\\/]+$/, "");
  const last = base.split(/[\\/]/).pop()?.toLowerCase() ?? "";
  const parts = last === "themes" ? [folder] : last === "nova-boot" ? ["themes", folder] : ["EFI", "nova-boot", "themes", folder];
  // A bare drive like "E:" keeps its separator: "E:\EFI\...".
  return [base, ...parts].join(sep);
}

/** Whether any button or label text shows the clock. */
export function widgetsUseClock(theme: Theme): boolean {
  return [...(theme.buttons ?? []), ...(theme.labels ?? [])].some((w) => w.text?.includes("{time}") ?? false);
}
