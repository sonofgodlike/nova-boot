//! The live preview: draws a theme with nova-render, the same code the bootloader runs, so what the
//! window shows is what the boot screen shows.

use nova_render::anim::Animator;
use nova_render::assets::Assets;
use nova_render::canvas::Canvas;
use nova_render::scene::{Frame, MenuView, ViewEntry};
use crate::files::Picked;
use crate::problems::{check, plain};
use nova_render::theme::{Background, FontRef, Rgb, Theme, MAX_FONT_BYTES, MAX_IMAGE_BYTES};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use tauri::ipc::Response;
use tauri::Manager;

/// Largest preview width or height, so a bad request cannot ask for gigabytes.
pub const MAX_SIDE: u32 = 7680;

/// A theme problem the window can read, in plain words (see `problems.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewProblem {
    pub path: String,
    pub message: String,
}

fn whole(message: impl Into<String>) -> Vec<PreviewProblem> {
    vec![PreviewProblem { path: String::new(), message: message.into() }]
}

/// When a file the theme uses was last changed, so an edited image or font is loaded again.
#[derive(Debug, Clone, PartialEq)]
struct FileStamp {
    name: String,
    modified: Option<SystemTime>,
    len: Option<u64>,
}

/// Everything [`Assets::load`] depends on.
#[derive(Debug, Clone, PartialEq)]
struct AssetsKey {
    dir: PathBuf,
    fonts: Vec<FontRef>,
    background: Option<String>,
    icons: BTreeMap<String, String>,
    files: Vec<FileStamp>,
}

/// Everything [`Frame::new`] depends on.
#[derive(Debug, Clone, PartialEq)]
struct FrameKey {
    assets: AssetsKey,
    background: Background,
    width: u32,
    height: u32,
}

/// Decoded fonts and images and the scaled background of the last theme drawn, so moving an element
/// only draws again instead of decoding again.
#[derive(Default)]
pub struct PreviewCache {
    assets: Option<(AssetsKey, Assets)>,
    frame: Option<(FrameKey, Frame)>,
    out: Option<Canvas>,
    /// What went wrong loading the current assets: missing or broken fonts and images, which the
    /// preview (like the boot screen) leaves out.
    problems: Vec<PreviewProblem>,
    /// How many times assets were loaded and backgrounds scaled (for tests).
    loads: u32,
    frames: u32,
}

fn assets_key(theme: &Theme, dir: &Path) -> AssetsKey {
    let widgets: Vec<&String> = nova_render::assets::widget_images(theme).map(|(_, name)| name).collect();
    let names = theme.fonts.iter().map(|f| &f.file).chain(&theme.background.image).chain(theme.icons.values()).chain(widgets.iter().copied()).chain(&theme.pointer.image);
    let files = names
        .map(|name| {
            let meta = std::fs::metadata(dir.join(name)).ok();
            FileStamp {
                name: name.clone(),
                modified: meta.as_ref().and_then(|m| m.modified().ok()),
                len: meta.map(|m| m.len()),
            }
        })
        .collect();
    AssetsKey {
        dir: dir.to_path_buf(),
        fonts: theme.fonts.clone(),
        background: theme.background.image.clone(),
        icons: theme.icons.clone(),
        files,
    }
}

/// Reads `dir/name`, at most one byte past the largest file nova-render accepts so it can report the
/// size instead of this reading a huge file whole. `name` was checked by `validate` (relative, no "..").
pub(crate) fn read_file(dir: &Path, name: &str) -> Option<Vec<u8>> {
    let limit = MAX_IMAGE_BYTES.max(MAX_FONT_BYTES).max(nova_render::video::MAX_VIDEO_BYTES) as u64 + 1;
    let mut bytes = Vec::new();
    std::fs::File::open(dir.join(name)).ok()?.take(limit).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// XRGB pixels to the RGBA bytes a canvas `ImageData` takes.
fn rgba(c: &Canvas) -> Vec<u8> {
    let mut out = Vec::with_capacity(c.pixels.len() * 4 + 1);
    for &p in &c.pixels {
        out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
    }
    out
}

/// `c` at half its width and height (rounded down), each pixel the average of a 2x2 block, as
/// RGBA bytes: a quarter of the bytes to send while the preview plays.
fn rgba_half(c: &Canvas) -> Vec<u8> {
    let (w, h) = (c.width as usize / 2, c.height as usize / 2);
    let mut out = Vec::with_capacity(w * h * 4 + 1);
    let at = |x: usize, y: usize| c.pixels[y * c.width as usize + x];
    for y in 0..h {
        for x in 0..w {
            let px = [at(2 * x, 2 * y), at(2 * x + 1, 2 * y), at(2 * x, 2 * y + 1), at(2 * x + 1, 2 * y + 1)];
            let ch = |shift: u32| ((px.iter().map(|p| (p >> shift) & 0xff).sum::<u32>() + 2) / 4) as u8;
            out.extend_from_slice(&[ch(16), ch(8), ch(0), 255]);
        }
    }
    out
}

/// When the preview's menu appeared, its selection changed and an entry was launched, in real
/// milliseconds of any clock that only goes forward; `now` is the moment to draw (anim.rs `Animator`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionArgs {
    pub now: u64,
    pub shown_at: u64,
    pub selected_at: u64,
    pub from: usize,
    pub launched_at: Option<u64>,
}

/// One drawn preview frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// RGBA bytes, `width * height * 4` (half each way when drawn at half size).
    pub rgba: Vec<u8>,
    /// Whether the picture still changes on its own, so another frame is wanted (anim.rs `busy`).
    pub busy: bool,
}

/// Loads the theme's fonts and images into the cache unless the ones there are still current.
fn load_assets(cache: &mut PreviewCache, theme: &Theme, dir: &Path, key: &AssetsKey) {
    if cache.assets.as_ref().is_none_or(|(k, _)| k != key) {
        cache.assets = None;
        cache.frame = None;
        let (loaded, problems) = Assets::load(theme, &|name: &str| read_file(dir, name));
        cache.assets = Some((key.clone(), loaded));
        cache.problems = problems.into_iter().map(plain).collect();
        cache.loads += 1;
    }
}

/// A text to measure: what a title, countdown or hint shows, in its font and size.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TextItem {
    pub font: String,
    pub size: u16,
    pub text: String,
}

/// `[width, height]` of each item as nova-render measures it (`text::measure`) with the theme's
/// fonts, so the window outlines and hit-tests text exactly where the preview draws it.
pub fn measure_texts(cache: &mut PreviewCache, theme_json: &str, dir: &Path, items: &[TextItem]) -> Result<Vec<[i32; 2]>, Vec<PreviewProblem>> {
    let theme = check(theme_json)?;
    let key = assets_key(&theme, dir);
    load_assets(cache, &theme, dir, &key);
    let (_, assets) = cache.assets.as_ref().expect("assets were just loaded");
    Ok(items.iter().map(|i| nova_render::text::measure(assets, &i.font, i.size, &i.text).into()).collect())
}

/// Draws `theme_json` with its files read from `dir`. Files that are missing or broken are left out,
/// as the bootloader leaves them out; a theme that does not parse or validate gives its problems.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn render(
    cache: &mut PreviewCache,
    theme_json: &str,
    dir: &Path,
    entries: &[ViewEntry],
    selected: usize,
    countdown: Option<u32>,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, Vec<PreviewProblem>> {
    render_at(cache, theme_json, dir, entries, selected, countdown, width, height, None, None, false).map(|r| r.rgba)
}

/// Where the preview draws the mouse pointer: the middle of the menu, when the theme has the pointer on.
fn preview_pointer(theme: &Theme, width: u32, height: u32) -> Option<(i32, i32)> {
    let m = nova_render::layout::rect_px(&theme.menu.rect, width, height);
    theme.pointer.enabled.then(|| (m.x.saturating_add(m.w / 2), m.y.saturating_add(m.h / 2)))
}

/// [`render`] at a moment of the animations (`motion`; `None` draws the settled, still screen),
/// with `clock` (hour, minute) where a text holds `{time}`, and at half size when `half`.
#[allow(clippy::too_many_arguments)]
pub fn render_at(
    cache: &mut PreviewCache,
    theme_json: &str,
    dir: &Path,
    entries: &[ViewEntry],
    selected: usize,
    countdown: Option<u32>,
    width: u32,
    height: u32,
    motion: Option<MotionArgs>,
    clock: Option<(u8, u8)>,
    half: bool,
) -> Result<Rendered, Vec<PreviewProblem>> {
    render_with_pointer(cache, theme_json, dir, entries, selected, countdown, width, height, motion, clock, half, false)
}

/// [`render_at`], also drawing the mouse pointer in the middle of the menu when `pointer` is set and
/// the theme has it on (what the window shows; the exported picture and the boot screen draw it only
/// where the mouse is).
#[allow(clippy::too_many_arguments)]
pub fn render_with_pointer(
    cache: &mut PreviewCache,
    theme_json: &str,
    dir: &Path,
    entries: &[ViewEntry],
    selected: usize,
    countdown: Option<u32>,
    width: u32,
    height: u32,
    motion: Option<MotionArgs>,
    clock: Option<(u8, u8)>,
    half: bool,
    pointer: bool,
) -> Result<Rendered, Vec<PreviewProblem>> {
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return Err(whole(format!("preview size {width}x{height} must be 1 to {MAX_SIDE} pixels each way")));
    }
    let theme = check(theme_json)?;

    let key = assets_key(&theme, dir);
    load_assets(cache, &theme, dir, &key);
    let PreviewCache { assets, frame, out, frames, .. } = cache;
    let (_, assets) = assets.as_ref().expect("assets were just loaded");

    let key = FrameKey { assets: key, background: theme.background.clone(), width, height };
    if frame.as_ref().is_none_or(|(k, _)| *k != key) {
        *frame = Some((key, Frame::new(&theme, assets, width, height)));
        *frames += 1;
    }
    let (_, frame) = frame.as_ref().expect("frame was just made");

    let out = out.get_or_insert_with(|| Canvas::new(0, 0, Rgb(0, 0, 0)));
    let animator = motion.map(|m| Animator { shown_at: m.shown_at, selected, from: m.from, selected_at: m.selected_at, launched_at: m.launched_at });
    let pose = animator.zip(motion).map(|(a, m)| a.pose(&theme, m.now));
    let view = MenuView { entries, selected, countdown, pose: pose.as_ref(), clock, focus: Default::default(), hover: None, pointer: preview_pointer(&theme, width, height).filter(|_| pointer) };
    frame.render(&theme, assets, &view, out);
    let clip = theme.background.image.as_deref().is_some_and(|name| assets.moves(name));
    let busy = animator.zip(motion).is_some_and(|(a, m)| a.busy(&theme, clip, entries.len(), m.now));
    let rgba = if half && out.width >= 2 && out.height >= 2 { rgba_half(out) } else { rgba(out) };
    Ok(Rendered { rgba, busy })
}

/// The preview frame as raw RGBA bytes, `width * height * 4` (half each way when `half`), then one
/// byte: 1 while the picture still changes on its own, else 0. `theme_dir` must be a folder the user
/// picked or the app's working folder for the theme; without it the theme's files are looked up
/// among the app's bundled files (the default font).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn render_preview(
    app: tauri::AppHandle,
    picked: tauri::State<'_, Mutex<Picked>>,
    cache: tauri::State<'_, Mutex<PreviewCache>>,
    theme_json: String,
    theme_dir: Option<String>,
    entries: Vec<ViewEntry>,
    selected: usize,
    countdown: Option<u32>,
    width: u32,
    height: u32,
    motion: Option<MotionArgs>,
    clock: Option<(u8, u8)>,
    half: Option<bool>,
) -> Result<Response, Vec<PreviewProblem>> {
    let dir = self::theme_dir(&app, &picked, theme_dir)?;
    // A new theme's working folder is in use while it is previewed: keep other copies of the app from clearing it.
    crate::files::keep_in_use(&app, &dir);
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    let result = catch_unwind(AssertUnwindSafe(|| {
        render_with_pointer(&mut cache, &theme_json, &dir, &entries, selected, countdown, width, height, motion, clock, half.unwrap_or(false), true)
    }));
    match result {
        Ok(r) => r.map(|mut r| {
            r.rgba.push(r.busy as u8);
            Response::new(r.rgba)
        }),
        Err(_) => {
            // A decoder panicked on a broken file: forget whatever it left half-built.
            *cache = PreviewCache::default();
            Err(whole("the preview failed on one of this theme's files; check its fonts and images"))
        }
    }
}

/// The app's bundled files (the default font and its licence).
pub(crate) fn resources(app: &tauri::AppHandle) -> Result<PathBuf, Vec<PreviewProblem>> {
    app.path()
        .resolve("resources", tauri::path::BaseDirectory::Resource)
        .map_err(|e| whole(format!("cannot find the app's bundled files: {e}")))
}

/// The theme's folder (only one the user picked, or the app's working folder), or the app's
/// bundled files without one.
fn theme_dir(app: &tauri::AppHandle, picked: &Mutex<Picked>, theme_dir: Option<String>) -> Result<PathBuf, Vec<PreviewProblem>> {
    match theme_dir {
        Some(d) => picked.lock().unwrap_or_else(|e| e.into_inner()).folder(&d).map_err(whole),
        None => resources(app),
    }
}

/// What went wrong loading the fonts and images of the theme last drawn or measured.
#[tauri::command]
pub async fn preview_problems(cache: tauri::State<'_, Mutex<PreviewCache>>) -> Result<Vec<PreviewProblem>, ()> {
    Ok(cache.lock().unwrap_or_else(|e| e.into_inner()).problems.clone())
}

/// `[width, height]` of each text as the preview draws it; see [`measure_texts`].
#[tauri::command]
pub async fn measure_preview_text(
    app: tauri::AppHandle,
    picked: tauri::State<'_, Mutex<Picked>>,
    cache: tauri::State<'_, Mutex<PreviewCache>>,
    theme_json: String,
    theme_dir: Option<String>,
    items: Vec<TextItem>,
) -> Result<Vec<[i32; 2]>, Vec<PreviewProblem>> {
    let dir = self::theme_dir(&app, &picked, theme_dir)?;
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    match catch_unwind(AssertUnwindSafe(|| measure_texts(&mut cache, &theme_json, &dir, &items))) {
        Ok(r) => r,
        Err(_) => {
            *cache = PreviewCache::default();
            Err(whole("measuring text failed on one of this theme's fonts; check its fonts"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_render::scene::ViewEntry;
    use std::path::{Path, PathBuf};

    fn basic_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bootloader/tests/themes/basic")
    }

    fn entries() -> Vec<ViewEntry> {
        vec![ViewEntry { title: "Windows".into(), icon: Some("windows".into()) }]
    }

    #[test]
    fn render_preview_size() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut cache = PreviewCache::default();
        let px = render(&mut cache, &json, &dir, &entries(), 0, Some(5), 320, 180).unwrap();
        assert_eq!(px.len(), 320 * 180 * 4);

        let err = render(&mut cache, "not json", &dir, &entries(), 0, None, 320, 180).unwrap_err();
        assert!(!err.is_empty());
        let wrong_type = json.replace("\"size\": 12", "\"size\": \"big\"");
        let err = render(&mut cache, &wrong_type, &dir, &entries(), 0, None, 320, 180).unwrap_err();
        assert_eq!(err[0].path, "menu.size");
    }

    #[test]
    fn preview_shows_the_pointer_at_the_menu_centre_when_on() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut theme: serde_json::Value = serde_json::from_str(&json).unwrap();
        let mut cache = PreviewCache::default();
        let mut draw = |enabled: bool| {
            theme["pointer"] = serde_json::json!({ "enabled": enabled, "style": "dot", "color": "#ff0000", "size": 16 });
            let rendered = render_with_pointer(&mut cache, &theme.to_string(), &dir, &entries(), 0, None, 320, 180, None, None, false, true).unwrap();
            rendered.rgba
        };
        let (on, off) = (draw(true), draw(false));
        assert_ne!(on, off);
        // Without asking for the pointer (render_at: exports, golden tests) it is never drawn.
        let plain = render(&mut cache, &theme.to_string(), &dir, &entries(), 0, None, 320, 180).unwrap();
        assert_eq!(plain, off);
        // The menu is at 30% / 30%, 40% x 45%: its middle is (160, 94) at 320 x 180, a red dot.
        let at = |px: &[u8], x: usize, y: usize| px[(y * 320 + x) * 4..(y * 320 + x) * 4 + 3].to_vec();
        assert_eq!(at(&on, 160, 94), [255, 0, 0]);
        assert_ne!(at(&off, 160, 94), [255, 0, 0]);
    }

    #[test]
    fn cache_reuses_assets_and_frame() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut cache = PreviewCache::default();
        let first = render(&mut cache, &json, &dir, &entries(), 0, None, 160, 90).unwrap();
        // Moving the menu or picking another entry only draws again.
        let moved = json.replace("\"y\": { \"pct\": 30.0", "\"y\": { \"pct\": 10.0");
        assert_ne!(moved, json);
        let other = render(&mut cache, &moved, &dir, &entries(), 1, None, 160, 90).unwrap();
        assert_ne!(first, other);
        assert_eq!((cache.loads, cache.frames), (1, 1));
        // Another size scales the background again but keeps the decoded files.
        render(&mut cache, &json, &dir, &entries(), 0, None, 128, 80).unwrap();
        assert_eq!((cache.loads, cache.frames), (1, 2));
        // A background setting scales again; another file name loads again.
        render(&mut cache, &json.replace("\"dim\": 20", "\"dim\": 50"), &dir, &entries(), 0, None, 128, 80).unwrap();
        assert_eq!((cache.loads, cache.frames), (1, 3));
        render(&mut cache, &json.replace("reboot.png", "firmware.png"), &dir, &entries(), 0, None, 128, 80).unwrap();
        assert_eq!((cache.loads, cache.frames), (2, 4));
        // Same as the very first request again: same pixels as then.
        assert_eq!(render(&mut cache, &json, &dir, &entries(), 0, None, 160, 90).unwrap(), first);
    }

    #[test]
    fn cache_notices_a_changed_file() {
        let src = basic_dir();
        let dir = std::env::temp_dir().join(format!("theme-builder-preview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["theme.json", "DejaVuSans.ttf", "background.png", "firmware.png", "reboot.png"] {
            std::fs::copy(src.join(f), dir.join(f)).unwrap();
        }
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut cache = PreviewCache::default();
        let before = render(&mut cache, &json, &dir, &entries(), 0, None, 160, 90).unwrap();
        // The background is replaced by a different image of another size.
        std::fs::copy(src.join("reboot.png"), dir.join("background.png")).unwrap();
        let after = render(&mut cache, &json, &dir, &entries(), 0, None, 160, 90).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(cache.loads, 2);
        assert_ne!(before, after);
    }

    /// The text sizes the window outlines and hit-tests with are nova-render's own.
    #[test]
    fn measure_matches_nova_render() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let theme = nova_render::theme::parse_theme(&json).unwrap();
        let (assets, _) = Assets::load(&theme, &|n: &str| read_file(&dir, n));
        let family = theme.fonts[0].family.clone();
        let items: Vec<TextItem> = [(12, "Choose a system"), (100, "Starting in 5 s"), (200, "Wide WWW text"), (8, "")]
            .map(|(size, text)| TextItem { font: family.clone(), size, text: text.into() })
            .into();
        let mut cache = PreviewCache::default();
        render(&mut cache, &json, &dir, &entries(), 0, Some(5), 160, 90).unwrap();
        let got = measure_texts(&mut cache, &json, &dir, &items).unwrap();
        let want: Vec<[i32; 2]> = items.iter().map(|i| nova_render::text::measure(&assets, &i.font, i.size, &i.text).into()).collect();
        assert_eq!(got, want);
        assert!(got[1][0] > 0 && got[1][1] > 0);
        // It shares the preview's decoded fonts.
        assert_eq!(cache.loads, 1);
        // An unknown font measures as nothing, as nova-render draws nothing.
        let none = measure_texts(&mut cache, &json, &dir, &[TextItem { font: "Nope".into(), size: 20, text: "x".into() }]).unwrap();
        assert_eq!(none, [[0, 0]]);
        assert!(measure_texts(&mut cache, "not json", &dir, &items).is_err());
    }

    /// A missing or broken font or image is left out of the picture, as on the boot screen, and
    /// kept as a problem for the window to list.
    #[test]
    fn asset_problems_are_kept() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut cache = PreviewCache::default();
        render(&mut cache, &json, &dir, &entries(), 0, None, 160, 90).unwrap();
        assert_eq!(cache.problems, []);
        let broken = json.replace("reboot.png", "nope.png").replace("\"firmware.png\"", "\"DejaVu-LICENSE.txt\"");
        render(&mut cache, &broken, &dir, &entries(), 0, None, 160, 90).unwrap();
        let got: Vec<(&str, &str)> = cache.problems.iter().map(|p| (p.path.as_str(), p.message.as_str())).collect();
        assert_eq!(
            got,
            [
                ("icons.firmware", "image \"DejaVu-LICENSE.txt\" is damaged or not a PNG or JPEG file"),
                ("icons.reboot", "image file \"nope.png\" not found"),
            ]
        );
        // Fixed again: the list empties.
        render(&mut cache, &json, &dir, &entries(), 0, None, 160, 90).unwrap();
        assert_eq!(cache.problems, []);
    }

    #[test]
    fn bad_size_is_a_problem() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut cache = PreviewCache::default();
        for (w, h) in [(0, 10), (10, 0), (MAX_SIDE + 1, 10)] {
            assert!(render(&mut cache, &json, &dir, &entries(), 0, None, w, h).is_err(), "{w}x{h}");
        }
    }

    /// `cargo test --release -- --ignored --nocapture cached_render_time`
    #[test]
    #[ignore]
    fn cached_render_time() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut cache = PreviewCache::default();
        let four = [("CachyOS", "cachyos"), ("Windows Boot Manager", "windows"), ("Firmware settings", "firmware"), ("Reboot", "reboot")]
            .map(|(t, i)| ViewEntry { title: t.into(), icon: Some(i.into()) });
        let t0 = std::time::Instant::now();
        render(&mut cache, &json, &dir, &four, 0, Some(5), 1600, 900).unwrap();
        let first = t0.elapsed();
        let runs = 20;
        let t1 = std::time::Instant::now();
        for i in 0..runs {
            render(&mut cache, &json, &dir, &four, i % 4, Some(5), 1600, 900).unwrap();
        }
        println!("1600x900: first {:?}, cached {:?} per render", first, t1.elapsed() / runs as u32);
        // While playing: a live background and an entrance, at full and half size.
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        v["background"]["effect"] = serde_json::json!({ "kind": "starfield", "density": 100 });
        v["animation"]["entrance"] = serde_json::json!({ "style": "rise", "duration_ms": 10000 });
        let anim = v.to_string();
        for half in [false, true] {
            let t = std::time::Instant::now();
            for i in 0..runs {
                let m = MotionArgs { now: i as u64 * 33, ..MotionArgs::default() };
                render_at(&mut cache, &anim, &dir, &four, 0, Some(5), 1600, 900, Some(m), None, half).unwrap();
            }
            println!("1600x900 playing, half {half}: {:?} per frame", t.elapsed() / runs as u32);
        }
    }

    fn motion(now: u64, from: usize, selected_at: u64, launched_at: Option<u64>) -> Option<MotionArgs> {
        Some(MotionArgs { now, shown_at: 0, selected_at, from, launched_at })
    }

    /// The animated preview draws what nova-render draws for the same pose, and says whether more
    /// frames are needed.
    #[test]
    fn render_at_follows_the_animation() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        v["animation"] = serde_json::json!({ "entrance": { "style": "fade", "duration_ms": 200, "stagger_ms": 0 }, "highlight": { "duration_ms": 100 },
                                             "exit": { "style": "fade", "duration_ms": 100 } });
        let anim = v.to_string();
        let four: Vec<ViewEntry> = ["A", "B", "C", "D"].map(|t| ViewEntry { title: t.into(), icon: None }).into();
        let mut cache = PreviewCache::default();
        let still = render(&mut cache, &anim, &dir, &four, 1, Some(5), 160, 90).unwrap();
        let at = |cache: &mut PreviewCache, m| render_at(cache, &anim, &dir, &four, 1, Some(5), 160, 90, m, None, false).unwrap();
        let start = at(&mut cache, motion(0, 1, 0, None));
        assert!(start.busy && start.rgba != still);
        let settled = at(&mut cache, motion(5000, 1, 0, None));
        assert!(!settled.busy && settled.rgba == still);
        // A selection change glides, then settles.
        let gliding = at(&mut cache, motion(5050, 0, 5000, None));
        assert!(gliding.busy && gliding.rgba != still);
        assert!(!at(&mut cache, motion(5100, 0, 5000, None)).busy);
        // Launch: busy until the exit is done, then black.
        assert!(at(&mut cache, motion(6050, 1, 0, Some(6000))).busy);
        let done = at(&mut cache, motion(6100, 1, 0, Some(6000)));
        assert!(!done.busy && done.rgba.chunks(4).all(|p| p == [0, 0, 0, 255]));
        // Without animations nothing is ever busy, and a pose draws the still screen.
        let plain = render_at(&mut cache, &json, &dir, &four, 1, Some(5), 160, 90, motion(0, 3, 0, None), None, false).unwrap();
        assert!(!plain.busy && plain.rgba == render(&mut cache, &json, &dir, &four, 1, Some(5), 160, 90).unwrap());
        // A live background is always busy.
        v["background"]["effect"] = serde_json::json!({ "kind": "snow" });
        let snow = render_at(&mut cache, &v.to_string(), &dir, &four, 1, Some(5), 160, 90, motion(99_999, 1, 0, None), None, false).unwrap();
        assert!(snow.busy);
    }

    #[test]
    fn half_size_averages_blocks() {
        let dir = basic_dir();
        let json = std::fs::read_to_string(dir.join("theme.json")).unwrap();
        let mut cache = PreviewCache::default();
        let full = render_at(&mut cache, &json, &dir, &entries(), 0, None, 161, 91, motion(0, 0, 0, None), None, false).unwrap().rgba;
        let half = render_at(&mut cache, &json, &dir, &entries(), 0, None, 161, 91, motion(0, 0, 0, None), None, true).unwrap().rgba;
        assert_eq!((full.len(), half.len()), (161 * 91 * 4, 80 * 45 * 4));
        let px = |x: usize, y: usize, c: usize| full[(y * 161 + x) * 4 + c] as u32;
        for (x, y) in [(0, 0), (40, 20), (79, 44)] {
            for c in 0..3 {
                let want = (px(2 * x, 2 * y, c) + px(2 * x + 1, 2 * y, c) + px(2 * x, 2 * y + 1, c) + px(2 * x + 1, 2 * y + 1, c) + 2) / 4;
                assert_eq!(half[(y * 80 + x) * 4 + c] as u32, want);
            }
        }
        let mut c = Canvas::new(4, 2, Rgb(10, 20, 30));
        c.pixels[1] = 0x00_0e_18_22;
        assert_eq!(rgba_half(&c)[..4], [11, 21, 31, 255]);
    }

    #[test]
    fn rgba_order() {
        let c = Canvas::new(2, 1, Rgb(0x11, 0x22, 0x33));
        assert_eq!(rgba(&c), [0x11, 0x22, 0x33, 255, 0x11, 0x22, 0x33, 255]);
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)).unwrap()
    }

    /// tests/fixtures/default-theme.json is `defaultTheme("background.png")` from model.ts (Vitest
    /// keeps it in sync), so this checks the TypeScript model against nova-render's format.
    #[test]
    fn default_theme_from_model_ts_is_valid() {
        use nova_render::theme::{parse_theme, validate, Align, Fit, MenuLayout, Rgb};
        let json = fixture("default-theme.json");
        let t = parse_theme(&json).unwrap_or_else(|p| panic!("{p:?}"));
        assert!(validate(&t).is_empty());
        assert_eq!(t.background.fit, Fit::Fill);
        assert_eq!(t.menu.layout, MenuLayout::List);
        assert_eq!(t.title.as_ref().unwrap().align, Align::Center);
        assert_eq!(t.menu.highlight.color, Rgb(255, 255, 255));
        assert!(t.menu.panel.is_none() && t.hint.is_none());
        // Every field model.ts writes is one theme.rs reads back: nothing is dropped as unknown.
        // (Numbers compared as f64: Rust writes `50.0` where JavaScript writes `50`.)
        fn norm(v: serde_json::Value) -> serde_json::Value {
            use serde_json::Value;
            match v {
                Value::Number(n) => Value::from(n.as_f64().unwrap()),
                Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
                Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, norm(v))).collect()),
                v => v,
            }
        }
        let back = norm(serde_json::to_value(&t).unwrap());
        assert_eq!(back, norm(serde_json::from_str(&json).unwrap()));
    }

    #[test]
    fn default_theme_renders_with_bundled_font() {
        let json = fixture("default-theme.json");
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        let mut cache = PreviewCache::default();
        // No background.png there: the fallback colour (black) shows, the text still draws in white.
        let px = render(&mut cache, &json, &resources, &entries(), 0, Some(5), 320, 180).unwrap();
        assert!(px.chunks(4).any(|p| p[..3] == [255, 255, 255]));
    }

    #[test]
    fn limits_in_model_ts_match_theme_rs() {
        use nova_render::theme::*;
        let l: serde_json::Value = serde_json::from_str(&fixture("limits.json")).unwrap();
        assert_eq!(l["iconClasses"], serde_json::json!(ICON_CLASSES));
        assert_eq!(l["maxFonts"], MAX_FONTS);
        assert_eq!(l["minText"], MIN_TEXT);
        assert_eq!(l["maxText"], MAX_TEXT);
        assert_eq!(l["maxImageW"], MAX_IMAGE_W);
        assert_eq!(l["maxImageH"], MAX_IMAGE_H);
        assert_eq!(l["maxImageBytes"], MAX_IMAGE_BYTES);
        assert_eq!(l["maxFontBytes"], MAX_FONT_BYTES);
        assert_eq!(l.as_object().unwrap().len(), 8);
    }

    /// editor.ts `placeItems` (written by Vitest to placements.json) places menu items where
    /// layout.rs does, so a click picks the entry drawn under it.
    #[test]
    fn placements_in_editor_ts_match_layout_rs() {
        use nova_render::layout::{menu_items, rect_px};
        let cases: Vec<serde_json::Value> = serde_json::from_str(&fixture("placements.json")).unwrap();
        assert_eq!(cases.len(), 12);
        for c in cases {
            let t = nova_render::theme::parse_theme(&c["theme"].to_string()).unwrap();
            let (w, h) = (c["size"][0].as_u64().unwrap() as u32, c["size"][1].as_u64().unwrap() as u32);
            let m = rect_px(&t.menu.rect, w, h);
            let p = t.menu.panel.as_ref().map_or(0, |p| p.padding as i32);
            let area = nova_render::canvas::PxRect { x: m.x + p, y: m.y + p, w: m.w - 2 * p, h: m.h - 2 * p };
            let (rects, first) = menu_items(&t.menu, area, c["count"].as_u64().unwrap() as usize, c["selected"].as_u64().unwrap() as usize);
            let want: Vec<serde_json::Value> = rects.iter().map(|r| serde_json::json!({ "x": r.x, "y": r.y, "w": r.w, "h": r.h })).collect();
            assert_eq!(c["placed"]["rects"], serde_json::Value::from(want), "{c}");
            assert_eq!(c["placed"]["first"], first);
        }
    }

    /// Every preset look in presets.ts (written by Vitest to presets.json) is a theme nova-render
    /// accepts and draws with the bundled font.
    #[test]
    fn presets_from_presets_ts_are_valid() {
        let themes: Vec<serde_json::Value> = serde_json::from_str(&fixture("presets.json")).unwrap();
        assert!(themes.len() >= 5);
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        let mut cache = PreviewCache::default();
        for t in themes {
            let json = t.to_string();
            nova_render::theme::parse_theme(&json).unwrap_or_else(|p| panic!("{p:?}"));
            let m = Some(MotionArgs { now: 250, ..MotionArgs::default() });
            render_at(&mut cache, &json, &resources, &entries(), 0, Some(5), 320, 180, m, Some((7, 5)), false).unwrap();
        }
    }

    /// MOTION_LIMITS and EASINGS in model.ts are motion.rs' (written by Vitest to motion-limits.json).
    #[test]
    fn motion_limits_in_model_ts_match_motion_rs() {
        use nova_render::motion::*;
        let l: serde_json::Value = serde_json::from_str(&fixture("motion-limits.json")).unwrap();
        assert_eq!(l["minSpeed"], MIN_SPEED);
        assert_eq!(l["maxSpeed"], MAX_SPEED);
        assert_eq!(l["maxDurationMs"], MAX_DURATION_MS);
        assert_eq!(l["maxStaggerMs"], MAX_STAGGER_MS);
        assert_eq!(l["maxDistance"], MAX_DISTANCE);
        assert_eq!(l["minPeriodMs"], MIN_PERIOD_MS);
        assert_eq!(l["maxPeriodMs"], u16::MAX);
        assert_eq!(l["maxIconScale"], MAX_ICON_SCALE);
        assert_eq!(l["maxEffectColors"], MAX_EFFECT_COLORS);
        assert_eq!(l["maxColumns"], MAX_COLUMNS);
        let easings = l["easings"].as_object().unwrap();
        assert_eq!(easings.len(), EASINGS.len());
        for (name, p) in EASINGS {
            assert_eq!(easings[name], serde_json::json!(p), "{name}");
        }
        assert_eq!(l.as_object().unwrap().len(), 11);
    }
}
