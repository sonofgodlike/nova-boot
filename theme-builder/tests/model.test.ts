import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { defaultEntries, defaultTheme, LIMITS, PREVIEW_SIZES, type Theme } from "../src/model";

const fixture = (name: string) => readFileSync(new URL(`./fixtures/${name}`, import.meta.url), "utf8").replace(/\r\n/g, "\n");

const pct = (p: number) => ({ pct: p, px: 0 });

describe("defaultTheme", () => {
  it("has the plan's exact values", () => {
    const t: Theme = defaultTheme("my background.jpg");
    expect(t).toEqual({
      version: 1,
      background: { image: "my background.jpg", fit: "fill", color: "#000000", dim: 0 },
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
    expect(JSON.stringify(defaultTheme("background.png"), null, 2) + "\n").toBe(fixture("default-theme.json"));
  });

  it("LIMITS match the fixture the Rust side checks", () => {
    expect(JSON.stringify(LIMITS, null, 2) + "\n").toBe(fixture("limits.json"));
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
