# Nova Boot Theme Builder

A Windows app for designing the boot menu theme of the Nova Boot bootloader. The preview is drawn
by the same code the bootloader uses, so the boot screen looks like the preview.

## Build and run

You need Node.js and Rust. In PowerShell:

```powershell
cd theme-builder
npm.cmd ci
npm.cmd run tauri build -- --no-bundle
```

The app is `theme-builder\src-tauri\target\release\nova-boot-theme-builder.exe`. Keep the
`resources` folder next to it (it holds the DejaVu Sans font and its licence).

## Make a theme

1. Click **New theme** and pick a background image (PNG or JPEG, up to 3840x2160 and 20 MB).
2. Click an item in the preview or in the **Elements** list. Drag it to move it, drag the menu's
   handles to resize it, or use the arrow keys (Shift moves 10 px). Change its settings in the
   right panel. The menu entries shown are samples for the preview only.
3. **Add font…** adds a `.ttf` or `.otf` font (8 at most). You can also change the background and
   the icons in the right panel.
4. Click **Save** (Ctrl+S) to keep your work in a theme folder. **Open** loads it again.

Problems with the theme are listed under the top bar. The app does not delete your files.

## Export a theme

Click **Export** and pick a folder. The app checks the theme first, then writes `theme.json`, the
images and fonts it uses, and the font licence if it uses DejaVu Sans.

The exported files go in `\EFI\nova-boot\theme\` on the PC's EFI system partition. Copy them there
yourself: the app does not touch your disks or firmware.
