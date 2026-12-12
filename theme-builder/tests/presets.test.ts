import { describe, expect, it } from "vitest";
import { defaultTheme, withDefaults } from "../src/model";
import { motionProblems } from "../src/motion";
import { applyPreset, PRESETS } from "../src/presets";
import { expectFixture } from "./fixture";

/** A theme of the user's own: fonts, background image, icons and texts that presets must keep. */
function mine() {
  const t = defaultTheme("images/photo.jpg");
  t.fonts.push({ file: "fonts/Mono.ttf", family: "Mono" });
  t.menu.font = "Mono";
  t.title!.font = "Mono";
  t.title!.text = "Hello {time}";
  t.background.fit = "center";
  t.icons = { windows: "images/win.png", arch: "images/a.png" };
  return t;
}

describe("presets", () => {
  it("has at least five looks with plain, unique names, one of them without any motion", () => {
    expect(PRESETS.length).toBeGreaterThanOrEqual(5);
    expect(new Set(PRESETS.map((p) => p.id)).size).toBe(PRESETS.length);
    const still = PRESETS.find((p) => p.id === "still")!;
    expect(applyPreset(defaultTheme("bg.png"), still)).toEqual(defaultTheme("bg.png"));
    expect(PRESETS.filter((p) => p.background.effect).map((p) => p.background.effect!.kind).sort()).toEqual(["gradient", "matrix", "snow", "starfield"]);
  });

  it("keeps the user's fonts, background image, icons and texts", () => {
    const before = mine();
    for (const p of PRESETS) {
      const t = applyPreset(before, p);
      expect(t.fonts).toEqual(before.fonts);
      expect([t.background.image, t.background.fit]).toEqual(["images/photo.jpg", "center"]);
      expect(t.icons).toEqual(before.icons);
      expect([t.menu.font, t.title!.font, t.title!.text, t.countdown!.text]).toEqual(["Mono", "Mono", "Hello {time}", before.countdown!.text]);
      // Texts that are off stay off; nothing the theme lacks is added.
      expect(t.hint).toBeNull();
      expect(withDefaults(t)).toEqual(t);
      expect(motionProblems(t), p.id).toEqual([]);
    }
    // The theme given is not changed.
    expect(before).toEqual(mine());
  });

  it("gives themes nova-render accepts (checked by the Rust tests)", () => {
    const themes = PRESETS.map((p) => {
      const t = applyPreset(defaultTheme("background.png"), p);
      t.hint = { ...t.countdown!, text: "Enter to start" };
      return applyPreset(t, p);
    });
    expectFixture("presets.json", JSON.stringify(themes, null, 1) + "\n");
  });
});
