# Nova Boot

A UEFI bootloader written in Rust. It shows a menu and starts EFI programs and Linux kernels.
If something fails to start, you get back to the menu.

## Build

Run these in `bootloader\`:

```powershell
cargo test                                                        # tests that run on the PC
cargo build -p nova-boot --release --target x86_64-unknown-uefi   # the file to install
```

The result is `target\x86_64-unknown-uefi\release\nova-boot.efi`. Debug builds are slower to draw.
Nova Boot is not signed, so Secure Boot must be off.

## Where files go

On the EFI partition:

```
\EFI\nova-boot\nova-boot.efi     the bootloader
\EFI\nova-boot\boot.conf         menu settings (optional)
\EFI\nova-boot\theme\            theme folder (optional)
```

Add a boot entry for `\EFI\nova-boot\nova-boot.efi` in your firmware (or with a tool such as
`efibootmgr`). Keep your old boot entry until you have seen Nova Boot work.

`boot.conf` is plain text (UTF-8, or Notepad's "Unicode"):

```
timeout = 5            # seconds; -1 waits forever, 0 starts the default at once
default = CachyOS      # a title or a number (1 = first)

[entry]
title   = CachyOS
kind    = linux
kernel  = \EFI\nova-boot\kernels\vmlinuz-linux-cachyos
initrd  = \EFI\nova-boot\kernels\initramfs-linux-cachyos.img
options = root=UUID=xxxx rw quiet
icon    = cachyos

[entry]
title = Shell
kind  = efi
path  = \EFI\tools\shell.efi
```

An `initrd` file must be on the same partition as its kernel. Nova Boot adds these entries itself:
`Windows Boot Manager` (if Windows is found), `Boot GRUB` (icon class `grub`, if CachyOS's loader
is found), `Firmware settings` and `Reboot`. The last two never start from the countdown.

In the menu: Up, Down, Home, End choose, Enter starts, any key stops the countdown.

## Theme folder

Copy the whole folder the theme builder exports to `\EFI\nova-boot\theme\`, so that
`\EFI\nova-boot\theme\theme.json` exists, with every image and font it names. Limits:
`theme.json` 1 MB, each image or font 20 MB.

If the theme cannot be used, you get the plain text menu with a line `Theme not used: <why>`.
A missing icon or background does not stop the theme. While a theme is shown, problems are
only written to the serial port, not the screen.

### More themes, buttons and labels

More themes go in `\EFI\nova-boot\themes\<name>\theme.json` (at most 32 are listed; a name is at
most 64 characters). A theme's buttons (`"buttons"`, at most 16) can power off, restart, open
the firmware settings, start a menu entry by title, switch to the next theme or open the theme
list; labels (`"labels"`, at most 16) show text (with `{time}`) and/or a picture anywhere. On
the boot screen Tab and Shift+Tab move between the menu and the buttons, Enter presses one,
Escape goes back to the menu; in the theme list Up/Down choose and Enter switches, Escape closes.

The chosen theme's name is kept in the UEFI variable `NovaTheme` (vendor GUID
`6e6f7661-626f-6f74-8e3a-5c1d7a4b2f90`, non-volatile, UTF-8; absent means `theme\`) and used at
the next start. A chosen theme that is missing or broken falls back to `theme\` (with a notice at
the bottom of the screen), then to the text menu.

## Animations and live backgrounds in theme.json

Every setting is optional; leaving it out keeps the default, and the defaults are "off", so a
theme without them looks still. Times are in milliseconds. An easing is one of `linear`, `ease`,
`ease-in`, `ease-out`, `ease-in-out`, `ease-in-cubic`, `ease-out-cubic`, `ease-out-quint`,
`ease-out-back` (overshoots a little), or `"cubic-bezier(x1,y1,x2,y2)"` with x from 0 to 1 and y
from -2 to 3.

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `animation.speed` | 25-400 | 100 | Percent; 200 plays every animation, the effect and an animated background twice as fast |
| `animation.entrance.style` | `none`, `fade`, `rise`, `slide` | `none` | How the menu appears: fade in, fade in moving up, fade in moving right |
| `animation.entrance.duration_ms` | 0-10000 | 320 | Length for one item |
| `animation.entrance.stagger_ms` | 0-1000 | 45 | Delay between one item starting and the next |
| `animation.entrance.distance` | 0-1000 | 24 | Pixels moved by `rise` and `slide` |
| `animation.entrance.easing` | easing | `ease-out-cubic` | |
| `animation.highlight.duration_ms` | 0-10000 | 0 | Highlight glides to the new item; 0 jumps |
| `animation.highlight.easing` | easing | `ease-out-cubic` | |
| `animation.selected.icon_scale` | 100-200 | 100 | Percent the selected item's icon grows to |
| `animation.selected.duration_ms` | 0-10000 | 160 | How long the icon takes to grow |
| `animation.selected.easing` | easing | `ease-out-cubic` | |
| `animation.idle.style` | `none`, `breathe` | `none` | The highlight's opacity slowly swells and fades |
| `animation.idle.period_ms` | 200-65535 | 2400 | One full breath |
| `animation.idle.amount` | 0-100 | 25 | Percent of opacity taken away at the faintest |
| `animation.exit.style` | `none`, `fade`, `zoom` | `none` | When an entry starts: the screen fades to black; `zoom` also grows the chosen icon |
| `animation.exit.duration_ms` | 0-10000 | 350 | |
| `animation.exit.easing` | easing | `ease-in-cubic` | |
| `background.effect` | object or left out | left out | A moving background, see below |
| `background.effect.kind` | `gradient`, `starfield`, `matrix`, `snow` | (required) | `gradient` replaces the image with a drifting blend of the colours; the others draw over the image |
| `background.effect.speed` | 25-400 | 100 | Percent |
| `background.effect.density` | 1-100 | 50 | How many stars, flakes or columns |
| `background.effect.colors` | up to 4 `"#rrggbb"` | `[]` | Empty uses the effect's own colours |
| `background.effect.seed` | 0-4294967295 | 0 | Another number gives another pattern |
| `background.image` | a PNG, JPEG or animated PNG | - | An animated PNG plays in a loop (the builder converts GIFs); at most 192 MB of decoded frames |
| `menu.highlight_style` | `fill`, `outline`, `underline`, `bar` | `fill` | Box, 2 px border, 3 px line under, 4 px bar at the left |
| `menu.layout` | `list`, `row`, `grid` | - | `grid`: rows of `menu.columns` items, icon above title |
| `menu.columns` | 1-16 | 4 | Items per row in `grid` |
| text `"{time}"` | in title, countdown or hint text | - | Replaced by the firmware clock as `HH:MM` (left empty if the PC cannot say) |

Example:

```json
"animation": {
  "entrance": { "style": "rise", "duration_ms": 400, "stagger_ms": 60 },
  "highlight": { "duration_ms": 200, "easing": "ease-in-out" },
  "idle": { "style": "breathe" },
  "exit": { "style": "fade" }
},
"background": { "image": "bg.png", "fit": "fill", "color": "#101418", "dim": 20,
                "effect": { "kind": "starfield", "density": 40 } }
```

Any key ends an entrance or exit at once. While something moves, Nova Boot draws about 30
frames a second and writes the average frame time to the serial port every 2 seconds. A moving
background, an animated image or `breathe` keeps drawing all the time; on slow graphics they
may stutter, but the menu and countdown keep working.

## Escape hatch: hold a key

Hold or tap any key while the PC starts, until the menu appears. Nova Boot skips the theme and
shows the text menu with `Theme skipped (key held at startup)` and any `boot.conf` problems.
Press a key again to stop the countdown. Nothing is changed; the next start uses the theme again.

With `timeout = 0` the default entry starts before any key is read, so the escape hatch cannot
stop it. Use `timeout = 1` or more if you want to be able to.

## Try the hardware probe on your PC

`probe.efi` only reads: it shows the graphics modes and whether the mouse works, then restarts.
Build it with `cargo build -p probe --release --target x86_64-unknown-uefi`.

1. Format a spare USB stick as FAT32 (this erases it; check the drive letter and size first).
2. Copy `target\x86_64-unknown-uefi\release\probe.efi` to the stick as `EFI\BOOT\BOOTX64.EFI`.
3. Restart, open the boot menu (often F8, F11 or F12) and pick the `UEFI:` entry for the stick.
4. Move the mouse and click for 15 seconds, then photograph the "Probe summary" screen.
5. Press a key to restart. If the screen hangs, hold the power button and remove the stick.

## Code and VM tests

| Folder | What it is |
|---|---|
| `nova-core` | config, menu and kernel command line logic |
| `nova-boot` | the bootloader |
| `nova-render` | theme renderer, also used by the theme builder |
| `nova-render-cli` | draws a theme to a PPM image on the PC; `--time`, `--from`, `--since-select`, `--exit` and `--clock HH:MM` pick an animation moment |
| `probe` | the hardware probe |
| `fake-os` | stand-in operating system for tests |

`powershell -File tests\vm-tests.ps1` builds everything and boots it in QEMU
(`winget install --id SoftwareFreedomConservancy.QEMU`). `-Only name1,name2` runs some scenarios.
Logs are in `tests\out\`. `tests\run-qemu.ps1` boots a single folder; see its parameters.

The Linux scenarios need `vmlinuz-virt` and `initramfs-virt` in `tests\assets\` (not in git), from
<https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/x86_64/netboot/>.
