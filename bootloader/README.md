# Bootloader

A custom UEFI bootloader (design and plan under `docs/superpowers/`). Cargo workspace:

- `nova-core` - platform-free logic (config parser, menu state, kernel command line). Host-testable.
- `nova-boot` - the bootloader itself (UEFI app). Reads `\EFI\nova-boot\boot.conf`
  (UTF-8 or Notepad's UTF-16), shows a menu, starts EFI apps and Linux kernels (through the kernel's EFI stub,
  initrds from the kernel's own volume); any failure returns to the menu. The menu is drawn with the theme in
  `\EFI\nova-boot\theme\` (see "Themes") when there is one, else as text.
- `nova-render` - the theme renderer (no_std), shared by nova-boot, `nova-render-cli` and the theme builder app,
  so the app's preview and the boot screen have the same pixels.
- `nova-render-cli` - renders a theme folder to a PPM image on the host (used by the golden VM tests).
- `probe` - a read-only hardware probe to run on the real PC (see "Run the probe on your PC").
- `fake-os` - a stand-in "OS" for the QEMU tests. It prints
  `FAKE-OS STARTED: <load options>`, echoes keys it reads for 2 seconds
  (`FAKE-OS KEY: scan 0x02` for Down, `FAKE-OS KEY: char 0x000d` for Enter),
  then shuts the VM down. With `exit` in its load options it switches to its widest
  text mode and returns to the app that started it instead.

## Building and host tests

```powershell
cd bootloader
cargo test                                            # host crates only (default-members)
cargo build -p fake-os --target x86_64-unknown-uefi   # -> target\x86_64-unknown-uefi\debug\fake-os.efi
cargo build -p nova-boot --target x86_64-unknown-uefi
cargo build -p probe --target x86_64-unknown-uefi     # -> target\x86_64-unknown-uefi\debug\probe.efi
```

UEFI crates are not default members, so they must be built with `-p` and `--target`.

**For real use build nova-boot with `--release`:**

```powershell
cargo build -p nova-boot --release --target x86_64-unknown-uefi   # -> target\x86_64-unknown-uefi\release\nova-boot.efi
```

The UEFI target has no SSE, so all floating-point maths (fonts, rounded corners) runs in software.
Debug builds optimise the renderer and the dependencies anyway (see `Cargo.toml`), so they are usable
for the VM tests, but only nova-boot's own code is left unoptimised there; the release build is the
one to install.

## Themes

nova-boot draws its menu with a theme when `\EFI\nova-boot\theme\theme.json` exists on the
drive it was started from. Put the whole theme folder there, as the theme builder exports it:
`theme.json` and every image and font it names, so the file is
`\EFI\nova-boot\theme\theme.json`. theme.json may be at most 1 MB, each image or font at most
20 MB.

If the theme cannot be used (theme.json missing pieces or invalid, too big, its menu font missing),
nova-boot shows the text menu instead, with a line `Theme not used: <why>` above it. Smaller
problems (a missing icon or background image) do not stop the theme; they and the boot.conf
problems are written to the serial port only, because **notices are not shown while a theme is
drawn**.

**Escape hatch:** to see the boot.conf notices, or when a theme looks wrong, press or hold any key
(Shift works too) while the PC starts, until the menu appears. nova-boot then skips the theme and
shows the text menu with the line `Theme skipped (key held at startup)` and every boot.conf notice.
Nothing is changed; the next start uses the theme again.

## QEMU tests

Needs QEMU for Windows (`winget install --id SoftwareFreedomConservancy.QEMU`), which ships
OVMF as `C:\Program Files\qemu\share\edk2-x86_64-code.fd`.

`tests\run-qemu.ps1` boots OVMF from one or more folders, each a read-only FAT drive (the
first is the boot volume and should hold `EFI\BOOT\BOOTX64.EFI`). It writes the serial
console to `tests\out\<Name>.log` (git-ignored) and returns its text. Escape sequences
from the firmware console are left in the log.

```powershell
$esp = "$env:TEMP\esp-fake-os"
New-Item -ItemType Directory -Force "$esp\EFI\BOOT" | Out-Null
Copy-Item target\x86_64-unknown-uefi\debug\fake-os.efi "$esp\EFI\BOOT\BOOTX64.EFI"

.\tests\run-qemu.ps1 -Esp $esp                       # log contains "FAKE-OS STARTED"
.\tests\run-qemu.ps1 -Esp $esp -Keys @("down","ret") -WaitFor "FAKE-OS STARTED" -Name keys
```

Parameters:

- `-Esp <string[]>` - folders to attach, first one boots.
- `-Keys <string[]>` - QEMU `sendkey` names, sent through the QEMU monitor (a local TCP
  port) once the log contains `-WaitFor`, or straight after start if `-WaitFor` is empty.
- `-TimeoutSec` (default 60) - QEMU is killed after this; the log then ends with
  `[run-qemu] TIMEOUT after <n>s`. A guest that shuts down exits QEMU by itself.
- `-Name` - log name; defaults to the first folder's name.
- `-ExtraArgs <string[]>` - passed to QEMU unchanged (e.g. `@("-device","qemu-xhci","-device","usb-mouse")`).

If QEMU fails to start, the script throws with QEMU's error output
(also kept in `tests\out\<Name>.qemu-stderr.txt`).

`tests\vm-tests.ps1` builds nova-boot and fake-os, then runs every VM scenario (each in a
fresh ESP folder under `tests\out\esp\`) and prints PASS/FAIL; it exits with 1 if any failed.
`-Only name1,name2` runs some of them.

## Run the probe on your PC

`probe.efi` only reads. It prints the firmware vendor and revision, every graphics mode
(marking the current one and whether `1600x900` is offered), how many Simple Pointer and
Absolute Pointer handles exist, then shows live mouse movement and clicks for 15 seconds,
then clears the screen, prints a short summary (including every graphics mode offered), waits for a key and restarts the PC. It
writes no variables and no files, never changes the graphics mode, and opens the pointer and
graphics protocols non-exclusively so firmware drivers stay connected.

The monitor runs 1600x900 in Windows; the probe reports whether the firmware offers that mode.

1. Build it (release):
   ```powershell
   cd bootloader
   cargo build -p probe --release --target x86_64-unknown-uefi
   ```
   The file is `bootloader\target\x86_64-unknown-uefi\release\probe.efi`.
2. Take a USB stick of 32 GB or less (Windows only offers FAT32 for those) that holds nothing
   you need. **Formatting erases everything on it.** Unplug all other USB drives first. In File
   Explorer (This PC) check the drive letter AND the size of the stick, so you never format one
   of the PC's own disks.
3. Right-click the stick, Format, file system **FAT32** (not exFAT or NTFS), Start.
4. On the stick create a folder `EFI`, and inside it a folder `BOOT`. Copy `probe.efi` into
   `EFI\BOOT` and rename it to exactly `BOOTX64.EFI`, so the file is `E:\EFI\BOOT\BOOTX64.EFI`
   (with your drive letter).
5. Restart the PC and open the one-time boot menu: **F11**, **F12** or **F8** depending on the
   board brand (or press **Del** for firmware setup and use its boot override). Pick the entry
   named `UEFI: <your stick's name>`.
6. During the 15 seconds, move the mouse and click. Then take a phone photo of the summary
   screen ("Probe summary").
7. Press a key; the PC restarts. Remove the stick.

If the screen hangs or goes blank: hold the power button until the PC turns off, remove the
stick and start normally. Nothing on the PC was changed.

Secure Boot must be off: Nova Boot is not signed.

## Test assets

`tests\assets\` (git-ignored) holds a real Linux kernel for the Linux scenarios in `vm-tests.ps1`:
`vmlinuz-virt` and `initramfs-virt` from Alpine latest-stable netboot
(`https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/x86_64/netboot/`),
downloaded 2026-12-11. The kernel reports version `7.3.7-1-virt` (built on Alpine's `build-3-25` builder, so Alpine 3.25).
