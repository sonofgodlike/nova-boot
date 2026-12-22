<div align="center">

# Nova Boot

**A boot menu that moves.**<br>
A UEFI bootloader written in Rust, with animated themes, live video backgrounds, frosted glass,
mouse support, and a desktop app to design it all without writing code.

![Rust](https://img.shields.io/badge/written%20in-Rust-b7410e?style=flat-square)
![UEFI](https://img.shields.io/badge/firmware-UEFI%20x86__64-444?style=flat-square)
![Theme builder](https://img.shields.io/badge/theme%20builder-Windows-0078d4?style=flat-square)
![Status](https://img.shields.io/badge/status-early%20release-orange?style=flat-square)

<img src="docs/images/hero.png" alt="Nova Boot menu with a frosted glass panel over a moving aurora" width="860">

</div>

## Why

Most boot menus are a still picture with a list on top. Nova Boot is the other thing: the
background plays, the highlight glides, the menu fades in, and you can click it with a mouse.
Everything is a theme file you can change, share and swap, and the preview in the theme builder
is drawn by the same code that draws your real boot screen.

<img src="docs/images/grub-vs-nova.png" alt="A plain GRUB menu next to a Nova Boot theme" width="860">

## Features

**Look**
- **Live backgrounds.** Looping video up to 4K at about 60 fps (30 seconds, 240 MB), animated PNG or
  GIF, or built-in effects: drifting gradient, starfield, falling characters, snow.
- **Frosted glass.** Blur what is behind a panel, button or highlight, with a tint, a soft shine
  along the top edge and a thin light border. Every part is a setting; the **Glass** preset puts
  it together.
- **Your fonts, your icons, your layout.** List, row or grid menus placed anywhere on screen.
- **Presets** to start from: Clean, Terminal, Starfield, Aurora, Snow, Glass, Midnight, Neon,
  Paper, Retro, Still.

**Motion**
- Entrance and exit animations, a highlight that glides between entries, a selected icon that
  grows, a slow "breathe" while you wait.
- **Nine selection styles:** fill, outline, underline, bar, glow, pill, pop, shine and bounce.

<img src="docs/images/highlight-styles.png" alt="The nine selection styles" width="720">

**Control**
- **Mouse.** A pointer you can restyle, hover highlights, click to start an entry or press a
  button. The keyboard works as ever, and the mouse can be turned off in the theme.
- **Your own buttons and labels.** Put a Power off button in a corner. A button can power off,
  restart, open the firmware settings, start a menu entry, or switch theme. Labels show text
  or pictures anywhere (with a live `{time}` clock).
- **Several themes on one drive.** Switch between them from the boot screen; Nova remembers
  your choice.

<img src="docs/images/buttons.png" alt="A neon theme with custom buttons and labels" width="720">

**Safe**
- If anything about a theme is wrong, you get a plain text menu instead of a black screen.
- Hold any key while the PC starts to skip the theme entirely.
- Starts Linux kernels directly, EFI programs, Windows, and GRUB, so you can keep what you have.
- Written in Rust, and built to fall back to the text menu rather than fail: a broken theme, a
  missing file or lost graphics never stops you from booting.

## The theme builder

A Windows app for designing themes by dragging things around. It never touches your disks;
it exports a folder you copy yourself.

<img src="docs/images/editor.png" alt="The Nova Boot Theme Builder" width="860">

- Drag the menu, title and buttons where you want them; change colours, fonts and animations
  in the side panel, and watch the preview play exactly as the boot screen will.
- Drop in a picture or a video; the app converts the video for the bootloader.
- Add buttons and labels, pick what they do, turn on glass, pick a selection style.

## Get started

> **Nova Boot is an early release.** The menu, themes and video backgrounds have run on one
> real PC and in a virtual machine. The mouse, buttons and glass look are newer and so far
> tested in a virtual machine only. Try it from a USB stick first and keep your current boot entry.

1. **Download** the latest files from the
   [Releases page](https://github.com/sonofgodlike/nova-boot/releases/latest):
   - `nova-boot-esp.zip`: the bootloader and a sample theme, ready to copy
   - `nova-boot-theme-builder-windows-x64.zip`: the theme builder
2. **Try it from a USB stick.** Format a stick as FAT32 (this erases it), unzip `nova-boot-esp.zip`
   onto it, restart, open your PC's boot menu (often F8, F11 or F12) and pick the `UEFI:` entry for
   the stick. Nova Boot shows your boot entries.
3. **Make it yours.** Open the theme builder, start from a preset, change what you like and press
   **Export**. Copy the exported folder over `\EFI\nova-boot\theme\` on the stick.

Nova Boot is **not signed, so Secure Boot must be off.** Nothing here changes your disks or your
firmware until you choose to install it.

### Install it for real

Once you have seen it work from the stick, copy the same files to your EFI system partition and
add a boot entry for `\EFI\nova-boot\nova-boot.efi`: in your firmware's boot settings, or on Linux:

```bash
# check the disk and partition numbers first: lsblk, then efibootmgr -v
sudo efibootmgr --create --disk /dev/nvme0n1 --part 1 --label "Nova Boot" \
     --loader '\EFI\nova-boot\nova-boot.efi'
```

Keep your old entry until you have seen Nova Boot work. The full list of files, `boot.conf`
(your menu entries) and every theme setting is in [`bootloader/README.md`](bootloader/README.md).

## A taste of a theme

Themes are plain JSON. A glass Power off button in the corner is this:

```json
"buttons": [{
  "rect": { "x": {"pct": 100, "px": -190}, "y": {"pct": 0, "px": 24},
            "w": {"pct": 0, "px": 160},  "h": {"pct": 0, "px": 44} },
  "text": "Power off", "font": "DejaVu", "size": 18, "color": "#ffffff",
  "box": { "color": "#ffffff", "opacity": 12, "radius": 22, "padding": 0,
           "glass": { "blur": 16, "tint": "#ffffff", "tint_opacity": 8, "shine": 40,
                      "border": "#ffffff", "border_opacity": 35 } },
  "focus_color": "#000000",
  "focus_box": { "color": "#ffffff", "opacity": 85, "radius": 22, "padding": 0 },
  "action": { "kind": "poweroff" }
}]
```

You do not have to write any of it: the theme builder does. Two complete example themes are
in [`samples/`](samples/).

## What is in this repository

| Folder | What it is |
|---|---|
| [`bootloader/`](bootloader/) | The bootloader and the renderer it shares with the app. [Reference and install guide](bootloader/README.md) |
| [`theme-builder/`](theme-builder/) | The Tauri desktop app. [Guide](theme-builder/README.md) |
| [`samples/`](samples/) | Example themes to copy and change |
| [`docs/`](docs/) | Notes on the animations and design documents |

## Build it yourself

You need [Rust](https://rustup.rs) (the `x86_64-unknown-uefi` target is picked up automatically)
and, for the app, Node.js.

```powershell
cd bootloader
cargo test                                                        # tests that run on the PC
cargo build -p nova-boot --release --target x86_64-unknown-uefi   # the bootloader

cd ..\theme-builder
npm.cmd ci
npm.cmd run tauri build -- --no-bundle                            # the app
```

`bootloader\tests\vm-tests.ps1` boots everything in QEMU, so you can try changes without
rebooting your PC.

## Status and honest limits

- **Early release (0.1).** Expect rough edges; please report them.
- **Secure Boot must be off.** Nova Boot is not signed.
- **x86-64 UEFI only.** No BIOS (legacy) boot and no ARM.
- **Drawing is done by the CPU.** There is no graphics driver at boot, so very large videos
  can play below 60 fps on slow PCs. Nova Boot spreads the work over your other CPU cores when
  the firmware allows it, and falls back to one core when it does not.
- **A video is read into memory whole**, so there is a 240 MB limit and a 30-second length.
- The theme builder is a Windows app for now.

## Credits

The built-in font is [DejaVu Sans](https://dejavu-fonts.github.io/) (its licence is included
with every theme that uses it). Nova Boot is built on [uefi-rs](https://github.com/rust-osdev/uefi-rs),
[zune-jpeg](https://github.com/etemesi254/zune-image), [ab_glyph](https://github.com/alexheretic/ab-glyph),
[Tauri](https://tauri.app) and many other open source crates.

## License

Nova Boot is open source under the [MIT License](LICENSE). Use it, change it, share it, and sell themes
made with it. The DejaVu Sans font keeps its own licence.
