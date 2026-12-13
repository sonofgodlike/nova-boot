# Glass, buttons, mouse and sharper video — Implementation Plan

> Executed as four parallel workstreams (one subagent each, own git worktree), merged by the
> controller into branch `glass-buttons-mouse`.

**Goal:** the features in the spec.
**Spec:** `docs/superpowers/specs/2026-12-12-glass-buttons-mouse-design.md`
**Tech:** Rust no_std UEFI (`x86_64-unknown-uefi`, soft-float), nova-render shared by boot and
app (wasm-free: the app calls `nova-render-cli`/Tauri commands), Tauri 2 + TypeScript + Vitest.

## Global Constraints
- No unwrap/expect/panic paths and no unbounded allocation from theme, boot.conf, video or
  firmware data in code that runs at boot. Every failure falls back (theme → text menu).
- All new theme fields optional; old themes parse and render byte-for-byte the same
  (existing scene tests must pass unchanged).
- App UI black/white/greys only.
- Commit attribution line: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Tests: `cargo test` in `bootloader/` (host), `cargo build -p nova-boot --target
  x86_64-unknown-uefi --release`, and in `theme-builder/`: `npx.cmd tsc --noEmit`,
  `npx.cmd vitest run`.

## Shared interfaces (commit "skeleton", already on the branch)
- `theme.rs`: `Glass`, `Box_.glass: Option<Glass>`, `Button`, `ButtonAction`, `Label`,
  `Pointer`, `PointerStyle`, `Theme.{buttons, labels, pointer}`, `MAX_BLUR`, `MAX_BUTTONS`,
  `MAX_LABELS`.
- `motion.rs`: `HighlightStyle::{Glow, Pill, Pop, Shine, Bounce}` (drawn as Fill for now).
- `scene.rs`: `MenuView.{focus: Focus, hover: Option<Hit>, pointer: Option<(i32,i32)>}`,
  `enum Focus { Menu, Button(usize) }`, `enum Hit { Entry(usize), Button(usize) }`.
- `par.rs`: `trait Parallel { fn workers(&self)->usize; fn run(&self, jobs, &(dyn Fn(usize)+Sync)) }`, `Serial`.
- `widgets.rs`: `button_rects(theme,w,h) -> Vec<PxRect>`, `button_at(theme,w,h,x,y) -> Option<usize>` (stub).
- `model.ts`: matching TS types.

## Task A — Video at native size / 4K, multi-core
Files: `video.rs`, `assets.rs` (video paths only), new `nova-boot/src/mp.rs`,
`nova-boot/src/arena.rs` (global allocator), `par.rs` users, `theme-builder/src/video.ts`,
video quality control in the app.
- `MAX_VIDEO_W/H` → 3840x2160. NVID v2: magic `NVI2`, header adds `strips: u32` (1-8); each
  frame is `strips` JPEGs (u32 len each, len 0 = same as previous frame's strip). v1 still loads.
- Decode the strips of a frame with `Parallel::run`; scale with `Parallel::run` by row bands.
- nova-boot: `MpParallel` over `EFI_MP_SERVICES_PROTOCOL` (StartupAllAPs, blocking) with a
  `#[global_allocator]` that serves APs from per-AP arenas reserved on the BSP (reset after
  each `run`); AP detection by local APIC id. Any failure → `Serial`.
- App: "Video quality" 1080p (default) / 1440p / 4K; steps start at that size; strips 1 for
  ≤1080p else 4; still ≤ 240 MB.
- Tests: v1/v2 parse, strip reassembly equals single-JPEG decode (host), bad strip counts and
  truncated data are errors not panics; vitest for `pack()` v2 layout.

## Task B — Glass and selection animations, presets
Files: new `nova-render/src/glass.rs`, `scene.rs` (draw_panel / draw_highlight), `anim.rs`,
`canvas.rs` (blur helpers), app `editor.ts` controls, `presets.ts`.
- `draw_glass(out, rect, radius, &Box_, &Glass, a)`: 3-pass box blur of `out` under the rounded
  rect (half resolution, then upscaled), tint, top shine gradient over the top third, 1 px
  border. Panel glass over a still background is baked in `Frame::new`.
- Highlight styles Glow, Pill, Pop, Shine, Bounce as the spec says.
- Presets: Glass, Midnight, Neon, Paper, Retro (presets.ts), all editable afterwards.
- App: Glass section (blur, tint, tint opacity, shine, border, border opacity) for panel and
  highlight; new styles in the highlight style list.
- Tests: glass with blur 0 and tint 0 equals plain fill; blur keeps a flat colour flat; each new
  style renders differently from Fill at mid-animation and equals the settled image at the end.

## Task C — Mouse
Files: new `nova-boot/src/pointer.rs`, new `nova-render/src/cursor.rs`, `nova-boot/src/main.rs`
and `themed.rs` (input), `scene.rs` (hover + draw pointer last), `layout.rs` (`entry_rects`),
app pointer controls.
- Open all Simple Pointer and Absolute Pointer handles; poll each frame; relative motion scaled
  by resolution; clamp to screen. Hide after 3 s still. `theme.pointer.enabled=false` → ignored.
- `scene::hit_test(theme, w, h, count, x, y) -> Option<Hit>` using entry rects and
  `widgets::button_at`.
- Hover moves selection (entries) / focus (buttons); left click on entry runs it, on button
  presses it via `actions::press` (Task D) — call through `themed::Screen::press_button(i)` which
  Task C adds as a stub returning nothing.
- Pointer drawn last: arrow / dot / ring in `pointer.color` at `pointer.size`, or the image.
- Tests: hit_test for list/row/grid and buttons; pointer drawing in each style.

## Task D — Buttons, labels, themes on the drive
Files: `widgets.rs`, `scene.rs` (draw labels after title, buttons after menu), new
`nova-boot/src/actions.rs`, `main.rs` (Tab focus, Enter on button), `themed.rs` (load from
`themes\<name>\`), app buttons & labels panel, theme pack export.
- Draw buttons/labels (image left of text, box with optional glass via Task B's `draw_glass`
  — until merged, plain box) with focus look when `view.focus`/`view.hover` names it.
- Actions: poweroff/restart (runtime reset), firmware (existing `reboot_to_firmware`), boot by
  title, theme next/list. Theme list = small overlay list drawn by nova-render
  (`widgets::draw_theme_list`). Chosen name saved in `NovaTheme` variable; start-up loads it.
- Validation: ≤16 buttons/labels, file names checked, sizes in range, boot title non-empty.
- App: add/remove/move buttons and labels, pick action, image or text; "Export to drive" also
  writes extra themes into `themes\<name>\`.
- Tests: validation, rects, focus cycling (Tab order), action mapping, theme folder listing.

## Merge order
A, B, C, D merged in that order by the controller; conflicts in `scene.rs`, `main.rs`,
`themed.rs`, `app.ts`, `editor.ts` resolved by hand; full test suite + UEFI build + QEMU boot of
the USB image after the merge.
