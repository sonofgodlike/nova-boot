# Nova Boot Theme Builder

A desktop app that designs the boot menu theme for the Nova Bootloader (`bootloader/`). The
preview is drawn by `nova-render`, the same code the bootloader runs, so what the window shows is
what the boot screen shows.

## Run it

Build once (needs Node.js and Rust; in PowerShell use `npm.cmd` because `npm.ps1` may be blocked):

```powershell
cd theme-builder
npm.cmd install
npm.cmd run tauri build -- --no-bundle
```

Then start `theme-builder\src-tauri\target\release\nova-boot-theme-builder.exe`. Keep the
`resources` folder next to the `.exe`: it holds the bundled DejaVu Sans font and its licence.
Opened in a web browser, the page only tells you to use the app.

## Make a theme

1. **New theme** and pick a background image (PNG or JPEG, up to 3840x2160 and 20 MB). The app
   starts a theme with a list menu, a title and a countdown in DejaVu Sans.
2. Click an element in the preview or in the Elements list to select it. Drag it to move it; drag
   the menu's handles to resize it; arrow keys nudge it (Shift for 10 px). Its settings are in the
   right panel. The preview entries there are a sample menu for the preview only.
3. **Add font…** copies a `.ttf` or `.otf` font into the theme (8 fonts at most); then pick it in
   any Font list. **Set background…** (Background) and **Choose…/Remove** (Icons) work the same
   way for images.
4. **Save** (Ctrl+S) writes the theme folder: `theme.json` plus a copy of every image and font it
   uses. The first Save asks for a folder; later saves write to it. **Open** opens a saved theme
   folder again. The app asks before it closes, or opens or starts another theme, while there are
   unsaved changes.

Problems with the theme are listed under the top bar in plain words, for example a missing image
or `menu.highlight.opacity: must be a number from 0 to 100, not 500` in a hand-edited
`theme.json`. Such a theme still opens: each wrong value is replaced with a default, the list
says what was wrong, and nothing is written until you save.

The app never deletes your files: files a theme stops using stay in its folder, and it asks before
it replaces a file in a folder with a different one. The only things it removes are its own
working folders for new themes (under `%LOCALAPPDATA%\com.novaboot.themebuilder\working`),
once the theme is saved elsewhere or after a week unused. Save and Export refuse folders inside
that working area, so a saved theme is never cleared out with it.

## Export it

**Export** checks the theme (every setting, every file loads, and it draws at the usual screen
sizes without a problem), then writes `theme.json`, its images and fonts, and `DejaVu-LICENSE.txt`
when it uses DejaVu Sans, into a folder you pick. It asks before replacing an existing theme there.

On the PC, the exported files go in `\EFI\nova-boot\theme\` on the EFI system partition, so the
bootloader reads `\EFI\nova-boot\theme\theme.json`. Installing them there is a later stage;
nothing in this app touches your disks or firmware.

To check an export without the app, `nova-render-cli` (in `bootloader/`) draws a theme folder the same
way the bootloader does:

```powershell
cd bootloader
cargo run --release -p nova-render-cli -- <exported folder> 1600 900 out.ppm --countdown 5
```
