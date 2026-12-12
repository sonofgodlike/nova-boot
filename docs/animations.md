# Animations and live backgrounds

Asked for on 2026-12-12: smooth, Apple-like animations, live backgrounds, and everything configurable.

## Decisions
- All settings live in `theme.json` (`animation`, `background.effect`, `menu.highlight_style`,
  `menu.columns`, layout `grid`, `{time}` in texts). Types: `bootloader/nova-render/src/motion.rs`.
  Every default means "off", so older themes look as before.
- One renderer for preview and boot: a frame is a pure function of (theme, assets, view, `anim::Pose`).
- Live backgrounds: four procedural effects (gradient, starfield, matrix, snow) and animated PNG.
  The app converts GIFs to animated PNG when they are added.
- Integer / fixed-point drawing only: the UEFI target has no SIMD. No new float work per frame.
- The bootloader targets 30 frames a second, times by the CPU time-stamp counter (not frame count),
  composes in RAM and copies only rows that changed. Keys interrupt any animation.
- Animated image frames are capped at 192 MB decoded; past that, frames are dropped evenly
  (delays add up), and if it still cannot fit the first frame is shown still.
- Mouse support is not part of this.
