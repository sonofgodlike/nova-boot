# Nova Boot Theme Builder

A Windows app for designing the boot menu theme of the Nova Boot bootloader. The preview is drawn
by the same code the bootloader uses, so the boot screen looks like the preview. Every setting it
writes into `theme.json` is described in
[`../bootloader/README.md`](../bootloader/README.md#themejson-reference).

## Contents

- [Build and run](#build-and-run)
- [Make a theme](#make-a-theme)
- [Backgrounds: pictures, GIFs, videos and effects](#backgrounds-pictures-gifs-videos-and-effects)
- [Presets](#presets)
- [The menu: layout, highlight styles and glass](#the-menu-layout-highlight-styles-and-glass)
- [Buttons and labels](#buttons-and-labels)
- [Mouse pointer](#mouse-pointer)
- [Animation](#animation)
- [Save and export](#save-and-export)
- [What the app does not do](#what-the-app-does-not-do)

## Build and run

You need Node.js and Rust. In PowerShell:

```powershell
cd theme-builder
npm.cmd ci
npm.cmd run tauri build -- --no-bundle
```

The app is `theme-builder\src-tauri\target\release\nova-boot-theme-builder.exe`. Keep the
`resources` folder next to it (it holds the DejaVu Sans font and its licence).

For development, `npm.cmd run tauri dev` runs the app with live reload. The tests are
`npm.cmd test` (the window's code) and `cargo test` in `theme-builder\src-tauri` (the app's side,
including drawing themes with the bootloader's renderer).

## Make a theme

1. Click **New theme** and pick a background: a picture (PNG, JPEG or GIF, up to 3840x2160) or a
   video (MP4, WebM, M4V or MOV, up to 30 seconds). A GIF is turned into an animated PNG in the
   theme folder, because the boot screen plays those; a video is converted to the boot screen's
   own video format (see below).
2. Click an item in the preview or in the **Elements** list (Background, Menu, Icons, Title,
   Countdown, Hint, Buttons, Labels, Animation, Mouse pointer). Drag it to move it, drag the
   menu's handles to resize it, or press Alt and the arrow keys (Shift moves 10 px). Change its
   settings in the right panel. An element that is off shows `(off)` in the list.
3. **Add font…** adds a `.ttf` or `.otf` font (8 at most). You can also change the background,
   the icons and every text in the right panel. The new theme starts with DejaVu Sans.
4. Click **Save** (Ctrl+S) to keep your work in a theme folder. **Open** loads it again.

The menu entries shown in the preview are samples (under **Preview entries** in the right panel
you can rename, reorder, add and remove them, and choose which one is selected); they are not
written to the theme. The **Preview size** list shows the screen at 1600 x 900, 1280 x 800, 1920 x 1080 or 1366 x 768.

Write `{time}` in the title, countdown, hint, a button or a label to show the clock there (in the
countdown, `%d` is the seconds left).

Problems with the theme are listed under the top bar. Opening a theme whose `theme.json` has
problems repairs it with default values for what was wrong, and tells you; nothing is written
until you save.

## Backgrounds: pictures, GIFs, videos and effects

Under **Background** in the Elements list:

- **Set background…** accepts pictures (PNG, JPEG, GIF) and videos (MP4, WebM, M4V, MOV). Picking
  a GIF converts it to an animated PNG; picking a video converts it as below.
- **Video quality** (1080p, 1440p or 4K) is the size the next video is converted at. It is an app
  setting, not part of the theme. Larger is sharper on a big screen but makes a bigger file; a
  video is never enlarged, and the boot screen keeps the firmware's screen size (at least
  1024 x 768; see the bootloader's hardware notes), so 4K only pays off on a 4K screen.
- **Fit**, **Colour** (shown where the picture does not reach) and **Dim %** apply to pictures and
  videos alike.
- **Live effect**: none, a drifting gradient (it hides the picture), starfield, falling
  characters or snow, with speed, density, up to four colours and a seed for another pattern.

**Videos.** The app converts the video with the window's own video decoder (Try an MP4 with H.264
or a WebM if a file cannot be read). The result is a `.nvid` file in the theme's `images` folder,
one JPEG per frame at one frame every 17 ms (about 59 a second). The video can be up to 30 seconds
long and its file up to 500 MB. The converted file must be under 240 MB: if it would not be, the
app tries lower JPEG quality and then smaller sizes before giving up (then use a shorter or simpler
video). Above 1080 rows each frame is cut into 4 strips so the boot screen can decode them on
several cores. The video loops on the boot screen and plays in the preview too. The boot screen
holds the whole file in memory, so a long 4K video needs a PC with the memory for it; see the
bootloader's [video notes](../bootloader/README.md#video-backgrounds).

## Presets

**Presets…** in the top bar applies a complete look: the menu, text styles, background colour and
dim, live effect and all animation settings. Your fonts, background picture or video, icons and
texts stay. Clean also adds a Power off button, but only when the theme has no buttons. Until you
save, **Restore the look before presets** in the same list brings back what you had.

| Preset | Look |
|---|---|
| Clean | Large icons in a row that rise into place; a soft glow glides between them. |
| Terminal | A plain list on falling blue characters, marked with an underline. |
| Starfield | Stars fly past behind a dark rounded panel; the menu fades in. |
| Aurora | Slowly drifting green and violet light behind a grid of outlined icons. |
| Snow | Snow falls over the background; a bar marks the chosen entry. |
| Glass | Frosted glass: a blurred, softly lit panel with a glass pill that glides between the entries. Best over a photo. |
| Midnight | Deep navy with a dark panel; a light sweep crosses the chosen entry. |
| Neon | Black with hot pink light: the chosen entry glows. |
| Paper | Warm off-white with dark text; the chosen entry pops up a little. |
| Retro | Amber on black with square corners; the highlight bounces into place. |
| Still | No animation and no live background: a plain list. |

## The menu: layout, highlight styles and glass

Under **Menu**:

- Position and size (percent of the screen plus pixels), **Layout** (list, row or grid; **Columns**
  appears for grid), item height, spacing, font, text size and colours.
- **Highlight** has a **Style**: Fill, Outline (2 px), Underline (3 px), Bar at the left (4 px),
  Glow (soft halo), Pill (stretches as it slides), Pop (grows briefly), Shine (light sweep) or
  Bounce (overshoots). Pill and Bounce use the highlight glide time under Animation; Pop uses the
  selected icon's time. Below it are the highlight box's colour, opacity, corner radius and padding.
- **Panel behind the menu** turns the panel on and gives it the same box settings.
- **Frosted glass**, under the highlight's and the panel's box settings (and every button's and label's), blurs
  what is behind the box. Switching it on starts from a ready set of values; its **Blur** (0-64),
  **Tint** and **Tint opacity %**, **Shine %** (light along the top edge) and **Border** colour and
  opacity are all settable, and switching it off keeps your values for when you switch it on again.
  The outline, underline and bar styles ignore glass on the highlight.

Under **Icons** are whether icons show, their size, and a picture for each class (windows,
cachyos, arch, linux, grub, firmware, reboot).

## Buttons and labels

**Buttons** and **Labels** in the Elements list show how many there are (16 at most of each).
**Add button** and **Add label** put a new one in the top corner, below those already there, and
Up, Down and Remove next to each one reorder or delete it. Select one and drag it in the preview
or edit its position and size.

**A button** has:

- **Action**: Power off, Restart, Firmware settings, Start an entry (by title; type the entry's
  title as it appears in the boot menu), Next theme, or Theme list.
- **Text** (it may hold `{time}`, 200 characters at most), a picture (**Choose…** / **Remove**,
  shown left of the text), position and size, font, text size and colour.
- A **box** (colour, opacity, corner radius, padding, optional frosted glass) and the same again
  **When focused (Tab) or under the mouse**, with its own text colour.

**A label** is text and/or a picture that is not clickable, with the same text, picture, position,
size and font settings, an **Align** (left, centre, right) and an optional **Box behind it**.

On the boot screen Tab and Shift+Tab move between the menu and the buttons, Enter presses one,
Escape goes back to the menu, and a mouse click presses a button. The preview does not press
buttons; it shows them drawn. Buttons that switch theme only do something when more than one theme
is on the boot drive (see **Export as extra theme** below).

## Mouse pointer

**Mouse pointer** in the Elements list: turn the pointer on or off (off also turns off hover and
clicking on the boot screen), and choose its **Style** (arrow, dot or ring), **Colour** and
**Size** (8 to 96 px), or **Choose image…** to use your own picture instead (its top left corner is
the click point). The preview draws the pointer in the middle of the menu. On the boot screen it
stays hidden until the mouse has moved and hides again after 3 seconds, and where the PC has no
mouse nothing changes.

## Animation

The preview plays the theme as the boot screen does. Above it: **Pause**/**Play**, **Replay
entrance** (the menu appears again) and **Preview launch** (what happens when an entry starts;
Enter does it too). The arrow keys, or a click on an entry, choose an entry so you see the
highlight glide. While it plays, the app shows how many frames a second it draws, and draws at half
size when your PC is slow, so the number may be lower than on the boot screen.

**Animation** in the Elements list sets the overall speed (which also speeds a live effect, an
animated picture and a video), how entries come in (none, fade, rise, slide, with duration, delay
between entries, distance and easing), how the highlight glides, how big the selected icon grows
and how long it takes, a slow "breathe" while waiting, and the exit (none, fade to black, or zoom
the icon). Each movement has an easing: a named curve, or "custom" with four numbers.

## Save and export

- **Save** (Ctrl+S) writes `theme.json` and the files it uses into a theme folder. The first time
  you pick the folder; after that it saves in place. A new theme is kept in a temporary working
  folder until then, which the app cannot save into and clears out after a week.
- **Export** checks the theme, draws it at several screen sizes to be sure it works, then writes
  `theme.json`, the images, video and fonts it uses, and the font licence if it uses DejaVu Sans,
  into a folder you pick. If the folder already holds different files of the same names, the app
  asks before replacing them and leaves other files alone. A theme with problems is not exported;
  the problems are listed.
- Copy the exported files to `\EFI\nova-boot\theme\` on the PC's EFI system partition yourself.
- **Export as extra theme…** asks for a name and writes the theme to
  `EFI\nova-boot\themes\<name>\` under the drive or folder you pick (it makes the folders if they
  are not there). The boot screen lists such themes, and a button with the action **Next theme**
  or **Theme list** switches between them. The name becomes the folder name, so characters a
  drive cannot hold are replaced and it is cut to 64 characters.

## What the app does not do

It never touches your disks or firmware. It only reads the pictures, videos and fonts you pick,
and writes to the folders you pick (and to its own working folder for new themes). It does not
install the bootloader, change boot entries or edit `boot.conf`: copying the exported files onto
the EFI partition is yours to do, and so is turning Secure Boot off (Nova Boot is unsigned). It
does not play the video's sound, which Nova Boot does not have, and it does not press the buttons
in the preview.
