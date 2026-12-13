# Glass look, buttons, mouse and sharper video — design

Approved by the user on 2026-12-12 (played back in chat, answered "sounds good").

## Why
The user boots Nova from a USB stick with a Minecraft video theme and likes it. They want it to
feel like an Apple "glass" UI, to be fully customisable (their own buttons and labels), to work
with a mouse, and to have sharper (up to 4K) live video backgrounds.

## Goals
1. **Buttons** placed anywhere (percent + pixel position like other elements), showing an image,
   text, or both, each with its own colours, radius, and optional glass. Actions: `poweroff`,
   `restart`, `firmware`, `boot` (an entry by index or title), `theme` (next theme, or open the
   theme list). Keyboard: Tab / Shift+Tab move focus menu → buttons → menu; Enter presses.
2. **Labels**: text and/or image anywhere, not clickable. Text may contain `{time}`.
3. **Themes on the drive**: `\EFI\nova-boot\themes\<name>\theme.json` (plus the existing single
   `theme\` folder, which is the default). The chosen theme name is kept in a UEFI variable
   `NovaTheme` (Nova vendor GUID, non-volatile, boot-service + runtime access) and read at start.
   A missing or broken chosen theme falls back to `theme\`, then the text menu.
4. **Glass** as individual settings any theme can use on the panel, highlight and buttons:
   blur radius (0 = off), tint colour + tint opacity, top shine strength, border colour +
   opacity, corner radius from the existing box. A preset named **Glass** uses them; a few more
   presets in other styles are added. Glass is never forced on.
5. **Selection animations** added to the existing ones: `glow`, `pill` (highlight slides as a
   pill and stretches during the move), `pop` (selected item scales up briefly), `shine` (a light
   sweep crosses the selected item), `bounce` (highlight overshoots then settles).
6. **Mouse**: UEFI Simple Pointer and Absolute Pointer protocols. A pointer drawn by Nova (style:
   arrow / dot / ring, colour, size, or an image). Hover highlights entries and buttons; click
   selects + starts an entry or presses a button. Mouse can be turned off in the theme
   (`pointer.enabled`), and it hides after 3 s without movement. No pointer device → nothing
   changes.
7. **Video**: the app converts at the screen's size (1080p default, choice up to 4K /
   3840x2160). Frames may be split into horizontal strips (NVID version 2) so several cores
   decode at once. Drawing (video decode, scaling, blur) uses all CPU cores through UEFI MP
   Services when available; with none it runs on one core exactly as today.

## Non-goals
- No GPU driver; no audio; no arbitrary scripts in buttons (actions are a fixed list).
- Files are still loaded whole into RAM; video stays ≤ 256 MB.

## Constraints (unchanged, binding)
- On UEFI a panic or failed allocation stops every boot: no unwrap/expect, no unbounded
  allocation from theme/config/firmware data; every failure falls back (theme → text menu).
- Old themes keep loading: every new field is `#[serde(default)]` / optional.
- App UI stays black, white and greys; theme colours are free.
- Application processors (APs) must never call boot services or the UEFI pool allocator.

## Approaches considered
- **Multi-core**: (a) MP Services with per-core arenas for allocation [chosen: real speed-up,
  falls back to one core]; (b) stay single core and lower resolution [rejected: user asked for
  4K]; (c) write a GPU driver [rejected: far too large, hardware specific].
- **Buttons**: (a) fixed action list [chosen: safe at boot]; (b) user scripts [rejected:
  unsafe, unbounded].
- **Glass blur**: (a) box blur of the background under the shape, three passes, at half
  resolution and cached while the background is still [chosen]; (b) true gaussian [too slow].

## Builder's calls (made by Claude, not the user)
- Tab focus order and the 3 s pointer hide.
- `NovaTheme` variable name; `themes\<name>\` layout.
- Strip count is chosen by the app: 1 for ≤ 1080p, 4 for larger.
- Preset names: Glass, Midnight, Neon, Paper, Retro.
