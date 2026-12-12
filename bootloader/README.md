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
| `nova-render-cli` | draws a theme to a PPM image on the PC |
| `probe` | the hardware probe |
| `fake-os` | stand-in operating system for tests |

`powershell -File tests\vm-tests.ps1` builds everything and boots it in QEMU
(`winget install --id SoftwareFreedomConservancy.QEMU`). `-Only name1,name2` runs some scenarios.
Logs are in `tests\out\`. `tests\run-qemu.ps1` boots a single folder; see its parameters.

The Linux scenarios need `vmlinuz-virt` and `initramfs-virt` in `tests\assets\` (not in git), from
<https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/x86_64/netboot/>.
