// The theme file format, mirroring `bootloader/nova-render/src/theme.rs` field for field.
// The Rust tests in src-tauri check tests/fixtures/*.json (generated from this file) against
// nova-render, so the two cannot drift apart unnoticed.

/** `pct`% of the axis length plus `px` whole pixels. */
export interface Len {
  pct: number;
  px: number;
}

export interface Rect {
  x: Len;
  y: Len;
  w: Len;
  h: Len;
}

/** A colour written `"#rrggbb"`. */
export type Rgb = string;

export type Fit = "fill" | "fit" | "stretch" | "center";
export type Align = "left" | "center" | "right";
export type MenuLayout = "list" | "row";

export interface Background {
  image: string | null;
  fit: Fit;
  color: Rgb;
  /** 0-100 */
  dim: number;
}

export interface FontRef {
  file: string;
  family: string;
}

/** `Box_` in theme.rs (serde name "Box"). */
export interface Box {
  color: Rgb;
  /** 0-100 */
  opacity: number;
  radius: number;
  padding: number;
}

export interface Menu {
  rect: Rect;
  layout: MenuLayout;
  item_height: number;
  spacing: number;
  font: string;
  size: number;
  color: Rgb;
  selected_color: Rgb;
  highlight: Box;
  panel: Box | null;
  icon_size: number;
  show_icons: boolean;
}

export interface TextEl {
  text: string;
  x: Len;
  y: Len;
  font: string;
  size: number;
  color: Rgb;
  align: Align;
}

export interface Theme {
  version: number;
  background: Background;
  fonts: FontRef[];
  menu: Menu;
  title: TextEl | null;
  countdown: TextEl | null;
  hint: TextEl | null;
  /** Icon class (one of `LIMITS.iconClasses`) to image file name. */
  icons: Record<string, string>;
}

/** One menu entry as the preview shows it (`ViewEntry` in scene.rs). */
export interface ViewEntry {
  title: string;
  icon: string | null;
}

/** One thing wrong with a theme; `path` is like `menu.size` (empty for whole-file errors). */
export interface Problem {
  path: string;
  message: string;
}

/** The limits in theme.rs. */
export const LIMITS = {
  iconClasses: ["windows", "cachyos", "arch", "linux", "grub", "firmware", "reboot"],
  maxFonts: 8,
  minText: 8,
  maxText: 200,
  maxImageW: 3840,
  maxImageH: 2160,
  maxImageBytes: 20 * 1024 * 1024,
  maxFontBytes: 20 * 1024 * 1024,
} as const;

/** The bundled font every new theme starts with. */
export const DEFAULT_FONT: FontRef = { file: "DejaVuSans.ttf", family: "DejaVu Sans" };

const at = (pct: number): Len => ({ pct, px: 0 });

/** A new theme over `backgroundFile`: a plain list menu, a title and a countdown. */
export function defaultTheme(backgroundFile: string): Theme {
  const family = DEFAULT_FONT.family;
  return {
    version: 1,
    background: { image: backgroundFile, fit: "fill", color: "#000000", dim: 0 },
    fonts: [{ ...DEFAULT_FONT }],
    menu: {
      rect: { x: at(30), y: at(35), w: at(40), h: at(40) },
      layout: "list",
      item_height: 48,
      spacing: 8,
      font: family,
      size: 24,
      color: "#ffffff",
      selected_color: "#000000",
      highlight: { color: "#ffffff", opacity: 100, radius: 8, padding: 8 },
      panel: null,
      icon_size: 32,
      show_icons: true,
    },
    title: { text: "Choose a system", x: at(50), y: at(20), font: family, size: 36, color: "#ffffff", align: "center" },
    countdown: { text: "Starting in %d s", x: at(50), y: at(80), font: family, size: 20, color: "#ffffff", align: "center" },
    hint: null,
    icons: {},
  };
}

/** The sample entries the preview shows until the user edits them. */
export function defaultEntries(): ViewEntry[] {
  return [
    { title: "CachyOS", icon: "cachyos" },
    { title: "Windows Boot Manager", icon: "windows" },
    { title: "Firmware settings", icon: "firmware" },
    { title: "Reboot", icon: "reboot" },
  ];
}

/** Preview sizes; the first is the default. */
export const PREVIEW_SIZES: readonly (readonly [number, number])[] = [
  [1600, 900],
  [1280, 800],
  [1920, 1080],
  [1366, 768],
];
