import { describe, expect, it } from "vitest";
import { defaultTheme } from "../src/model";
import { usesClock } from "../src/motion";
import {
  ACTION_CHOICES,
  actionChoice,
  actionFor,
  defaultButton,
  defaultLabel,
  editList,
  extraThemePath,
  themeFolderName,
  WIDGET_LIMITS,
  widgetsUseClock,
} from "../src/widgets";

describe("buttons and labels", () => {
  it("makes new ones in the theme's menu font, stacked below the others", () => {
    const t = defaultTheme("bg.png");
    const b = defaultButton(t);
    expect(b.action).toEqual({ kind: "poweroff" });
    expect([b.text, b.font, b.image]).toEqual(["Power off", t.menu.font, null]);
    t.buttons = [b];
    const b2 = defaultButton(t, { kind: "theme", next: false });
    expect(b2.text).toBe("Theme list");
    expect(b2.rect.y.px).toBeGreaterThan(b.rect.y.px);
    const l = defaultLabel(t);
    expect([l.text, l.box, l.align]).toEqual(["{time}", null, "left"]);
  });

  it("adds, removes and moves, never past the limit", () => {
    const t = defaultTheme("bg.png");
    let list = editList(t.buttons, { add: defaultButton(t) }, WIDGET_LIMITS.maxButtons);
    list = editList(list, { add: defaultButton(t, { kind: "restart" }) }, WIDGET_LIMITS.maxButtons);
    expect(list.map((b) => b.action.kind)).toEqual(["poweroff", "restart"]);
    const moved = editList(list, { move: [1, 0] }, WIDGET_LIMITS.maxButtons);
    expect(moved.map((b) => b.action.kind)).toEqual(["restart", "poweroff"]);
    expect(list.map((b) => b.action.kind)).toEqual(["poweroff", "restart"]);
    expect(editList(list, { remove: 0 }, 16).map((b) => b.action.kind)).toEqual(["restart"]);
    expect(editList(list, { remove: 5 }, 16)).toEqual(list);
    expect(editList(list, { move: [0, 9] }, 16)).toEqual(list);
    let full = list;
    for (let i = 0; i < 30; i++) full = editList(full, { add: defaultButton(t) }, WIDGET_LIMITS.maxButtons);
    expect(full.length).toBe(16);
    // The added item is a copy.
    const add = defaultLabel(t);
    const labels = editList(undefined, { add }, WIDGET_LIMITS.maxLabels);
    add.text = "changed";
    expect(labels[0].text).toBe("{time}");
  });

  it("maps the action picker both ways", () => {
    for (const c of ACTION_CHOICES) expect(actionChoice(actionFor(c, "Windows"))).toBe(c);
    expect(actionFor("boot", "Windows")).toEqual({ kind: "boot", title: "Windows" });
    expect(actionFor("theme-next", "")).toEqual({ kind: "theme", next: true });
    expect(actionFor("theme-list", "")).toEqual({ kind: "theme", next: false });
    expect(actionFor("firmware", "x")).toEqual({ kind: "firmware" });
  });

  it("counts {time} in buttons and labels for the preview clock", () => {
    const t = defaultTheme("bg.png");
    t.title!.text = "Hello";
    expect(usesClock(t)).toBe(false);
    t.labels = [defaultLabel(t)];
    expect(widgetsUseClock(t)).toBe(true);
    expect(usesClock(t)).toBe(true);
  });
});

describe("export as an extra theme", () => {
  it("names the folder like the bootloader lists it", () => {
    expect(themeFolderName("Minecraft")).toBe("Minecraft");
    expect(themeFolderName("  My: theme?. ")).toBe("My- theme-");
    expect(themeFolderName("a/b\\c")).toBe("a-b-c");
    expect(themeFolderName("x".repeat(80))).toBe("x".repeat(64));
    expect(themeFolderName("😀 smile")).toBe("- smile");
    expect(themeFolderName("中文")).toBe("中文");
    expect(themeFolderName("")).toBeNull();
    expect(themeFolderName(" ... ")).toBeNull();
    expect(themeFolderName("CON")).toBeNull();
    expect(themeFolderName("com1.theme")).toBeNull();
    expect(themeFolderName("console")).toBe("console");
  });

  it("puts it in EFI\\nova-boot\\themes\\<name> wherever the user points", () => {
    expect(extraThemePath("E:\\", "Space")).toBe("E:\\EFI\\nova-boot\\themes\\Space");
    expect(extraThemePath("E:", "Space")).toBe("E:\\EFI\\nova-boot\\themes\\Space");
    expect(extraThemePath("E:\\EFI\\nova-boot", "Space")).toBe("E:\\EFI\\nova-boot\\themes\\Space");
    expect(extraThemePath("E:\\EFI\\Nova-Boot\\", "Space")).toBe("E:\\EFI\\Nova-Boot\\themes\\Space");
    expect(extraThemePath("E:\\EFI\\nova-boot\\themes", "Space")).toBe("E:\\EFI\\nova-boot\\themes\\Space");
    expect(extraThemePath("/media/usb", "Space")).toBe("/media/usb/EFI/nova-boot/themes/Space");
  });
});

describe("opening a theme with buttons and labels", () => {
  it("fills in the optional fields theme.rs defaults", async () => {
    const { withDefaults } = await import("../src/model");
    const t = defaultTheme("bg.png");
    const b = defaultButton(t) as Partial<ReturnType<typeof defaultButton>>;
    delete b.image;
    delete b.text;
    const l = defaultLabel(t) as Partial<ReturnType<typeof defaultLabel>>;
    delete l.box;
    t.buttons = [b as ReturnType<typeof defaultButton>];
    t.labels = [l as ReturnType<typeof defaultLabel>];
    const w = withDefaults(t);
    expect([w.buttons![0].image, w.buttons![0].text, w.labels![0].box]).toEqual([null, null, null]);
    // A theme without any keeps them absent, so old themes save as they were.
    expect("buttons" in withDefaults(defaultTheme("bg.png"))).toBe(false);
  });
});
