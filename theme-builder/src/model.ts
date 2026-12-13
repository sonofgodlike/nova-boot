// The theme file format, mirroring `bootloader/nova-render/src/theme.rs` and `motion.rs` field for
// field.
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
export type MenuLayout = "list" | "row" | "grid";
export type HighlightStyle = "fill" | "outline" | "underline" | "bar" | "glow" | "pill" | "pop" | "shine" | "bounce";
export type PointerStyle = "arrow" | "dot" | "ring";
export type EntranceStyle = "none" | "fade" | "rise" | "slide";
export type IdleStyle = "none" | "breathe";
export type ExitStyle = "none" | "fade" | "zoom";
export type EffectKind = "gradient" | "starfield" | "matrix" | "snow";
/** One of `EASINGS`' names, or `"cubic-bezier(x1,y1,x2,y2)"` (x in 0..1, y in -2..3). */
export type Easing = string;

/** A procedural live background (`Effect` in motion.rs). */
export interface Effect {
  kind: EffectKind;
  /** Percent, 25-400. */
  speed: number;
  /** How many stars, flakes or columns: 1-100. */
  density: number;
  /** Up to 4; empty uses the effect's own colours. */
  colors: Rgb[];
  seed: number;
}

export interface Background {
  image: string | null;
  fit: Fit;
  color: Rgb;
  /** 0-100 */
  dim: number;
  /** A live background; `null` for none. */
  effect: Effect | null;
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
  /** Frosted glass look; absent or null is a plain fill. */
  glass?: Glass | null;
}

/** `Glass` in theme.rs. */
export interface Glass {
  /** 0-64 px, 0 = no blur. */
  blur: number;
  tint: Rgb;
  /** 0-100 */
  tint_opacity: number;
  /** 0-100 */
  shine: number;
  border: Rgb;
  /** 0-100 */
  border_opacity: number;
}

export type ButtonAction =
  | { kind: "poweroff" }
  | { kind: "restart" }
  | { kind: "firmware" }
  | { kind: "boot"; title: string }
  | { kind: "theme"; next: boolean };

export interface Button {
  rect: Rect;
  image: string | null;
  text: string | null;
  font: string;
  size: number;
  color: Rgb;
  box: Box;
  focus_color: Rgb;
  focus_box: Box;
  action: ButtonAction;
}

export interface Label {
  rect: Rect;
  image: string | null;
  text: string | null;
  font: string;
  size: number;
  color: Rgb;
  align: Align;
  box: Box | null;
}

export interface Pointer {
  enabled: boolean;
  style: PointerStyle;
  color: Rgb;
  /** 8-96 px */
  size: number;
  image: string | null;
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
  highlight_style: HighlightStyle;
  /** Items per row in the grid layout, 1-16. */
  columns: number;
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
  animation: Animation;
  buttons?: Button[];
  labels?: Label[];
  pointer?: Pointer;
}

export interface Animation {
  /** Percent; 200 plays everything twice as fast, the live background too. */
  speed: number;
  entrance: { style: EntranceStyle; duration_ms: number; stagger_ms: number; distance: number; easing: Easing };
  /** The highlight gliding to the new item; 0 ms jumps. */
  highlight: { duration_ms: number; easing: Easing };
  /** The selected icon growing to `icon_scale` percent (100-200). */
  selected: { icon_scale: number; duration_ms: number; easing: Easing };
  /** `amount`: percent of the highlight's opacity swung (0-100). */
  idle: { style: IdleStyle; period_ms: number; amount: number };
  exit: { style: ExitStyle; duration_ms: number; easing: Easing };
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

/** The mouse pointer's size range in theme.rs (`MIN_POINTER`, `MAX_POINTER`). */
export const POINTER_LIMITS = { min: 8, max: 96 } as const;

/** The limits in motion.rs. */
export const MOTION_LIMITS = {
  minSpeed: 25,
  maxSpeed: 400,
  maxDurationMs: 10000,
  maxStaggerMs: 1000,
  maxDistance: 1000,
  minPeriodMs: 200,
  maxPeriodMs: 65535,
  maxIconScale: 200,
  maxEffectColors: 4,
  maxColumns: 16,
} as const;

/** The easing presets of motion.rs: control points in thousandths `[x1, y1, x2, y2]`. */
export const EASINGS: Readonly<Record<string, readonly [number, number, number, number]>> = {
  linear: [0, 0, 1000, 1000],
  ease: [250, 100, 250, 1000],
  "ease-in": [420, 0, 1000, 1000],
  "ease-out": [0, 0, 580, 1000],
  "ease-in-out": [420, 0, 580, 1000],
  "ease-in-cubic": [320, 0, 670, 0],
  "ease-out-cubic": [330, 1000, 680, 1000],
  "ease-out-quint": [220, 1000, 360, 1000],
  "ease-out-back": [340, 1560, 640, 1000],
};

/** Animation settings that change nothing: what a theme without `animation` gets (motion.rs defaults). */
export function defaultAnimation(): Animation {
  return {
    speed: 100,
    entrance: { style: "none", duration_ms: 320, stagger_ms: 45, distance: 24, easing: "ease-out-cubic" },
    highlight: { duration_ms: 0, easing: "ease-out-cubic" },
    selected: { icon_scale: 100, duration_ms: 160, easing: "ease-out-cubic" },
    idle: { style: "none", period_ms: 2400, amount: 25 },
    exit: { style: "none", duration_ms: 350, easing: "ease-in-cubic" },
  };
}

/** A new live background of `kind` with motion.rs' defaults. */
export function defaultEffect(kind: EffectKind): Effect {
  return { kind, speed: 100, density: 50, colors: [], seed: 0 };
}

/** The bundled font every new theme starts with. */
export const DEFAULT_FONT: FontRef = { file: "DejaVuSans.ttf", family: "DejaVu Sans" };

const at = (pct: number): Len => ({ pct, px: 0 });

/** The mouse pointer of a theme that does not say: on, a white arrow of 24 px (as theme.rs `Pointer::default`). */
export function defaultPointer(): Pointer {
  return { enabled: true, style: "arrow", color: "#ffffff", size: 24, image: null };
}

/**
 * The theme's mouse pointer with every missing field at its default. A theme without a `pointer`
 * section has the default one (as theme.rs reads it); the theme itself is not changed, so
 * themes written before the pointer existed stay as they are until the pointer is edited.
 */
export function pointerOf(theme: Theme): Pointer {
  return { ...defaultPointer(), ...theme.pointer };
}

/** A new theme over `backgroundFile`: a plain list menu, a title and a countdown. */
export function defaultTheme(backgroundFile: string): Theme {
  const family = DEFAULT_FONT.family;
  return {
    version: 1,
    background: { image: backgroundFile, fit: "fill", color: "#000000", dim: 0, effect: null },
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
      highlight_style: "fill",
      columns: 4,
    },
    title: { text: "Choose a system", x: at(50), y: at(20), font: family, size: 36, color: "#ffffff", align: "center" },
    countdown: { text: "Starting in %d s", x: at(50), y: at(80), font: family, size: 20, color: "#ffffff", align: "center" },
    hint: null,
    icons: {},
    animation: defaultAnimation(),
    pointer: defaultPointer(),
  };
}

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** `value` with every field of `defaults` it lacks filled in, recursively through groups. */
function filled<T>(value: unknown, defaults: T): T {
  if (!isObject(value) || !isObject(defaults)) return (value === undefined ? defaults : value) as T;
  const out: Record<string, unknown> = { ...value };
  for (const [k, d] of Object.entries(defaults)) out[k] = filled(value[k], d);
  return out as T;
}

/**
 * A theme as nova-render reads it: fields added since the theme was written (animation, live
 * background, highlight style, grid columns) get their defaults, which change nothing, as
 * theme.rs does with `#[serde(default)]`. `theme` must already be valid apart from those.
 */
export function withDefaults(theme: Theme): Theme {
  const t = structuredClone(theme);
  t.background.effect = t.background.effect === undefined || t.background.effect === null ? null : filled(t.background.effect, defaultEffect(t.background.effect.kind));
  t.menu.highlight_style ??= "fill";
  t.menu.columns ??= 4;
  t.background.image ??= null;
  t.menu.panel ??= null;
  t.title ??= null;
  t.countdown ??= null;
  t.hint ??= null;
  t.fonts ??= [];
  t.icons ??= {};
  t.animation = filled(t.animation, defaultAnimation());
  for (const w of [...(t.buttons ?? []), ...(t.labels ?? [])]) {
    w.image ??= null;
    w.text ??= null;
  }
  for (const l of t.labels ?? []) l.box ??= null;
  return t;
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
