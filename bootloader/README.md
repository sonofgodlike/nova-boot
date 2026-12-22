# Nova Boot

A UEFI bootloader written in Rust. It shows a menu and starts EFI programs and Linux kernels.
If something fails to start, you get back to the menu. The menu can be a theme with animated
and video backgrounds, frosted glass, buttons, labels and a mouse pointer, or a plain text menu.

This is the reference for the bootloader. The theme builder (the app that designs themes) is
described in [`../theme-builder/README.md`](../theme-builder/README.md).

## Contents

- [Build](#build)
- [Where files go](#where-files-go) (the EFI partition, `boot.conf`)
- [Using the menu](#using-the-menu) (keyboard and mouse)
- [Themes on the drive](#themes-on-the-drive) (`theme\`, `themes\`, `NovaTheme`)
- [theme.json reference](#themejson-reference)
  - [Basics](#basics), [Top level and background](#top-level-and-background),
    [Live effects](#live-effects), [Fonts, menu, text and icons](#fonts-menu-text-and-icons),
    [Boxes and glass](#boxes-and-glass), [Highlight styles](#highlight-styles),
    [Buttons and labels](#buttons-and-labels), [Mouse pointer](#mouse-pointer),
    [Animation](#animation)
- [Video backgrounds](#video-backgrounds)
- [Frame rate and several cores](#frame-rate-and-several-cores)
- [Secure Boot](#secure-boot)
- [Escape hatch: hold a key](#escape-hatch-hold-a-key)
- [Hardware notes](#hardware-notes)
- [Troubleshooting](#troubleshooting)
- [Try the hardware probe on your PC](#try-the-hardware-probe-on-your-pc)
- [Code and VM tests](#code-and-vm-tests)

## Build

Run these in `bootloader\`:

```powershell
cargo test                                                        # tests that run on the PC
cargo build -p nova-boot --release --target x86_64-unknown-uefi   # the file to install
```

The result is `target\x86_64-unknown-uefi\release\nova-boot.efi`. Debug builds are slower to draw.
The Rust toolchain file in this folder adds the `x86_64-unknown-uefi` target for you.

## Where files go

On the EFI partition:

```
\EFI\nova-boot\nova-boot.efi     the bootloader
\EFI\nova-boot\boot.conf         menu settings (optional)
\EFI\nova-boot\theme\            the main theme folder (optional)
\EFI\nova-boot\themes\<name>\    more themes (optional)
```

Add a boot entry for `\EFI\nova-boot\nova-boot.efi` in your firmware (or with a tool such as
`efibootmgr`). Keep your old boot entry until you have seen Nova Boot work. Nova Boot is not
signed: see [Secure Boot](#secure-boot).

`boot.conf` is plain text (UTF-8, or Notepad's "Unicode"), at most 1 MB:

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

| Setting | Where | What it does |
|---|---|---|
| `timeout` | top | Countdown in seconds before the default entry starts (default 5). A negative number waits forever, 0 starts the default at once. |
| `default` | top | The entry that is selected at the start: a title (any case) or a number starting at 1. Not found means the first entry. |
| `title`, `kind` | `[entry]` | Required. `kind` is `linux` or `efi`. |
| `kernel`, `initrd`, `options` | `linux` entry | `kernel` is required; `initrd` may be repeated; `options` is the kernel command line. |
| `path`, `options` | `efi` entry | `path` is required. |
| `icon` | `[entry]` | An icon class (see [Fonts, menu, text and icons](#fonts-menu-text-and-icons)); the theme draws its picture. |

Comments start with `#` at the start of a line or after a space. Paths may use `/` or `\`. An
`initrd` file must be on the same partition as its kernel, and its path must not contain spaces.
A line Nova Boot does not understand is skipped and shown as a notice (see
[Troubleshooting](#troubleshooting)).

Nova Boot adds these entries itself, after yours: `Windows Boot Manager` (if
`\EFI\Microsoft\Boot\bootmgfw.efi` is found and none of your entries starts it), `Boot GRUB` (icon
class `grub`, if `\EFI\cachyos\grubx64.efi` is found), `Firmware settings` and `Reboot`. The last
two never start from the countdown: if one of them is the default, the menu waits for you.

## Using the menu

| Input | Does |
|---|---|
| Up, Down | Choose an entry. In a grid theme they move a whole row (the columns that fit on the screen). |
| Left, Right | Choose the previous or next entry, in every layout. |
| Home, End | First or last entry. |
| Enter | Start the chosen entry, or press the focused button. |
| Tab, Shift+Tab | Themed screen only: move the keyboard focus from the menu to the first button, the next, and back to the menu (Shift+Tab goes the other way). |
| Escape | Give the focus back to the menu. |
| Any key | Stops the countdown. A key also ends an entrance animation at once, and stops an exit animation. |
| Mouse | Themed screen only, see below. |

Shift+Tab is told apart from Tab only where the firmware offers the extended keyboard protocol;
without it, Shift+Tab acts as Tab.

**The mouse** works on a themed screen when the PC's firmware shows Nova Boot a mouse (USB mouse,
tablet or touch screen) and the theme has the pointer on (see
[Mouse pointer](#mouse-pointer)). The text menu has no mouse.

- The pointer stays hidden, and nothing it is over counts, until it has really moved (about 4
  pixels in total). It hides again after 3 seconds without movement.
- **Hovering only highlights.** The entry or button under the pointer gets a faint highlight (an
  entry) or its focus look (a button). The selection, the countdown and the keyboard focus do not
  change.
- **A left click acts.** Clicking an entry selects and starts it; clicking a button presses it, as
  Enter does on a focused button. Other mouse buttons do nothing.
- A touch on a touch screen shows the pointer and counts as a click where you touched.
- While the theme list is open, hovering marks a theme, clicking one switches to it, and clicking
  outside the list closes it.
- While a button has the keyboard focus, the menu's highlight is drawn at half strength to show
  that Enter will press the button and not start the entry.

## Themes on the drive

Copy the whole folder the theme builder exports to `\EFI\nova-boot\theme\`, so that
`\EFI\nova-boot\theme\theme.json` exists, with every image, video and font it names. Limits:
`theme.json` 1 MB, each image or font 20 MB, a video 256 MB (see
[Video backgrounds](#video-backgrounds)).

If no theme can be used, you get the plain text menu with a line such as
`Theme "Default" not used: <why>`. A missing icon or background does not stop the theme. While a
theme is shown, problems are only written to the serial port, not the screen.

**More themes** go in `\EFI\nova-boot\themes\<name>\theme.json`, each with its own files. At most 32
are listed, after the one in `theme\` (which the list calls `Default`), sorted ignoring case. A
folder name is 1 to 64 characters, with no `/`, `\` or `:`, not ending in a dot or space, and not a
Windows device name such as `CON`. The theme builder's **Export as extra theme** writes such a
folder for you.

A theme's buttons can switch theme: **Next theme** goes through the list in order, **Theme list**
opens a list you choose from (Up, Down, Left, Right, Tab, Shift+Tab, Home, End choose, Enter
switches, Escape closes; the mouse works too). The list shows 8 names at a time and uses the
look of the menu's panel.

The chosen theme's name is kept in the UEFI variable `NovaTheme` (vendor GUID
`6e6f7661-626f-6f74-8e3a-5c1d7a4b2f90`, non-volatile, UTF-8; absent or empty means `theme\`) and used
at the next start. Nova Boot tries the chosen theme first. If it is missing or broken, it tries up to
two themes from the list in order (`theme\` first, when it exists). If the chosen theme was broken
(not just missing), a notice at the bottom of the screen says why it was passed over. If none can
be used you get the text menu.
If the variable cannot be written, the theme still switches, with a notice.

## theme.json reference

### Basics

- Every setting not marked **required** may be left out. Settings added to the format later are
  ignored by older bootloaders, so newer themes still load.
- A setting of the wrong type, a value out of range or a missing required one makes the whole
  theme unusable. `theme.json` is checked as a whole and the first problem is named (for example
  `menu.size: 7 is out of range, expected 8-200`).
- **Colours** are `"#rrggbb"`.
- **A length** (`Len`) is `{ "pct": 25.0, "px": -10 }`: that percent of the screen's width (for
  x and w) or height (for y and h), plus pixels.
- **A rectangle** (`Rect`) is `{ "x": Len, "y": Len, "w": Len, "h": Len }`.
- **File names** (images, fonts, videos) are relative to the theme folder, may use `/` or `\`,
  and may not contain `..` or `:`, start with a separator, be a Windows device name (`CON`,
  `NUL`, `COM1`, ...), or hold a character FAT cannot store (`< > " | ? *`, control characters,
  characters beyond U+FFFF).
- **Sizes.** Text sizes are 8 to 200. Images are at most 3840 x 2160 pixels and 20 MB. At most 8
  fonts (`.ttf` or `.otf`, 20 MB each).
- **Text.** `{time}` in the title, countdown, hint, a button or a label is replaced by the
  firmware clock as `HH:MM` (left empty if the PC cannot say). `%d` in the countdown text is the
  seconds left.
- **Times** are in milliseconds, and every default for motion means "off".

### Top level and background

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `version` | `1` | required | Format version. |
| `background` | object | required | See below. |
| `fonts` | list of `{ "file", "family" }` | `[]` | The fonts; every `font` setting names a `family` listed here. At most 8. |
| `menu` | object | required | The menu, see below. |
| `title`, `countdown`, `hint` | text object or `null` | `null` | Optional texts, see below. |
| `icons` | `{ "class": "file" }` | `{}` | Pictures for icon classes. |
| `animation` | object | no motion | See [Animation](#animation). |
| `buttons`, `labels` | lists | `[]` | See [Buttons and labels](#buttons-and-labels). |
| `pointer` | object | pointer on | See [Mouse pointer](#mouse-pointer). |
| `background.image` | a file name or `null` | `null` | A PNG or JPEG; an animated PNG plays in a loop (the builder converts GIFs); or a video made by the builder, see [Video backgrounds](#video-backgrounds). Up to 3840 x 2160. |
| `background.fit` | `fill`, `fit`, `stretch`, `center` | required | How the picture fills the screen: `fill` covers it and crops, `fit` shows it whole, `stretch` distorts it to the screen, `center` keeps its size. |
| `background.color` | colour | required | Shows where the picture does not cover the screen, or when it cannot be used. |
| `background.dim` | 0-100 | required | Percent of black laid over the picture or video. |
| `background.effect` | object or left out | left out | A moving background drawn by the bootloader, see below. |

An animated PNG keeps at most 192 MB of decoded frames and 1024 frames (frames are dropped evenly,
with their delays added up, if there are more or the memory is not there; if even two frames
cannot be kept, only the first frame is shown). Free memory must leave 160 MB spare for the rest of
the boot screen. Decoding stops after 256 Mi pixels of frames, so a small, highly compressed file
cannot make every boot slow; the rest of the animation is then left out. A delay of 0 shows as
100 ms and one under 20 ms as 20 ms.

### Live effects

`background.effect` draws a moving background. `gradient` replaces the image or video; the others
draw over it.

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `kind` | `gradient`, `starfield`, `matrix`, `snow` | required | Drifting blend of the colours; stars flying outwards; falling columns of characters (in the menu font); falling flakes. |
| `speed` | 25-400 | 100 | Percent. |
| `density` | 1-100 | 50 | How many stars, flakes or columns. |
| `colors` | up to 4 `"#rrggbb"` | `[]` | Empty uses the effect's own colours. |
| `seed` | 0-4294967295 | 0 | Another number gives another pattern. |

### Fonts, menu, text and icons

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `menu.rect` | Rect | required | Where the menu is. Items are cut off outside it; the list scrolls so the chosen item stays in view. |
| `menu.layout` | `list`, `row`, `grid` | required | `list`: items stacked, full width, `item_height` tall. `row`: square items (`item_height` on a side) side by side with the icon above the title. `grid`: the same in rows of `columns`. |
| `menu.columns` | 1-16 | 4 | Items per row in `grid` (fewer when the menu is too narrow). |
| `menu.item_height` | 0-65535 | required | Item height (0 counts as 1). |
| `menu.spacing` | 0-65535 | required | Gap between items. |
| `menu.font`, `menu.size` | a listed family; 8-200 | required | Font and size of the entry titles. |
| `menu.color`, `menu.selected_color` | colours | required | Title colour, and the chosen entry's title colour. |
| `menu.highlight` | box | required | The mark on the chosen entry, see [Boxes and glass](#boxes-and-glass). |
| `menu.highlight_style` | nine styles | `fill` | See [Highlight styles](#highlight-styles). |
| `menu.panel` | box or `null` | `null` | A box behind the whole menu. It may have glass. |
| `menu.show_icons`, `menu.icon_size` | true/false; 0-65535 | required | Whether and how large the entry icons are. |
| `title`, `countdown`, `hint` | `{ "text", "x", "y", "font", "size", "color", "align" }` | `null` | `x`, `y` are Lens; `align` is `left`, `center` or `right`; all fields required when the text is there. They fade in with the first menu item. |
| `icons` | class to file | `{}` | The classes are `windows`, `cachyos`, `arch`, `linux`, `grub`, `firmware`, `reboot`. An entry's `icon` in `boot.conf` names a class. An icon missing from the folder is only a problem in the log. Animated icons show their first frame. |

### Boxes and glass

A **box** is used for the highlight, the panel, buttons and labels. `color`, `opacity`, `radius`
and `padding` are required; `glass` is optional.

| Setting | Allowed | What it does |
|---|---|---|
| `color` | colour | Fill colour. |
| `opacity` | 0-100 | Percent. |
| `radius` | 0-65535 | Corner radius in pixels (kept to half the box's size). |
| `padding` | 0-65535 | Space between the box and what is inside it. |
| `glass` | object or left out | Turns the box into frosted glass. |

**Glass** blurs what is already drawn behind the box (the background, a video, the panel), then lays
over it the box's own fill (`color` at `opacity`), a tint, a light shine along the top edge and a
thin border. It works on `menu.panel`, `menu.highlight` (in the fill, glow, pill, pop, shine and
bounce styles; outline, underline and bar ignore it) and on the `box` and `focus_box` of a button and the `box` of a label.

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `glass.blur` | 0-64 | 0 | Blur radius in pixels; 0 is no blur. Done at reduced resolution, so a large radius costs little more than a small one. |
| `glass.tint` | colour | required | Colour laid over the blur. |
| `glass.tint_opacity` | 0-100 | 0 | Strength of the tint. |
| `glass.shine` | 0-100 | 0 | White light that is strongest at the top edge and fades out over the top third of the box. |
| `glass.border` | colour | required | Colour of a 1 px line just inside the edge. |
| `glass.border_opacity` | 0-100 | 0 | 0 means no border. |

Glass is redrawn every frame over a moving background and takes drawing time; if a theme stutters
on slow graphics, lower the blur or turn glass off on the highlight and buttons first.

### Highlight styles

`menu.highlight_style` chooses how the chosen entry is marked. The box's colour, opacity and
radius apply as described.

| Style | Looks like |
|---|---|
| `fill` | The box behind the entry (default). |
| `outline` | A 2 px border. |
| `underline` | A 3 px line under the entry. |
| `bar` | A 4 px bar at the entry's left. |
| `glow` | The box with a soft 10 px halo of its colour around it. |
| `pill` | A fully rounded box (the radius is ignored) that stretches as it slides to a new entry. Needs `animation.highlight.duration_ms` above 0 to slide. |
| `pop` | The box and the icon grow by up to 8% and settle when the choice changes. Takes `animation.selected.duration_ms` (default 160). |
| `shine` | A band of light sweeps across the chosen entry (650 ms) when the choice changes. |
| `bounce` | The highlight overshoots the new entry and springs back. Takes `animation.highlight.duration_ms`, or 420 ms when that is 0. |

The picture of all nine is in [`../docs/images/highlight-styles.png`](../docs/images/highlight-styles.png).

### Buttons and labels

A **button** is clickable and can be reached with Tab. A **label** is text and/or a picture placed
anywhere and is never clickable. At most 16 of each. Labels are drawn first, then buttons (a later
button is on top and wins when they overlap), all over the menu. Both fade in with the title.

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `rect` | Rect | required | Position and size. Everything inside is cut to it. |
| `text` | up to 200 characters, may hold `{time}` | none | The text, cut with `…` to fit. |
| `image` | a PNG or JPEG file | none | Shown left of the text, scaled to the height inside the box. With no text it is centred (button) or placed by `align` (label). |
| `font`, `size` | a listed family; 8-200 | required | Text font and size. |
| `color` | colour | required | Text colour. |
| `box` | box | button: required; label: none | The background. May have glass. |
| `focus_color`, `focus_box` | colour, box | button: required | The look while the button has the keyboard focus or the pointer is over it. May have glass. |
| `align` | `left`, `center`, `right` | label: required | Where the image and text sit inside the label. Buttons are always centred. |
| `action` | see below | button: required | What pressing it does. |

Button actions, as `"action": { "kind": ... }`:

| `kind` | Extra setting | What it does |
|---|---|---|
| `poweroff` | | Shuts the PC down. |
| `restart` | | Restarts the PC. |
| `firmware` | | Restarts into the firmware settings. Where the PC does not support it, the notice `Not supported by this PC` shows. |
| `boot` | `"title": "..."` | Starts the first menu entry with that title (any case, spaces around it ignored). The title is required (at most 200 characters). If no entry has it the notice `No menu entry is called "<title>"` shows. |
| `theme` | `"next": true` or `false` (default) | `true` switches to the next theme in the list; `false` opens the theme list. With no other theme the notice `There is no other theme on this drive` shows. |

Example, a glass Power off button in the top right corner:

```json
"buttons": [{
  "rect": { "x": {"pct": 100, "px": -190}, "y": {"pct": 0, "px": 24},
            "w": {"pct": 0, "px": 160},  "h": {"pct": 0, "px": 44} },
  "text": "Power off", "font": "DejaVu Sans", "size": 18, "color": "#ffffff",
  "box": { "color": "#ffffff", "opacity": 12, "radius": 22, "padding": 0,
           "glass": { "blur": 16, "tint": "#ffffff", "tint_opacity": 8, "shine": 40,
                      "border": "#ffffff", "border_opacity": 35 } },
  "focus_color": "#000000",
  "focus_box": { "color": "#ffffff", "opacity": 85, "radius": 22, "padding": 0 },
  "action": { "kind": "poweroff" }
}]
```

### Mouse pointer

`pointer` is optional. Without it, the pointer is on with the defaults. If you write a `pointer`
object, `enabled`, `color` and `size` are required.

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `enabled` | true/false | true | `false` turns the mouse off completely: no pointer, no hover, no clicks. The keyboard still works. |
| `style` | `arrow`, `dot`, `ring` | `arrow` | The pointer's shape. The arrow's tip, or the centre of a dot or ring, is the click point. Each has a thin black edge. |
| `color` | colour | white | The shape's colour. |
| `size` | 8-96 | 24 | Height of the arrow, or width of the dot or ring, in pixels. |
| `image` | a PNG or JPEG file or `null` | `null` | Used instead of `style`. Its longer side is `size` pixels and its top left corner is the click point. |

The pointer is drawn over everything. About 200 mm of mouse travel crosses the screen's width,
in both directions, whatever the screen's size; the speed cannot be set.

### Animation

Every setting is optional; leaving it out keeps the default, and the defaults are "off", so a
theme without them looks still. Times are in milliseconds. An easing is one of `linear`, `ease`,
`ease-in`, `ease-out`, `ease-in-out`, `ease-in-cubic`, `ease-out-cubic`, `ease-out-quint`,
`ease-out-back` (overshoots a little), or `"cubic-bezier(x1,y1,x2,y2)"` with x from 0 to 1 and y
from -2 to 3.

| Setting | Allowed | Default | What it does |
|---|---|---|---|
| `animation.speed` | 25-400 | 100 | Percent; 200 plays every animation, a live effect, an animated image and a video twice as fast |
| `animation.entrance.style` | `none`, `fade`, `rise`, `slide` | `none` | How the menu appears: fade in, fade in moving up, fade in moving right |
| `animation.entrance.duration_ms` | 0-10000 | 320 | Length for one item |
| `animation.entrance.stagger_ms` | 0-1000 | 45 | Delay between one item starting and the next |
| `animation.entrance.distance` | 0-1000 | 24 | Pixels moved by `rise` and `slide` |
| `animation.entrance.easing` | easing | `ease-out-cubic` | |
| `animation.highlight.duration_ms` | 0-10000 | 0 | Highlight glides to the new item; 0 jumps |
| `animation.highlight.easing` | easing | `ease-out-cubic` | |
| `animation.selected.icon_scale` | 100-200 | 100 | Percent the selected item's icon grows to |
| `animation.selected.duration_ms` | 0-10000 | 160 | How long the icon takes to grow (and the `pop` style) |
| `animation.selected.easing` | easing | `ease-out-cubic` | |
| `animation.idle.style` | `none`, `breathe` | `none` | The highlight's opacity slowly swells and fades |
| `animation.idle.period_ms` | 200-65535 | 2400 | One full breath |
| `animation.idle.amount` | 0-100 | 25 | Percent of opacity taken away at the faintest |
| `animation.exit.style` | `none`, `fade`, `zoom` | `none` | When an entry starts: the screen fades to black; `zoom` also grows the chosen icon |
| `animation.exit.duration_ms` | 0-10000 | 350 | |
| `animation.exit.easing` | easing | `ease-in-cubic` | |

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

## Video backgrounds

A video background is a looping, silent video as the theme's `background.image`. Nova Boot cannot
play MP4 files itself. The theme builder converts a video (MP4, WebM, M4V or MOV, at most 30 seconds)
into a `.nvid` file in the theme's `images` folder: one JPEG for every frame, in a small
container.

| Limit | Value |
|---|---|
| Length | 30 seconds (a hair over is allowed for rounding) |
| Frames | 1800 at most |
| Picture size | 3840 x 2160 at most |
| Frame rate | one frame every 17 ms (about 59 a second) from the builder; the container allows 1 to 1000 ms per frame |
| File size | 256 MB for the bootloader; the builder makes files of at most 240 MB |

The builder offers **1080p**, **1440p** and **4K** as the size to convert to (never larger than the
video itself). If the result would be over 240 MB it retries at lower JPEG quality and smaller sizes.
A video with fewer than 60 frames a second repeats frames, and a repeated frame costs no space.
Dimming (`background.dim`), `fit` and `color` work as for pictures, and `animation.speed` speeds it
up or slows it down. It loops for ever and is drawn at the speed of the clock, so frames are
skipped, not slowed, when drawing is too slow.

**Why the whole file is held in RAM.** Nova Boot reads the `.nvid` into memory once, and from then
on only decodes the one frame on screen, so playing never waits for the drive. Memory use is
therefore the file's size (up to 256 MB) plus one decoded frame (about 60 MB at 4K) plus the other
things the boot screen needs. If the PC does not have the memory, the theme still loads and the
background is the plain `color`; the reason goes to the serial port.

**File format.** Little endian. Version 1, `"NVID"`: width, height, delay in ms, frame count (each
a 32-bit number), then for every frame a 32-bit length and that many bytes of JPEG. A length of 0
repeats the frame before. Version 2, `"NVI2"`: the same, with a strip count (1 to 8) after the frame
count, and each frame holding that many length-and-JPEG pairs, one per horizontal strip. Strip `i`
holds the rows `i * height / strips` up to `(i + 1) * height / strips`. The first frame must have
every strip. The builder writes version 1 up to 1080 rows high and version 2 with 4 strips above
that, so the strips can be decoded on several cores at once.

## Frame rate and several cores

While something moves (an animation, a live effect, a video, `breathe`, or the pointer within
about a tenth of a second of moving), Nova Boot draws at most 60 frames a second: a frame that
takes less than 16 ms waits out the rest, and a slower frame is simply followed by the next. It
copies only the rows of the screen that changed. While nothing moves it checks the keyboard every
100 ms (every 30 ms with a mouse, so a click is not missed), and the countdown follows the clock,
however long frames take. Every 2 seconds of animation the average frame time is written to the
serial port. Keys never wait for an animation.

A moving background keeps drawing all the time; on slow graphics it may stutter, but the menu and
countdown keep working.

**Several cores.** When the firmware offers MP Services and at least 3 processors are enabled,
Nova Boot uses the other cores (up to 7) to decode a video frame's strips and to scale, dim and
draw a moving background in bands. Each core gets its own 17 MB of memory for this. It falls back to
drawing on one core, with the reason on the serial port, when:

- there are no MP Services, fewer than 2 other cores, or not enough memory for their areas;
- a core does not answer within 2 seconds (from then on one core does everything);
- a video's strips are not baseline JPEG, or a strip would need more than 16 MB to decode (the
  builder's files are fine). Then that video's strips are decoded one by one on the main core.

Glass, live effects and the menu itself are always drawn on the main core.

## Secure Boot

Nova Boot is not signed, so Secure Boot must be off. With it on, the firmware refuses to start
`nova-boot.efi`. Nova Boot does not change any Secure Boot setting.

## Escape hatch: hold a key

Hold or tap any key while the PC starts, until the menu appears. Nova Boot skips the theme and
shows the text menu with `Theme skipped (key held at startup)` and any `boot.conf` problems.
Press a key again to stop the countdown. Nothing is changed; the next start uses the theme again.

With `timeout = 0` the default entry starts before any key is read, so the escape hatch cannot
stop it. Use `timeout = 1` or more if you want to be able to.

## Hardware notes

- Nova Boot has been tried on one real PC and in QEMU (OVMF). The menu, themes and video
  backgrounds have run on the PC; the mouse, buttons and glass so far only in the virtual machine.
  Your firmware may differ, in particular in how it exposes the mouse and the extra cores, so try
  it from a USB stick before installing it.
- It needs a graphics output (GOP). It keeps the firmware's current screen mode when that is at
  least 1024 x 768, otherwise it picks the largest mode up to 1920 x 1080. It never picks a mode
  above 1920 x 1080 on its own, so a 4K video is only sharper on a screen the firmware already
  runs at 4K. Screens wider or taller than 8192 pixels are not used.
- The clock and the countdown use the CPU's time-stamp counter, checked against the firmware's
  timer at start. If the counter looks wrong, they use the time Nova Boot has waited instead.
- The mouse needs the firmware to offer a Simple Pointer or Absolute Pointer device. Some firmware
  only starts the USB devices it needs for the console; Nova Boot asks the USB devices that are
  there to start their drivers, which usually brings the mouse up.
- Nova Boot turns off the firmware's 5-minute watchdog while the menu waits.
- Windows, GRUB and other EFI programs are started as they are; Linux kernels are started through
  their EFI stub with an `initrd=` command line.

## Troubleshooting

Messages that matter are shown on the text menu. Everything else (theme problems, frame times, the
mouse, the cores) goes to the first serial port, which a virtual machine can capture and some PCs
expose; lines start with `nova-boot:`.

| What you see | Look at |
|---|---|
| The text menu, with `Theme "Default" not used: ...` | Read the reason. `theme.json could not be read`: the file is missing, over 1 MB, or not UTF-8 or UTF-16. `theme.json is not valid: <setting>: ...`: the named setting is wrong or missing (the theme builder lists these when it exports). `no usable font`: the menu's font did not load. |
| The text menu, with nothing about a theme | There is no `theme.json` in `\EFI\nova-boot\theme\` or `themes\<name>\`, or the folder is on another partition than `nova-boot.efi`. The theme is read from the same partition Nova Boot started from. |
| `Theme skipped (key held at startup)` | A key was held or tapped while starting. Start again without touching the keyboard. |
| `Theme not used: graphics mode could not be opened` or `graphics mode lost` | The firmware gave no usable graphics output, or lost it. The text menu works the same. |
| `Theme "X" not found, using another` | The theme named in `NovaTheme` is not on the drive, so another one was used. Shown on the text menu, or only on the serial port when a theme loaded. |
| The theme loads but an icon, background, font or video is missing | Only the serial port says which (`nova-boot: theme: <setting>: <why>`). Check the file name against the setting, that the file is in the folder, and its size limits. |
| The background does not move (a video) | The builder's `.nvid` file is not in the theme folder or `background.image` does not name it; the file is over 256 MB or breaks a limit above; or there was not enough free memory (the background is then the plain colour). Export again from the builder, which checks the video. |
| The video stutters | Convert it at 1080p instead of 1440p or 4K, or shorter. Check the serial log for `drawing on 1 core` or `decoded on 1 core`: with several cores it is smoother. A screen mode larger than the video's size costs time too, because the picture is scaled. Glass over a moving background also costs time. |
| The mouse does nothing | The theme has `pointer.enabled` false; or it is the text menu (no mouse there); or the firmware offers no pointer (the serial port says `nova-boot: pointer: <n> mouse, <m> absolute device(s)` when it finds one); or the pointer has not yet moved a few pixels (it is hidden until it has). Try the [hardware probe](#try-the-hardware-probe-on-your-pc), which shows whether the PC's firmware reports a mouse. In QEMU add a USB mouse or tablet. |
| A black screen | Restart and hold a key until the menu shows: that skips the theme. Then check the theme. If the text menu does not show either, the problem is not the theme. |
| Entries are missing, or `line N: ...` notices | A line of `boot.conf` is wrong: at most 5 notices are shown, then `... and N more problems in boot.conf`. A missing file only appears when you start the entry (`Could not start <title>: ...`, then back to the menu). |
| A button does nothing but show a notice | See the button actions table: `No menu entry is called ...`, `There is no other theme on this drive`, `Not supported by this PC`. |
| The PC will not start Nova Boot at all | Secure Boot is on (see above), or the firmware boot entry does not point at `\EFI\nova-boot\nova-boot.efi`. |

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
| `nova-core` | config, menu, pointer and kernel command line logic |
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
