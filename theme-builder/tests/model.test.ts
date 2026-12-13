import { describe, expect, it } from "vitest";
import { defaultAnimation, defaultEntries, defaultPointer, defaultTheme, pointerOf, EASINGS, LIMITS, MOTION_LIMITS, POINTER_LIMITS, PREVIEW_SIZES, withDefaults, type Theme } from "../src/model";
import { expectFixture, fixture } from "./fixture";

const pct = (p: number) => ({ pct: p, px: 0 });

describe("defaultTheme", () => {
  it("has the plan's exact values", () => {
    const t: Theme = defaultTheme("my background.jpg");
    expect(t).toEqual({
      version: 1,
      background: { image: "my background.jpg", fit: "fill", color: "#000000", dim: 0, effect: null },
      fonts: [{ file: "DejaVuSans.ttf", family: "DejaVu Sans" }],
      menu: {
        rect: { x: pct(30), y: pct(35), w: pct(40), h: pct(40) },
        layout: "list",
        item_height: 48,
        spacing: 8,
        font: "DejaVu Sans",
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
      title: {
        text: "Choose a system", x: pct(50), y: pct(20),
        font: "DejaVu Sans", size: 36, color: "#ffffff", align: "center",
      },
      countdown: {
        text: "Starting in %d s", x: pct(50), y: pct(80),
        font: "DejaVu Sans", size: 20, color: "#ffffff", align: "center",
      },
      hint: null,
      icons: {},
      animation: {
        speed: 100,
        entrance: { style: "none", duration_ms: 320, stagger_ms: 45, distance: 24, easing: "ease-out-cubic" },
        highlight: { duration_ms: 0, easing: "ease-out-cubic" },
        selected: { icon_scale: 100, duration_ms: 160, easing: "ease-out-cubic" },
        idle: { style: "none", period_ms: 2400, amount: 25 },
        exit: { style: "none", duration_ms: 350, easing: "ease-in-cubic" },
      },
      pointer: { enabled: true, style: "arrow", color: "#ffffff", size: 24, image: null },
    });
  });

  it("round-trips through JSON unchanged", () => {
    const t = defaultTheme("background.png");
    expect(JSON.parse(JSON.stringify(t))).toEqual(t);
    expect(JSON.stringify(JSON.parse(JSON.stringify(t)))).toBe(JSON.stringify(t));
  });

  it("returns a fresh object each time", () => {
    const a = defaultTheme("a.png");
    a.menu.rect.x.pct = 99;
    expect(defaultTheme("a.png").menu.rect.x.pct).toBe(30);
  });

  // The Rust tests in src-tauri read these fixtures and check them against nova-render, so a
  // mismatch between model.ts and theme.rs fails one side or the other.
  it("matches the fixture the Rust side validates", () => {
    expectFixture("default-theme.json", JSON.stringify(defaultTheme("background.png"), null, 2) + "\n");
  });

  it("LIMITS match the fixture the Rust side checks", () => {
    expect(JSON.stringify(LIMITS, null, 2) + "\n").toBe(fixture("limits.json"));
  });

  it("MOTION_LIMITS and EASINGS match the fixture the Rust side checks against motion.rs", () => {
    expectFixture("motion-limits.json", JSON.stringify({ ...MOTION_LIMITS, easings: EASINGS }, null, 2) + "\n");
  });
});

describe("withDefaults", () => {
  /** A theme as written before animations: none of the new fields. */
  function older(): Theme {
    const t = defaultTheme("bg.png") as unknown as Record<string, any>;
    delete t.animation;
    delete t.background.effect;
    delete t.menu.highlight_style;
    delete t.menu.columns;
    delete t.hint;
    return t as unknown as Theme;
  }

  it("fills in what older themes lack, changing nothing else", () => {
    expect(withDefaults(older())).toEqual(defaultTheme("bg.png"));
  });

  it("keeps every value the theme has, and fills only missing ones inside groups", () => {
    const t = defaultTheme("bg.png");
    t.animation.entrance.style = "rise";
    t.background.effect = { kind: "snow", speed: 150, density: 20, colors: ["#ffffff"], seed: 7 };
    t.menu.layout = "grid";
    t.menu.columns = 3;
    expect(withDefaults(t)).toEqual(t);
    const partial = structuredClone(t) as unknown as Record<string, any>;
    partial.animation = { speed: 50, entrance: { style: "fade" } };
    partial.background.effect = { kind: "matrix" };
    const filled = withDefaults(partial as unknown as Theme);
    expect(filled.animation.speed).toBe(50);
    expect(filled.animation.entrance).toEqual({ ...defaultAnimation().entrance, style: "fade" });
    expect(filled.animation.exit).toEqual(defaultAnimation().exit);
    expect(filled.background.effect).toEqual({ kind: "matrix", speed: 100, density: 50, colors: [], seed: 0 });
  });

  it("does not change the theme it is given", () => {
    const t = older();
    const before = JSON.stringify(t);
    withDefaults(t);
    expect(JSON.stringify(t)).toBe(before);
  });
});

describe("preview defaults", () => {
  it("sizes start at 1600x900 and offer the plan's others", () => {
    expect(PREVIEW_SIZES).toEqual([[1600, 900], [1280, 800], [1920, 1080], [1366, 768]]);
  });

  it("sample entries use known icon classes", () => {
    const entries = defaultEntries();
    expect(entries.map((e) => e.title)).toEqual(["CachyOS", "Windows Boot Manager", "Firmware settings", "Reboot"]);
    for (const e of entries) expect(LIMITS.iconClasses).toContain(e.icon);
  });
});

describe("mouse pointer", () => {
  it("defaults to an arrow, white, 24 px, on, no image (as theme.rs)", () => {
    expect(defaultPointer()).toEqual({ enabled: true, style: "arrow", color: "#ffffff", size: 24, image: null });
    const p = defaultPointer();
    expect(p.size).toBeGreaterThanOrEqual(POINTER_LIMITS.min);
    expect(p.size).toBeLessThanOrEqual(POINTER_LIMITS.max);
  });

  it("limits are the ones in theme.rs", () => {
    expect([POINTER_LIMITS.min, POINTER_LIMITS.max]).toEqual([8, 96]);
  });

  it("pointerOf gives the default for themes written before it existed, without changing them", () => {
    const { pointer: _ignored, ...older } = defaultTheme("bg.png");
    const t = older as Theme;
    const before = JSON.stringify(t);
    expect(t.pointer).toBeUndefined();
    expect(pointerOf(t)).toEqual(defaultPointer());
    expect(JSON.stringify(t)).toBe(before);
    expect(withDefaults(t).pointer).toBeUndefined();
    expect(defaultTheme("bg.png").pointer).toEqual(defaultPointer());
  });

  it("keeps what a theme says and fills only what is missing", () => {
    const t = { ...defaultTheme("bg.png"), pointer: { enabled: false, style: "ring", color: "#123456" } } as unknown as Theme;
    expect(pointerOf(t)).toEqual({ enabled: false, style: "ring", color: "#123456", size: 24, image: null });
    const own = { ...defaultTheme("bg.png"), pointer: { enabled: true, style: "dot" as const, color: "#ff0000", size: 96, image: "cursor.png" } };
    expect(pointerOf(own)).toEqual(own.pointer);
  });
});
