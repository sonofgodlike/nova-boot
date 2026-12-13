// Complete looks built from the theme's settings. A preset sets the menu, the text styles, the
// background colour and live effect and every animation; it keeps the user's fonts, background
// image, icons and texts.

import { defaultAnimation, type Animation, type Button, type Effect, type Menu, type TextEl, type Theme } from "./model";

type TextStyle = Pick<TextEl, "x" | "y" | "size" | "color" | "align">;

export interface Preset {
  id: string;
  name: string;
  /** One line about the look. */
  about: string;
  background: { color: string; dim: number; effect: Effect | null };
  /** Everything of the menu but its font. */
  menu: Omit<Menu, "font">;
  /** Styles for the title, countdown and hint, used when the theme shows them. */
  text: { title: TextStyle; countdown: TextStyle; hint: TextStyle };
  animation: Animation;
  /** Buttons (in the theme's menu font) added when the theme has none. */
  buttons?: Omit<Button, "font">[];
}

const at = (pct: number) => ({ pct, px: 0 });
const centred = (y: number, size: number, color: string): TextStyle => ({ x: at(50), y: at(y), size, color, align: "center" });
const left = (x: number, y: number, size: number, color: string): TextStyle => ({ x: at(x), y: at(y), size, color, align: "left" });

/** Animation settings: `defaultAnimation()` with `parts` over it. */
function motion(parts: Partial<Animation>): Animation {
  return { ...defaultAnimation(), ...parts };
}

export const PRESETS: readonly Preset[] = [
  {
    id: "clean",
    name: "Clean",
    about: "Large icons in a row that rise into place; a soft glow glides between them.",
    background: { color: "#000000", dim: 30, effect: null },
    menu: {
      rect: { x: at(10), y: at(36), w: at(80), h: at(32) },
      layout: "row",
      item_height: 160,
      spacing: 28,
      size: 20,
      color: "#ffffff",
      selected_color: "#ffffff",
      highlight: { color: "#ffffff", opacity: 18, radius: 26, padding: 16 },
      panel: null,
      icon_size: 76,
      show_icons: true,
      highlight_style: "fill",
      columns: 4,
    },
    text: { title: centred(22, 34, "#ffffff"), countdown: centred(82, 16, "#d8d8d8"), hint: centred(91, 14, "#a8a8a8") },
    buttons: [
      {
        rect: { x: { pct: 100, px: -156 }, y: { pct: 0, px: 20 }, w: { pct: 0, px: 136 }, h: { pct: 0, px: 40 } },
        image: null,
        text: "Power off",
        size: 16,
        color: "#ffffff",
        box: { color: "#ffffff", opacity: 18, radius: 20, padding: 8 },
        focus_color: "#000000",
        focus_box: { color: "#ffffff", opacity: 90, radius: 20, padding: 8 },
        action: { kind: "poweroff" },
      },
    ],
    animation: motion({
      entrance: { style: "rise", duration_ms: 560, stagger_ms: 70, distance: 30, easing: "ease-out-quint" },
      highlight: { duration_ms: 280, easing: "ease-out-cubic" },
      selected: { icon_scale: 115, duration_ms: 240, easing: "ease-out-back" },
      idle: { style: "breathe", period_ms: 3200, amount: 20 },
      exit: { style: "zoom", duration_ms: 420, easing: "ease-in-cubic" },
    }),
  },
  {
    id: "terminal",
    name: "Terminal",
    about: "A plain list on falling blue characters, marked with an underline.",
    background: { color: "#000000", dim: 70, effect: { kind: "matrix", speed: 100, density: 45, colors: ["#1793d1", "#0b4f75"], seed: 1 } },
    menu: {
      rect: { x: at(8), y: at(28), w: at(46), h: at(56) },
      layout: "list",
      item_height: 40,
      spacing: 6,
      size: 22,
      color: "#c8d0d8",
      selected_color: "#ffffff",
      highlight: { color: "#1793d1", opacity: 100, radius: 0, padding: 8 },
      panel: { color: "#000000", opacity: 75, radius: 0, padding: 16 },
      icon_size: 24,
      show_icons: true,
      highlight_style: "underline",
      columns: 4,
    },
    text: { title: left(8, 15, 30, "#1793d1"), countdown: left(8, 87, 16, "#c8d0d8"), hint: left(8, 92, 14, "#7f8c99") },
    animation: motion({
      entrance: { style: "slide", duration_ms: 260, stagger_ms: 40, distance: 40, easing: "ease-out-cubic" },
      highlight: { duration_ms: 120, easing: "linear" },
      exit: { style: "fade", duration_ms: 300, easing: "ease-in" },
    }),
  },
  {
    id: "starfield",
    name: "Starfield",
    about: "Stars fly past behind a dark rounded panel; the menu fades in.",
    background: { color: "#02030a", dim: 45, effect: { kind: "starfield", speed: 100, density: 70, colors: [], seed: 0 } },
    menu: {
      rect: { x: at(32), y: at(34), w: at(36), h: at(42) },
      layout: "list",
      item_height: 52,
      spacing: 10,
      size: 24,
      color: "#ffffff",
      selected_color: "#000000",
      highlight: { color: "#ffffff", opacity: 88, radius: 26, padding: 12 },
      panel: { color: "#000000", opacity: 45, radius: 28, padding: 18 },
      icon_size: 30,
      show_icons: true,
      highlight_style: "fill",
      columns: 4,
    },
    text: { title: centred(20, 36, "#ffffff"), countdown: centred(82, 18, "#cfd6ff"), hint: centred(91, 14, "#8a93b8") },
    animation: motion({
      entrance: { style: "fade", duration_ms: 600, stagger_ms: 60, distance: 24, easing: "ease-out" },
      highlight: { duration_ms: 220, easing: "ease-in-out" },
      selected: { icon_scale: 110, duration_ms: 180, easing: "ease-out-cubic" },
      exit: { style: "zoom", duration_ms: 500, easing: "ease-in-cubic" },
    }),
  },
  {
    id: "aurora",
    name: "Aurora",
    about: "Slowly drifting green and violet light behind a grid of outlined icons.",
    background: { color: "#000000", dim: 0, effect: { kind: "gradient", speed: 60, density: 50, colors: ["#0b3d2e", "#1f7a5a", "#3b2a6b", "#0d1b4a"], seed: 0 } },
    menu: {
      rect: { x: at(22), y: at(32), w: at(56), h: at(50) },
      layout: "grid",
      item_height: 140,
      spacing: 20,
      size: 18,
      color: "#e8fff4",
      selected_color: "#ffffff",
      highlight: { color: "#ffffff", opacity: 90, radius: 18, padding: 12 },
      panel: null,
      icon_size: 64,
      show_icons: true,
      highlight_style: "outline",
      columns: 3,
    },
    text: { title: centred(18, 36, "#ffffff"), countdown: centred(88, 16, "#c9efe0"), hint: centred(94, 13, "#9cc9b8") },
    animation: motion({
      entrance: { style: "rise", duration_ms: 700, stagger_ms: 90, distance: 40, easing: "ease-out-quint" },
      highlight: { duration_ms: 350, easing: "ease-in-out" },
      selected: { icon_scale: 120, duration_ms: 260, easing: "ease-out-cubic" },
      idle: { style: "breathe", period_ms: 4000, amount: 30 },
      exit: { style: "fade", duration_ms: 600, easing: "ease-in-out" },
    }),
  },
  {
    id: "snow",
    name: "Snow",
    about: "Snow falls over the background; a bar marks the chosen entry.",
    background: { color: "#0a1420", dim: 35, effect: { kind: "snow", speed: 80, density: 60, colors: ["#ffffff", "#dce9ff"], seed: 0 } },
    menu: {
      rect: { x: at(30), y: at(35), w: at(40), h: at(42) },
      layout: "list",
      item_height: 48,
      spacing: 8,
      size: 24,
      color: "#eef4ff",
      selected_color: "#ffffff",
      highlight: { color: "#ffffff", opacity: 100, radius: 2, padding: 10 },
      panel: { color: "#0a1420", opacity: 55, radius: 14, padding: 18 },
      icon_size: 30,
      show_icons: true,
      highlight_style: "bar",
      columns: 4,
    },
    text: { title: centred(20, 36, "#ffffff"), countdown: centred(82, 18, "#dce9ff"), hint: centred(91, 14, "#a9bbd6") },
    animation: motion({
      entrance: { style: "fade", duration_ms: 450, stagger_ms: 50, distance: 24, easing: "ease-out-cubic" },
      highlight: { duration_ms: 200, easing: "ease-out-cubic" },
      exit: { style: "fade", duration_ms: 400, easing: "ease-in-cubic" },
    }),
  },
  {
    id: "glass",
    name: "Glass",
    about: "Frosted glass: a blurred, softly lit panel with a glass pill that glides between the entries. Best over a photo.",
    background: { color: "#0b1226", dim: 8, effect: null },
    menu: {
      rect: { x: at(28), y: at(30), w: at(44), h: at(46) },
      layout: "list",
      item_height: 54,
      spacing: 8,
      size: 24,
      color: "#ffffff",
      selected_color: "#ffffff",
      highlight: {
        color: "#ffffff",
        opacity: 16,
        radius: 27,
        padding: 14,
        glass: { blur: 6, tint: "#ffffff", tint_opacity: 10, shine: 45, border: "#ffffff", border_opacity: 50 },
      },
      panel: {
        color: "#ffffff",
        opacity: 8,
        radius: 30,
        padding: 16,
        glass: { blur: 28, tint: "#dbe6ff", tint_opacity: 14, shine: 35, border: "#ffffff", border_opacity: 38 },
      },
      icon_size: 30,
      show_icons: true,
      highlight_style: "pill",
      columns: 4,
    },
    text: { title: centred(18, 38, "#ffffff"), countdown: centred(84, 18, "#e8eeff"), hint: centred(92, 14, "#c4cde6") },
    animation: motion({
      entrance: { style: "rise", duration_ms: 520, stagger_ms: 55, distance: 22, easing: "ease-out-quint" },
      highlight: { duration_ms: 320, easing: "ease-out-quint" },
      selected: { icon_scale: 108, duration_ms: 220, easing: "ease-out-cubic" },
      exit: { style: "fade", duration_ms: 380, easing: "ease-in-cubic" },
    }),
  },
  {
    id: "midnight",
    name: "Midnight",
    about: "Deep navy with a dark panel; a light sweep crosses the chosen entry.",
    background: { color: "#04060f", dim: 20, effect: null },
    menu: {
      rect: { x: at(30), y: at(32), w: at(40), h: at(44) },
      layout: "list",
      item_height: 50,
      spacing: 8,
      size: 24,
      color: "#b8c4ff",
      selected_color: "#ffffff",
      highlight: { color: "#4f6bff", opacity: 85, radius: 12, padding: 12 },
      panel: { color: "#0a1030", opacity: 82, radius: 18, padding: 16 },
      icon_size: 30,
      show_icons: true,
      highlight_style: "shine",
      columns: 4,
    },
    text: { title: centred(19, 36, "#e4e9ff"), countdown: centred(84, 18, "#8e9cff"), hint: centred(92, 14, "#6a77c4") },
    animation: motion({
      entrance: { style: "fade", duration_ms: 480, stagger_ms: 50, distance: 24, easing: "ease-out" },
      highlight: { duration_ms: 240, easing: "ease-out-cubic" },
      selected: { icon_scale: 105, duration_ms: 200, easing: "ease-out-cubic" },
      exit: { style: "fade", duration_ms: 350, easing: "ease-in-cubic" },
    }),
  },
  {
    id: "neon",
    name: "Neon",
    about: "Black with hot pink light: the chosen entry glows.",
    background: { color: "#07000f", dim: 25, effect: null },
    menu: {
      rect: { x: at(30), y: at(32), w: at(40), h: at(44) },
      layout: "list",
      item_height: 50,
      spacing: 10,
      size: 24,
      color: "#7ff3ff",
      selected_color: "#ffffff",
      highlight: { color: "#ff2bd6", opacity: 40, radius: 10, padding: 12 },
      panel: { color: "#10001e", opacity: 70, radius: 12, padding: 18 },
      icon_size: 30,
      show_icons: true,
      highlight_style: "glow",
      columns: 4,
    },
    text: { title: centred(19, 38, "#ff5be3"), countdown: centred(84, 18, "#7ff3ff"), hint: centred(92, 14, "#a66bb8") },
    animation: motion({
      entrance: { style: "slide", duration_ms: 360, stagger_ms: 50, distance: 36, easing: "ease-out-cubic" },
      highlight: { duration_ms: 200, easing: "ease-out-cubic" },
      idle: { style: "breathe", period_ms: 2200, amount: 30 },
      exit: { style: "fade", duration_ms: 300, easing: "ease-in" },
    }),
  },
  {
    id: "paper",
    name: "Paper",
    about: "Warm off-white with dark text; the chosen entry pops up a little.",
    background: { color: "#efe9dc", dim: 0, effect: null },
    menu: {
      rect: { x: at(30), y: at(30), w: at(40), h: at(46) },
      layout: "list",
      item_height: 52,
      spacing: 8,
      size: 24,
      color: "#3b372f",
      selected_color: "#1c1a16",
      highlight: { color: "#ffffff", opacity: 100, radius: 12, padding: 12 },
      panel: { color: "#fbf8f0", opacity: 92, radius: 16, padding: 16 },
      icon_size: 30,
      show_icons: true,
      highlight_style: "pop",
      columns: 4,
    },
    text: { title: centred(18, 36, "#2a2722"), countdown: centred(84, 18, "#5a5448"), hint: centred(92, 14, "#8a8274") },
    animation: motion({
      entrance: { style: "fade", duration_ms: 400, stagger_ms: 40, distance: 24, easing: "ease-out" },
      highlight: { duration_ms: 180, easing: "ease-out-cubic" },
      selected: { icon_scale: 100, duration_ms: 260, easing: "ease-out-cubic" },
      exit: { style: "fade", duration_ms: 300, easing: "ease-in" },
    }),
  },
  {
    id: "retro",
    name: "Retro",
    about: "Amber on black with square corners; the highlight bounces into place.",
    background: { color: "#0a0600", dim: 0, effect: null },
    menu: {
      rect: { x: at(25), y: at(30), w: at(50), h: at(48) },
      layout: "list",
      item_height: 44,
      spacing: 6,
      size: 24,
      color: "#ffb000",
      selected_color: "#1a1000",
      highlight: { color: "#ffb000", opacity: 100, radius: 0, padding: 8 },
      panel: { color: "#140c00", opacity: 85, radius: 0, padding: 16 },
      icon_size: 28,
      show_icons: true,
      highlight_style: "bounce",
      columns: 4,
    },
    text: { title: left(25, 16, 32, "#ffb000"), countdown: left(25, 86, 16, "#c98a00"), hint: left(25, 92, 14, "#8a5e00") },
    animation: motion({
      entrance: { style: "slide", duration_ms: 240, stagger_ms: 35, distance: 32, easing: "ease-out-cubic" },
      highlight: { duration_ms: 380, easing: "ease-out-back" },
      exit: { style: "fade", duration_ms: 250, easing: "linear" },
    }),
  },
  {
    id: "still",
    name: "Still",
    about: "No animation and no live background: a plain list.",
    background: { color: "#000000", dim: 0, effect: null },
    menu: {
      rect: { x: at(30), y: at(35), w: at(40), h: at(40) },
      layout: "list",
      item_height: 48,
      spacing: 8,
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
    text: { title: centred(20, 36, "#ffffff"), countdown: centred(80, 20, "#ffffff"), hint: centred(90, 16, "#ffffff") },
    animation: defaultAnimation(),
  },
];

/**
 * `theme` with `preset`'s look: its menu (in the theme's menu font), text styles, background colour,
 * dim and live effect, and animation. Fonts, background image and fit, icons, which texts are shown
 * and what they say are kept.
 */
export function applyPreset(theme: Theme, preset: Preset): Theme {
  const t = structuredClone(theme);
  const p = structuredClone(preset);
  t.background = { ...t.background, color: p.background.color, dim: p.background.dim, effect: p.background.effect };
  t.menu = { ...p.menu, font: t.menu.font };
  for (const id of ["title", "countdown", "hint"] as const) {
    const el = t[id];
    if (el) t[id] = { ...el, ...p.text[id] };
  }
  t.animation = p.animation;
  if (p.buttons && !(t.buttons && t.buttons.length > 0)) t.buttons = p.buttons.map((b) => ({ ...b, font: t.menu.font }));
  return t;
}
