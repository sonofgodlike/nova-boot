import { describe, expect, it } from "vitest";
import { defaultTheme, EASINGS } from "../src/model";
import {
  bezierText,
  clampPoint,
  clockNow,
  launch,
  motionArgs,
  motionProblems,
  newClock,
  parseEasing,
  pause,
  presetName,
  replay,
  resume,
  selectionChanged,
  usesClock,
} from "../src/motion";

describe("easings", () => {
  it("parses every preset name to its points", () => {
    for (const [name, p] of Object.entries(EASINGS)) expect(parseEasing(name)).toEqual(p);
  });

  it("parses cubic-bezier as motion.rs does: x in 0..1, y in -2..3, thousandths", () => {
    expect(parseEasing("cubic-bezier(0.1,-0.8,0.9,2.5)")).toEqual([100, -800, 900, 2500]);
    expect(parseEasing("cubic-bezier( 0 , 1 , .5 , 3 )")).toEqual([0, 1000, 500, 3000]);
    expect(parseEasing("cubic-bezier(0.1234,0,1,1)")).toEqual([123, 0, 1000, 1000]);
    expect(parseEasing("cubic-bezier(0,-0.0005,1,1)")).toEqual([0, -1, 1000, 1000]);
    for (const bad of [
      "cubic-bezier(1.1,0,1,1)",
      "cubic-bezier(-0.1,0,1,1)",
      "cubic-bezier(0,3.1,1,1)",
      "cubic-bezier(0,-2.1,1,1)",
      "cubic-bezier(0,0,1)",
      "cubic-bezier(0,0,1,1,1)",
      "cubic-bezier(a,0,1,1)",
      "cubic-bezier(0,0,1,1",
      "cubic-bezier(0x1,0,1,1)",
      "Linear",
      "toString",
      "",
    ]) {
      expect(parseEasing(bad), bad).toBeNull();
    }
  });

  it("writes points back as text that parses to the same points", () => {
    for (const p of [[0, 0, 1000, 1000], [123, -800, 999, 2500], [330, 1000, 680, 1000]] as const) {
      expect(parseEasing(bezierText([...p]))).toEqual(p);
    }
    expect(bezierText([100, -800, 900, 2500])).toBe("cubic-bezier(0.1,-0.8,0.9,2.5)");
    expect(presetName([330, 1000, 680, 1000])).toBe("ease-out-cubic");
    expect(presetName([331, 1000, 680, 1000])).toBeNull();
  });

  it("keeps a typed control point in range", () => {
    expect(clampPoint(0, 1.5)).toBe(1);
    expect(clampPoint(2, -1)).toBe(0);
    expect(clampPoint(1, 4)).toBe(3);
    expect(clampPoint(3, -9)).toBe(-2);
    expect(clampPoint(1, 0.12345)).toBe(0.123);
    expect(clampPoint(0, NaN)).toBeNull();
  });
});

describe("motionProblems", () => {
  it("accepts the defaults and every value at the edges of motion.rs' ranges", () => {
    const t = defaultTheme("bg.png");
    expect(motionProblems(t)).toEqual([]);
    t.animation.speed = 25;
    t.animation.entrance = { style: "slide", duration_ms: 10000, stagger_ms: 1000, distance: 1000, easing: "cubic-bezier(0,3,1,-2)" };
    t.animation.selected.icon_scale = 200;
    t.animation.idle = { style: "breathe", period_ms: 200, amount: 100 };
    t.menu.columns = 16;
    t.background.effect = { kind: "snow", speed: 400, density: 1, colors: ["#000000", "#111111", "#222222", "#333333"], seed: 4294967295 };
    expect(motionProblems(t)).toEqual([]);
  });

  it("names each value out of range in plain words", () => {
    const t = defaultTheme("bg.png");
    t.animation.speed = 24;
    t.animation.entrance.duration_ms = 10001;
    t.animation.entrance.stagger_ms = 1001;
    t.animation.entrance.distance = 1001;
    t.animation.highlight.easing = "bouncy";
    t.animation.selected.icon_scale = 99;
    t.animation.idle.period_ms = 199;
    t.animation.idle.amount = 101;
    t.animation.exit.duration_ms = 10001;
    t.menu.columns = 0;
    t.background.effect = { kind: "matrix", speed: 401, density: 0, colors: ["#000000", "#000000", "#000000", "#000000", "#000000"], seed: -1 };
    const got = motionProblems(t);
    expect(got.map((p) => p.path)).toEqual([
      "background.effect.speed",
      "background.effect.density",
      "background.effect.seed",
      "background.effect.colors",
      "animation.speed",
      "animation.entrance.duration_ms",
      "animation.entrance.stagger_ms",
      "animation.entrance.distance",
      "animation.highlight.easing",
      "animation.selected.icon_scale",
      "animation.idle.period_ms",
      "animation.idle.amount",
      "animation.exit.duration_ms",
      "menu.columns",
    ]);
    expect(got[4].message).toBe("must be a number from 25 to 400, not 24");
    expect(got[3].message).toBe("5 colours, at most 4 allowed");
  });

  it("knows when a text shows the clock", () => {
    const t = defaultTheme("bg.png");
    expect(usesClock(t)).toBe(false);
    t.title!.text = "It is {time}";
    expect(usesClock(t)).toBe(true);
  });
});

describe("preview clock", () => {
  it("pauses and resumes without a jump", () => {
    let c = newClock(1000, 2);
    expect(motionArgs(c, 1500)).toEqual({ now: 1500, shownAt: 1000, selectedAt: 1000, from: 2, launchedAt: null });
    c = pause(c, 1500);
    expect(clockNow(c, 9000)).toBe(1500);
    expect(pause(c, 1700)).toBe(c);
    c = resume(c, 2500);
    // 1000 ms paused: everything moved on by that much, so 500 ms have passed since shown.
    expect(motionArgs(c, 2500)).toEqual({ now: 2500, shownAt: 2000, selectedAt: 2000, from: 2, launchedAt: null });
    expect(resume(c, 3000)).toBe(c);
  });

  it("remembers the selection change, launch and replay at the picture's time", () => {
    let c = newClock(0, 0);
    c = selectionChanged(c, 0, 300.7);
    expect(motionArgs(c, 400)).toEqual({ now: 400, shownAt: 0, selectedAt: 300, from: 0, launchedAt: null });
    c = launch(c, 500);
    expect(motionArgs(c, 600).launchedAt).toBe(500);
    c = replay(c, 1, 700);
    expect(motionArgs(c, 800)).toEqual({ now: 800, shownAt: 700, selectedAt: 700, from: 1, launchedAt: null });
    // While paused, a replay starts at the paused moment and stays paused there.
    c = pause(c, 900);
    c = replay(c, 1, 5000);
    expect(motionArgs(c, 6000)).toEqual({ now: 900, shownAt: 900, selectedAt: 900, from: 1, launchedAt: null });
    expect(motionArgs(newClock(-5, 0), -1).now).toBe(0);
  });
});
