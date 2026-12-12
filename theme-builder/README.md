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

1. Click **New theme** and pick a background image (PNG, JPEG or GIF, up to 3840x2160). A GIF is
   turned into an animated PNG in the theme folder, because the boot screen plays those.
2. Click an item in the preview or in the **Elements** list. Drag it to move it, drag the menu's
   handles to resize it, or press Alt and the arrow keys (Shift moves 10 px). Change its settings
   in the right panel. The menu entries shown are samples for the preview only.
3. **Add font…** adds a `.ttf` or `.otf` font (8 at most). You can also change the background and
   the icons in the right panel.
4. Click **Save** (Ctrl+S) to keep your work in a theme folder. **Open** loads it again.

Write `{time}` in the title, countdown or hint to show the clock there.

Problems with the theme are listed under the top bar.

## Animation

The preview plays the theme as the boot screen does. Above it: **Pause**/**Play**, **Replay
entrance** (the menu appears again) and **Preview launch** (what happens when an entry starts;
Enter does it too). The arrow keys, or a click on an entry, choose an entry so you see the
highlight glide.

- **Animation** in the Elements list: overall speed, how entries come in, how the highlight
  glides, how big the selected icon grows, a slow "breathe" while waiting, and the exit. Each
  movement has an easing: a named curve, or "custom" with four numbers.
- **Background**: a live effect (drifting gradient, stars, falling characters or snow) with its
  speed, density, up to four colours and a seed for another pattern.
- **Menu**: list, row or grid (with columns), and the highlight style (fill, outline, underline,
  bar).
- **Presets** in the top bar: complete looks. Your fonts, background image, icons and texts stay.
  Until you save, **Presets > Restore** brings back the look you had before. The app does not delete your files.

## Export a theme

Click **Export** and pick a folder. The app checks the theme first, then writes `theme.json`, the
images and fonts it uses, and the font licence if it uses DejaVu Sans.

The exported files go in `\EFI\nova-boot\theme\` on the PC's EFI system partition. Copy them there
yourself: the app does not touch your disks or firmware.
