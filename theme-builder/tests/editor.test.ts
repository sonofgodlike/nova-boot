import { describe, expect, it } from "vitest";
import {
  defaultTextEl,
  editEntries,
  entryAt,
  moveSelection,
  placeItems,
  elementBox,
  folderName,
  isDirty,
  problemLines,
  themeJson,
  uniqueFamily,
  handleAt,
  hitTest,
  moveElement,
  moveLen,
  measurerFrom,
  moveRect,
  PREVIEW_COUNTDOWN,
  resizeRect,
  resolve,
  selectedAfter,
  toFramePoint,
  textsToMeasure,
  toPercent,
  type Size,
  type TextMeasurer,
} from "../src/editor";
import { defaultEntries, defaultTheme, type Rect, type Theme, type ViewEntry } from "../src/model";
import { expectFixture } from "./fixture";

const len = (pct: number, px = 0) => ({ pct, px });
const SIZE: Size = [1600, 900];

/** Every character is half the size wide; lines are 1.25 x the size high. */
const measure: TextMeasurer = (_font, size, text) => ({ width: (text.length * size) / 2, height: size * 1.25 });

describe("resolve", () => {
  it("matches layout.rs: round(pct * axis / 100) + px, half away from zero", () => {
    expect(resolve(len(50, -10), 1600)).toBe(790);
    expect(resolve(len(0, 7), 1600)).toBe(7);
    expect(resolve(len(100), 1080)).toBe(1080);
    expect(resolve(len(33.3), 100)).toBe(33);
    expect(resolve(len(-50), 101)).toBe(-51);
    expect(resolve(len(Number.NaN, 5), 1600)).toBe(5);
  });
});

describe("moveLen", () => {
  it("keeps pct and shifts px", () => {
    expect(moveLen(len(30, 4), 25, 1600)).toEqual(len(30, 29));
    expect(moveLen(len(30, 4), -10, 1600)).toEqual(len(30, -6));
  });

  it("keeps px whole", () => {
    expect(moveLen(len(30), 2.6, 1600)).toEqual(len(30, 3));
  });

  it("does not change its input", () => {
    const l = len(30, 4);
    moveLen(l, 10, 1600);
    expect(l).toEqual(len(30, 4));
  });
});

describe("toPercent", () => {
  it("converts to pct with px 0, rounded to 0.1%", () => {
    expect(toPercent(len(50, -100), 1600)).toEqual(len(43.8, 0));
    expect(toPercent(len(30, 0), 1600)).toEqual(len(30, 0));
    expect(toPercent(len(0, 160), 1600)).toEqual(len(10, 0));
  });

  it("leaves a length alone on an empty axis", () => {
    expect(toPercent(len(50, -100), 0)).toEqual(len(50, -100));
  });
});

const rect = (x: number, y: number, w: number, h: number): Rect => ({ x: len(x), y: len(y), w: len(w), h: len(h) });

describe("moveRect", () => {
  it("shifts x and y px, keeps the size", () => {
    expect(moveRect(rect(30, 35, 40, 40), 12, -7, SIZE)).toEqual({ x: len(30, 12), y: len(35, -7), w: len(40), h: len(40) });
  });

  it("allows moving past the canvas edge", () => {
    const r = moveRect(rect(30, 35, 40, 40), 5000, -5000, SIZE);
    expect(resolve(r.x, 1600)).toBe(5480);
    expect(resolve(r.y, 900)).toBe(315 - 5000);
  });
});

describe("resizeRect", () => {
  const square = rect(10, 10, 50, 50); // 100,100 500x500 on a 1000x1000 canvas
  const S: Size = [1000, 1000];

  it("nw moves x/y and shrinks w/h, keeping pct", () => {
    expect(resizeRect(square, "nw", 50, 30, S, 20)).toEqual({ x: len(10, 50), y: len(10, 30), w: len(50, -50), h: len(50, -30) });
  });

  it("se grows w/h only", () => {
    expect(resizeRect(square, "se", 40, 60, S, 20)).toEqual({ x: len(10), y: len(10), w: len(50, 40), h: len(50, 60) });
  });

  it("edges change one side only", () => {
    expect(resizeRect(square, "n", 99, 30, S, 20)).toEqual({ x: len(10), y: len(10, 30), w: len(50), h: len(50, -30) });
    expect(resizeRect(square, "s", 99, 30, S, 20)).toEqual({ x: len(10), y: len(10), w: len(50), h: len(50, 30) });
    expect(resizeRect(square, "e", 30, 99, S, 20)).toEqual({ x: len(10), y: len(10), w: len(50, 30), h: len(50) });
    expect(resizeRect(square, "w", 30, 99, S, 20)).toEqual({ x: len(10, 30), y: len(10), w: len(50, -30), h: len(50) });
    expect(resizeRect(square, "ne", 30, 30, S, 20)).toEqual({ x: len(10), y: len(10, 30), w: len(50, 30), h: len(50, -30) });
    expect(resizeRect(square, "sw", 30, 30, S, 20)).toEqual({ x: len(10, 30), y: len(10), w: len(50, -30), h: len(50, 30) });
  });

  it("clamps the size to min and keeps the opposite edge still", () => {
    const r = resizeRect(square, "nw", 600, 900, S, 20);
    expect([resolve(r.x, 1000), resolve(r.y, 1000), resolve(r.w, 1000), resolve(r.h, 1000)]).toEqual([580, 580, 20, 20]);
    const s = resizeRect(square, "se", -900, -480, S, 20);
    expect([resolve(s.x, 1000), resolve(s.y, 1000), resolve(s.w, 1000), resolve(s.h, 1000)]).toEqual([100, 100, 20, 20]);
  });

  it("allows dragging past the canvas edge", () => {
    const r = resizeRect(square, "se", 2000, 2000, S, 20);
    expect([resolve(r.w, 1000), resolve(r.h, 1000)]).toEqual([2500, 2500]);
    const n = resizeRect(square, "nw", -500, -500, S, 20);
    expect([resolve(n.x, 1000), resolve(n.y, 1000)]).toEqual([-400, -400]);
  });
});

describe("elementBox and hitTest", () => {
  const theme = defaultTheme("bg.png");

  it("menu box is its resolved rect", () => {
    expect(elementBox(theme, SIZE, "menu", measure)).toEqual({ x: 480, y: 315, w: 640, h: 360 });
  });

  it("text boxes anchor x by align, y is the top", () => {
    // "Choose a system": 15 chars * 18 = 270 wide, 45 high, centred on x 800.
    expect(elementBox(theme, SIZE, "title", measure)).toEqual({ x: 665, y: 180, w: 270, h: 45 });
    const left: Theme = { ...theme, title: { ...theme.title!, align: "left" } };
    expect(elementBox(left, SIZE, "title", measure)).toEqual({ x: 800, y: 180, w: 270, h: 45 });
    const right: Theme = { ...theme, title: { ...theme.title!, align: "right" } };
    expect(elementBox(right, SIZE, "title", measure)).toEqual({ x: 530, y: 180, w: 270, h: 45 });
  });

  it("countdown is measured with the seconds the preview shows", () => {
    const text = theme.countdown!.text.split("%d").join(String(PREVIEW_COUNTDOWN));
    expect(elementBox(theme, SIZE, "countdown", measure)!.w).toBe(text.length * 10);
  });

  it("switched-off and non-positioned elements have no box", () => {
    expect(elementBox(theme, SIZE, "hint", measure)).toBeNull();
    expect(elementBox(theme, SIZE, "background", measure)).toBeNull();
    expect(elementBox(theme, SIZE, "icons", measure)).toBeNull();
  });

  it("picks the menu inside its rect and null outside everything", () => {
    expect(hitTest(theme, SIZE, 800, 500, measure)).toBe("menu");
    expect(hitTest(theme, SIZE, 480, 315, measure)).toBe("menu");
    expect(hitTest(theme, SIZE, 1119, 674, measure)).toBe("menu");
    expect(hitTest(theme, SIZE, 1120, 500, measure)).toBeNull();
    expect(hitTest(theme, SIZE, 10, 10, measure)).toBeNull();
    expect(hitTest(theme, SIZE, -5, 500, measure)).toBeNull();
  });

  it("picks text elements", () => {
    expect(hitTest(theme, SIZE, 800, 190, measure)).toBe("title");
    expect(hitTest(theme, SIZE, 800, 730, measure)).toBe("countdown");
    expect(hitTest(theme, SIZE, 600, 190, measure)).toBeNull();
  });

  it("text drawn over the menu wins", () => {
    const over: Theme = { ...theme, title: { ...theme.title!, y: len(50) } };
    expect(hitTest(over, SIZE, 800, 460, measure)).toBe("title");
  });
});

describe("handleAt", () => {
  const box = { x: 100, y: 100, w: 400, h: 200 };
  it("finds corners and edge midpoints within reach", () => {
    expect(handleAt(box, 100, 100, 6)).toBe("nw");
    expect(handleAt(box, 503, 298, 6)).toBe("se");
    expect(handleAt(box, 500, 100, 6)).toBe("ne");
    expect(handleAt(box, 100, 300, 6)).toBe("sw");
    expect(handleAt(box, 300, 104, 6)).toBe("n");
    expect(handleAt(box, 300, 300, 6)).toBe("s");
    expect(handleAt(box, 100, 200, 6)).toBe("w");
    expect(handleAt(box, 500, 200, 6)).toBe("e");
  });

  it("returns null away from the handles", () => {
    expect(handleAt(box, 300, 200, 6)).toBeNull();
    expect(handleAt(box, 200, 100, 6)).toBeNull();
    expect(handleAt(box, 90, 100, 6)).toBeNull();
  });
});

describe("toFramePoint", () => {
  it("maps a scaled canvas to frame pixels", () => {
    expect(toFramePoint({ left: 100, top: 50, width: 800, height: 450 }, SIZE, 500, 275)).toEqual([800, 450]);
  });

  it("accounts for letterboxing", () => {
    // 800x800 box: the 1600x900 frame shows 800x450, 175 px down.
    expect(toFramePoint({ left: 0, top: 0, width: 800, height: 800 }, SIZE, 0, 175)).toEqual([0, 0]);
    expect(toFramePoint({ left: 0, top: 0, width: 800, height: 800 }, SIZE, 400, 400)).toEqual([800, 450]);
  });
});

describe("moveElement", () => {
  const theme = defaultTheme("bg.png");

  it("moves the menu rect and text anchors by px", () => {
    const m = moveElement(theme, "menu", 3, -2, SIZE);
    expect(m.menu.rect).toEqual({ x: len(30, 3), y: len(35, -2), w: len(40), h: len(40) });
    const t = moveElement(theme, "title", -10, 10, SIZE);
    expect([t.title!.x, t.title!.y]).toEqual([len(50, -10), len(20, 10)]);
  });

  it("leaves the input and other elements untouched", () => {
    const t = moveElement(theme, "countdown", 5, 5, SIZE);
    expect(theme.countdown!.x).toEqual(len(50));
    expect(t.title).toEqual(theme.title);
    expect(moveElement(theme, "background", 5, 5, SIZE)).toEqual(theme);
    expect(moveElement(theme, "hint", 5, 5, SIZE)).toEqual(theme);
  });
});

describe("defaultTextEl", () => {
  it("gives each text element a centred default in the given font", () => {
    for (const id of ["title", "countdown", "hint"] as const) {
      const t = defaultTextEl(id, "Foo");
      expect(t.font).toBe("Foo");
      expect(t.align).toBe("center");
      expect(t.text.length).toBeGreaterThan(0);
    }
    expect(defaultTextEl("countdown", "Foo").text).toContain("%d");
  });
});

describe("editEntries", () => {
  const list = defaultEntries();
  const titles = (l: ViewEntry[]) => l.map((e) => e.title);

  it("adds at the end", () => {
    expect(titles(editEntries(list, { add: { title: "Arch", icon: "arch" } }))).toEqual([
      "CachyOS", "Windows Boot Manager", "Firmware settings", "Reboot", "Arch",
    ]);
  });

  it("removes by index", () => {
    expect(titles(editEntries(list, { remove: 1 }))).toEqual(["CachyOS", "Firmware settings", "Reboot"]);
  });

  it("moves from one index to another", () => {
    expect(titles(editEntries(list, { move: [0, 2] }))).toEqual(["Windows Boot Manager", "Firmware settings", "CachyOS", "Reboot"]);
    expect(titles(editEntries(list, { move: [3, 0] }))).toEqual(["Reboot", "CachyOS", "Windows Boot Manager", "Firmware settings"]);
  });

  it("renames", () => {
    expect(editEntries(list, { rename: [2, "UEFI"] })[2]).toEqual({ title: "UEFI", icon: "firmware" });
  });

  it("sets an entry's icon", () => {
    expect(editEntries(list, { icon: [0, null] })[0]).toEqual({ title: "CachyOS", icon: null });
    expect(editEntries(list, { icon: [1, "linux"] })[1]).toEqual({ title: "Windows Boot Manager", icon: "linux" });
  });

  it("ignores out-of-range indices", () => {
    for (const op of [
      { remove: -1 }, { remove: 4 }, { remove: 1.5 },
      { move: [0, 4] as [number, number] }, { move: [-1, 0] as [number, number] }, { move: [5, 1] as [number, number] },
      { rename: [4, "x"] as [number, string] }, { rename: [-1, "x"] as [number, string] },
      { icon: [9, "linux"] as [number, string] },
    ]) {
      expect(editEntries(list, op)).toEqual(list);
    }
  });

  it("never changes its input", () => {
    const copy = structuredClone(list);
    editEntries(list, { add: { title: "x", icon: null } });
    editEntries(list, { remove: 0 });
    editEntries(list, { move: [0, 3] });
    editEntries(list, { rename: [0, "y"] });
    editEntries(list, { icon: [0, null] });
    expect(list).toEqual(copy);
  });
});

describe("selectedAfter", () => {
  it("follows the selected entry through moves", () => {
    expect(selectedAfter(0, { move: [0, 2] }, 4)).toBe(2);
    expect(selectedAfter(2, { move: [0, 3] }, 4)).toBe(1);
    expect(selectedAfter(1, { move: [3, 0] }, 4)).toBe(2);
    expect(selectedAfter(3, { move: [0, 1] }, 4)).toBe(3);
  });

  it("stays on the next entry after a removal and within the list", () => {
    expect(selectedAfter(2, { remove: 0 }, 3)).toBe(1);
    expect(selectedAfter(1, { remove: 1 }, 3)).toBe(1);
    expect(selectedAfter(3, { remove: 3 }, 3)).toBe(2);
    expect(selectedAfter(0, { remove: 0 }, 0)).toBe(0);
    expect(selectedAfter(1, { remove: 3 }, 3)).toBe(1);
  });

  it("is unchanged by other edits", () => {
    expect(selectedAfter(1, { rename: [1, "x"] }, 4)).toBe(1);
    expect(selectedAfter(1, { add: { title: "x", icon: null } }, 5)).toBe(1);
  });
});

describe("measured text", () => {
  const theme = defaultTheme("bg.png");

  it("asks for the text elements the preview draws, countdown with its seconds", () => {
    expect(textsToMeasure(theme)).toEqual([
      { font: "DejaVu Sans", size: 36, text: "Choose a system" },
      { font: "DejaVu Sans", size: 20, text: `Starting in ${PREVIEW_COUNTDOWN} s` },
    ]);
    const hint: Theme = { ...theme, title: null, hint: defaultTextEl("hint", "F") };
    expect(textsToMeasure(hint).map((t) => t.font)).toEqual(["DejaVu Sans", "F"]);
  });

  it("answers from the backend's measurements, else from the fallback", () => {
    const items = textsToMeasure(theme);
    const m = measurerFrom(items, [[301, 42], [150, 23]], measure);
    expect(m("DejaVu Sans", 36, "Choose a system")).toEqual({ width: 301, height: 42 });
    expect(m("DejaVu Sans", 20, `Starting in ${PREVIEW_COUNTDOWN} s`)).toEqual({ width: 150, height: 23 });
    expect(m("DejaVu Sans", 36, "Edited")).toEqual(measure("DejaVu Sans", 36, "Edited"));
    expect(elementBox(theme, SIZE, "title", m)).toEqual({ x: 800 - 150, y: 180, w: 301, h: 42 });
  });
});

describe("unsaved changes", () => {
  it("is clean when just saved, dirty after an edit, clean again after saving", () => {
    const theme = defaultTheme("images/bg.png");
    let saved = themeJson(theme);
    expect(isDirty(theme, saved)).toBe(false);
    theme.menu.size = 30;
    expect(isDirty(theme, saved)).toBe(true);
    saved = themeJson(theme);
    expect(isDirty(theme, saved)).toBe(false);
  });

  it("is clean again when an edit is undone", () => {
    const theme = defaultTheme("images/bg.png");
    const saved = themeJson(theme);
    const moved = moveElement(theme, "menu", 10, 0, SIZE);
    expect(isDirty(moved, saved)).toBe(true);
    expect(isDirty(moveElement(moved, "menu", -10, 0, SIZE), saved)).toBe(false);
  });

  it("counts files and fonts added to the theme", () => {
    const theme = defaultTheme("images/bg.png");
    const saved = themeJson(theme);
    theme.icons.windows = "images/win.png";
    expect(isDirty(theme, saved)).toBe(true);
  });

  it("is what Save writes: indented JSON ending in a newline", () => {
    const theme = defaultTheme("background.png");
    expect(JSON.parse(themeJson(theme))).toEqual(theme);
    expect(themeJson(theme)).toMatch(/^\{\n  "version": 1,[\s\S]*\}\n$/);
  });
});

describe("uniqueFamily", () => {
  it("keeps a new name and numbers a taken one", () => {
    const theme = defaultTheme("bg.png");
    expect(uniqueFamily(theme, "Inter")).toBe("Inter");
    expect(uniqueFamily(theme, "DejaVu Sans")).toBe("DejaVu Sans 2");
    theme.fonts.push({ file: "fonts/b.ttf", family: "DejaVu Sans 2" });
    expect(uniqueFamily(theme, "DejaVu Sans")).toBe("DejaVu Sans 3");
    expect(uniqueFamily(theme, "  ")).toBe("Font");
  });
});

describe("folderName", () => {
  it("is the last part of a folder path", () => {
    expect(folderName("C:\\Users\\me\\themes\\Dark")).toBe("Dark");
    expect(folderName("C:\\Users\\me\\themes\\Dark\\")).toBe("Dark");
    expect(folderName("/home/me/Light")).toBe("Light");
    expect(folderName("C:\\")).toBe("C:\\");
  });
});

describe("problemLines", () => {
  it("names the field, then says what is wrong", () => {
    expect(
      problemLines([
        { path: "menu.highlight.opacity", message: "must be a number from 0 to 100, not 500" },
        { path: "", message: "theme.json is not valid JSON: the file ends too early" },
      ]),
    ).toEqual(["menu.highlight.opacity: must be a number from 0 to 100, not 500", "theme.json is not valid JSON: the file ends too early"]);
  });
});

describe("menu items", () => {
  const SIZE_PLACE: Size = [1600, 900];
  /** Cases the Rust side checks against layout.rs (tests/fixtures/placements.json). */
  function cases() {
    const out: { theme: Theme; size: Size; count: number; selected: number; placed: ReturnType<typeof placeItems> }[] = [];
    for (const layout of ["list", "row", "grid"] as const) {
      for (const [count, selected] of [[4, 0], [14, 7], [14, 13], [3, 99]]) {
        const theme = defaultTheme("bg.png");
        theme.menu.layout = layout;
        theme.menu.columns = 3;
        theme.menu.item_height = layout === "list" ? 48 : 150;
        theme.menu.spacing = 12;
        if (count > 4) theme.menu.panel = { color: "#000000", opacity: 50, radius: 4, padding: 10 };
        out.push({ theme, size: SIZE_PLACE, count, selected, placed: placeItems(theme, SIZE_PLACE, count, selected) });
      }
    }
    return out;
  }

  it("places items as layout.rs does (checked by the Rust tests)", () => {
    expectFixture("placements.json", JSON.stringify(cases(), null, 1) + "\n");
  });

  it("lists items from the top and scrolls to the selected one", () => {
    const t = defaultTheme("bg.png");
    // Menu 640x360 at (480, 315): 48 px items 8 apart, 6 fit (6 * 56 - 8 = 328).
    const p = placeItems(t, SIZE_PLACE, 10, 8);
    expect(p.rects.length).toBe(6);
    expect(p.first).toBe(3);
    expect(p.rects[0]).toEqual({ x: 480, y: 315, w: 640, h: 48 });
    expect(entryAt(t, SIZE_PLACE, 10, 8, 500, 315 + 56 + 5)).toBe(4);
    expect(entryAt(t, SIZE_PLACE, 10, 8, 500, 315 + 50)).toBeNull();
    expect(entryAt(t, SIZE_PLACE, 10, 8, 10, 10)).toBeNull();
    expect(placeItems(t, SIZE_PLACE, 0, 0).rects).toEqual([]);
  });

  it("moves the selection as the boot screen's arrow keys do", () => {
    const t = defaultTheme("bg.png");
    expect(moveSelection(t, SIZE_PLACE, 4, 0, "ArrowDown")).toBe(1);
    expect(moveSelection(t, SIZE_PLACE, 4, 0, "ArrowUp")).toBe(0);
    expect(moveSelection(t, SIZE_PLACE, 4, 3, "ArrowRight")).toBe(3);
    t.menu.layout = "grid";
    t.menu.columns = 3;
    t.menu.item_height = 100;
    expect(moveSelection(t, SIZE_PLACE, 8, 1, "ArrowDown")).toBe(4);
    expect(moveSelection(t, SIZE_PLACE, 8, 4, "ArrowUp")).toBe(1);
    expect(moveSelection(t, SIZE_PLACE, 8, 6, "ArrowDown")).toBe(6);
    expect(moveSelection(t, SIZE_PLACE, 8, 4, "ArrowLeft")).toBe(3);
    expect(moveSelection(t, SIZE_PLACE, 0, 0, "ArrowDown")).toBe(0);
  });

  it("moves a grid row by the columns that fit, as nova-boot does", () => {
    const t = defaultTheme("bg.png");
    t.menu.layout = "grid";
    t.menu.columns = 4;
    t.menu.item_height = 100;
    // Two items of 100 + spacing 8 fit in 208 px: rows of 2, not 4.
    t.menu.rect.w = { pct: 0, px: 208 };
    expect(placeItems(t, SIZE_PLACE, 8, 0).cols).toBe(2);
    expect(moveSelection(t, SIZE_PLACE, 8, 1, "ArrowDown")).toBe(3);
    expect(moveSelection(t, SIZE_PLACE, 8, 3, "ArrowUp")).toBe(1);
    expect(moveSelection(t, SIZE_PLACE, 8, 1, "ArrowRight")).toBe(2);
    expect(moveSelection(t, SIZE_PLACE, 8, 2, "ArrowLeft")).toBe(1);
    // Row and list layouts: Up/Down and Left/Right all move by one.
    t.menu.layout = "row";
    expect(moveSelection(t, SIZE_PLACE, 8, 1, "ArrowDown")).toBe(2);
    expect(moveSelection(t, SIZE_PLACE, 8, 1, "ArrowLeft")).toBe(0);
  });
});
