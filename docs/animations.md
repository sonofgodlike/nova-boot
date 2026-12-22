# Animations, live backgrounds and how they are drawn

Design notes. Every setting, with its range and default, is in the tables of
[`bootloader/README.md`](../bootloader/README.md#themejson-reference); this page only records the
decisions behind them. The code is in `bootloader/nova-render/src/` (`motion.rs` has the settings,
`anim.rs` the timeline, `scene.rs` the drawing, `video.rs` and `glass.rs` the rest).

## Decisions

- All settings live in `theme.json`: `animation`, `background.effect`, `menu.highlight_style`,
  `menu.columns`, layout `grid`, glass, buttons, labels, the pointer and `{time}` in texts.
  Every default means "off", so older themes look as before.
- One renderer for preview and boot: a frame is a pure function of (theme, assets, view,
  `anim::Pose`). The theme builder's preview and the bootloader run the same code.
- Live backgrounds: four procedural effects (gradient, starfield, matrix, snow), animated PNG and
  video. The theme builder converts GIFs to animated PNG and videos to the `.nvid` format when they
  are added.
- Per-pixel drawing is integer / fixed-point: the UEFI target has no SIMD, so floating point is
  done in software. No new float work per frame.
- The bootloader draws at most 60 frames a second, only while something moves. It times by the CPU
  time-stamp counter (not by counting frames), composes in RAM and copies only the rows that
  changed. A slow frame is followed by the next one at once; nothing is slowed down. Keys
  interrupt any animation and are read before every frame.
- Animated PNG frames are capped at 192 MB decoded and 1024 frames; past that, frames are dropped
  evenly (delays add up), and if it still cannot fit the first frame is shown still. Fewer frames
  are kept when the PC's free memory cannot hold them with 160 MB to spare for the rest of the
  boot screen; decoding stops after 256 Mi pixels of frames (the rest of the animation is left
  out), so a small, highly compressed file cannot make every boot slow.
- Video is stored as one JPEG per frame (`NVID`; `NVI2` above 1080 rows, cut into 4 horizontal
  strips). The whole file is read into RAM once and only the frame on screen is decoded, so memory
  is the file plus one frame. Strips of a frame are decoded on several cores through UEFI MP
  Services, and the dimmed frame is scaled to the screen in bands, also on several cores. With
  fewer than 3 enabled processors, or when something goes wrong, everything runs on one core.
- Glass (blur, tint, shine, border) works on the panel, the highlight and buttons. The blur runs
  on a plane shrunk by 2 or 4 and the corner tables and masks are kept between frames.
- Left/Right move by one entry in every layout; in a grid Up/Down move by one row of the columns
  actually laid out (fewer than `menu.columns` in a narrow menu). The text menu moves by one.
- Mouse: hovering only highlights; the selection, countdown and keyboard focus are left alone. A
  left click starts an entry or presses a button. The pointer stays hidden until it has really
  moved, so a bump or a tablet's first report does nothing. The theme can turn the mouse off.
