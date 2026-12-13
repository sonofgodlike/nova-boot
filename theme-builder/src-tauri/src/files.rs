//! Theme folders: new, open, save, add files, export.
//!
//! The theme folder is the project: `theme.json` plus every image and font it names. Every path from
//! the window goes through [`check_path`], and only folders and files the user picked in one of the
//! app's own dialogs ([`pick`]), files inside those folders, and the app's own working folders are
//! read or written ([`Picked`]).
//!
//! Writing never deletes: files a theme no longer names stay where they are. A file that would be
//! replaced by a different one is listed for the window to ask about first, and every file is
//! written to a temporary name and then renamed over the old one, so a failed write leaves the old
//! file whole and a file is never copied onto itself.

use crate::preview::{read_file, resources, PreviewProblem};
use crate::problems::{check, plain, repair, DEFAULT_THEME};
use nova_render::assets::{decode_image, Assets};
use nova_render::canvas::Canvas;
use nova_render::scene::{Focus, Frame, Hit, MenuView, ViewEntry};
use nova_core::text::decode_text;
use nova_render::theme::{fat_can_hold, is_reserved_name, Rgb, Theme, ICON_CLASSES, MAX_FONT_BYTES, MAX_IMAGE_BYTES, MAX_THEME_BYTES};
use serde::Serialize;
use serde_json::Value;
use std::io::{Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

pub const THEME_FILE: &str = "theme.json";
/// The bundled font's licence, copied next to the font wherever the font goes.
pub const LICENCE: &str = "DejaVu-LICENSE.txt";
/// File in a working folder whose time says the folder is in use.
pub const WORKING_MARKER: &str = ".in-use";
const DEFAULT_FONT_FILE: &str = "DejaVuSans.ttf";
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg"];
/// A background may also be a GIF, which is converted to an animated PNG when it is added.
const BACKGROUND_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif"];
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm", "m4v", "mov"];
/// The biggest video file the app will take to convert.
const MAX_SOURCE_VIDEO_BYTES: u64 = 500 * 1024 * 1024;
const FONT_EXTENSIONS: &[&str] = &["ttf", "otf"];

/// Refuses UNC and device paths (`\\server`, `//server`, `\\?\`, `\\.\`, `\??\`) and relative paths.
/// Opening a UNC path makes Windows authenticate to that server, which leaks the user's NTLM hash,
/// so this runs before anything touches the file system.
pub fn check_path(path: &str) -> Result<PathBuf, String> {
    let sep = |c: char| c == '\\' || c == '/';
    let mut chars = path.chars();
    let doubled = matches!((chars.next(), chars.next()), (Some(a), Some(b)) if sep(a) && sep(b));
    if doubled || path.starts_with(r"\??\") {
        return Err(format!("{path} is a network or device path, which the app does not open"));
    }
    if !Path::new(path).is_absolute() {
        return Err(format!("{path} is not a full path"));
    }
    Ok(PathBuf::from(path))
}

/// No `.` or `..` parts, so `starts_with` really means "inside".
fn plain_parts(p: &Path) -> bool {
    !p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir))
}

/// The folders and files the user picked in the app's dialogs, and the app's own working folders.
/// Only these, and files inside the folders, are read or written.
#[derive(Default)]
pub struct Picked {
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Picked {
    pub fn add_folder(&mut self, p: PathBuf) {
        if !self.folders.contains(&p) {
            self.folders.push(p);
        }
    }

    pub fn add_file(&mut self, p: PathBuf) {
        if !self.files.contains(&p) {
            self.files.push(p);
        }
    }

    fn in_folder(&self, p: &Path) -> bool {
        plain_parts(p) && self.folders.iter().any(|f| p.starts_with(f))
    }

    fn refused(p: &str) -> String {
        format!("{p} was not chosen in one of the app's dialogs, so the app does not use it")
    }

    /// `p` if it is a picked folder or inside one.
    pub fn folder(&self, p: &str) -> Result<PathBuf, String> {
        let path = check_path(p)?;
        if self.in_folder(&path) {
            Ok(path)
        } else {
            Err(Self::refused(p))
        }
    }

    /// `p` if it is a picked file or inside a picked folder.
    pub fn file(&self, p: &str) -> Result<PathBuf, String> {
        let path = check_path(p)?;
        if self.files.contains(&path) || self.in_folder(&path) {
            Ok(path)
        } else {
            Err(Self::refused(p))
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTheme {
    pub dir: String,
    pub theme_json: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub dir: String,
    /// The theme to edit: the file as it is when valid, otherwise with every wrong value replaced by
    /// a stand-in. `None` when the file is not a JSON object at all (see `problems`).
    pub theme_json: Option<String>,
    /// theme.json as it is on disk.
    pub original_json: String,
    /// What was wrong in theme.json (and replaced in `theme_json`); empty when nothing was.
    pub problems: Vec<PreviewProblem>,
}

/// A file copied into a theme folder: its name there, and for a font the name from its name table.
#[derive(Debug, Serialize, PartialEq)]
pub struct AddedFile {
    pub file: String,
    pub family: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportResult {
    /// Written. `missing`: files the theme names that were not in its folder, so were not copied.
    Done { missing: Vec<String> },
    /// Files in the target that would be replaced; nothing was written. Ask, then call again with
    /// `overwrite`.
    NeedsConfirm { existing: Vec<String> },
    /// Why the theme was not exported; nothing was written.
    Invalid { problems: Vec<PreviewProblem> },
}

fn display(p: &Path) -> String {
    p.display().to_string()
}

fn has_extension(p: &Path, extensions: &[&str]) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn file_name(p: &Path) -> Result<&str, String> {
    p.file_name().and_then(|n| n.to_str()).ok_or_else(|| format!("{} has no usable file name", display(p)))
}

/// The whole file, refused when larger than `limit`.
fn read_limited(p: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let name = display(p);
    let mut bytes = Vec::new();
    std::fs::File::open(p)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read {name}: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{name} is too large: at most {} MB", limit >> 20));
    }
    Ok(bytes)
}

/// Checks that `bytes` are an image nova-render can show.
fn check_image(name: &str, bytes: &[u8]) -> Result<(), String> {
    match catch_unwind(|| decode_image(bytes)) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) if e.starts_with("image is ") || e.starts_with("file is ") => Err(format!("{name} cannot be used: {e}")),
        _ => Err(format!("{name} is damaged or not a PNG or JPEG image")),
    }
}

/// The font's name from its name table (full name, so a bold face differs from the regular one).
fn font_name(name: &str, bytes: &[u8]) -> Result<Option<String>, String> {
    match catch_unwind(|| fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())) {
        Ok(Ok(font)) => Ok(font.name().map(|n| n.trim().to_string()).filter(|n| !n.is_empty())),
        _ => Err(format!("{name} is damaged or not a TrueType or OpenType font")),
    }
}

/// `path` relative to `dir` with `/` separators, if it is inside `dir`.
fn relative_name(dir: &Path, path: &Path) -> Option<String> {
    if !plain_parts(path) {
        return None;
    }
    let rel = path.strip_prefix(dir).ok()?;
    let parts: Option<Vec<&str>> = rel
        .components()
        .map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    let parts = parts?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The bytes to put in the theme folder for `source`, an image (`kind` "image"), background image
/// ("background": a GIF too, converted to an animated PNG) or font ("font") the user picked, and the
/// file name to give them: a converted GIF is named `.png`. For a font, also its family name.
fn prepare(source: &Path, kind: &str) -> Result<(String, Vec<u8>, Option<String>, bool), String> {
    let (extensions, limit, what) = match kind {
        "image" => (IMAGE_EXTENSIONS, MAX_IMAGE_BYTES, "a PNG or JPEG image"),
        "background" => (BACKGROUND_EXTENSIONS, MAX_IMAGE_BYTES, "a PNG, JPEG or GIF image"),
        "font" => (FONT_EXTENSIONS, MAX_FONT_BYTES, "a .ttf or .otf font"),
        _ => return Err(format!("unknown kind of file \"{kind}\"")),
    };
    let name = file_name(source)?;
    if !has_extension(source, extensions) {
        return Err(format!("{name} is not {what}"));
    }
    if !name.chars().all(fat_can_hold) {
        return Err(format!("{name} has a character the boot drive cannot use in a file name; rename it first"));
    }
    if has_extension(source, &["gif"]) {
        let gif = read_limited(source, crate::convert::MAX_GIF_BYTES as u64)?;
        let png = catch_unwind(|| crate::convert::gif_to_png(name, &gif)).unwrap_or_else(|_| Err(format!("{name} is damaged or not a GIF image")))?;
        check_image(name, &png)?;
        return Ok((format!("{}.png", stem(name)), png, None, true));
    }
    let bytes = read_limited(source, limit as u64)?;
    let family = if kind == "font" {
        Some(font_name(name, &bytes)?.unwrap_or_else(|| stem(name).to_string()))
    } else {
        check_image(name, &bytes)?;
        None
    };
    Ok((name.to_string(), bytes, family, false))
}

/// Writes a video background the app made (see nova-render `video.rs`) into `dir/images` under a
/// name not used yet there.
pub fn write_video(dir: &Path, name: &str, bytes: Vec<u8>) -> Result<AddedFile, String> {
    let clean: String = stem(name).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(40).collect();
    let clean = format!("video-{clean}");
    let video = nova_render::video::Video::parse(bytes.clone())?;
    drop(video);
    let folder = dir.join("images");
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot create {}: {e}", display(&folder)))?;
    for n in 1..10_000 {
        let candidate = if n == 1 { format!("{clean}.nvid") } else { format!("{clean}-{n}.nvid") };
        let dest = folder.join(&candidate);
        if !dest.exists() {
            write_replacing(&dest, &bytes)?;
            return Ok(AddedFile { file: format!("images/{candidate}"), family: None });
        }
    }
    Err(format!("too many videos in {}", display(&folder)))
}

fn unescape(s: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex: Vec<u8> = bytes.by_ref().take(2).collect();
            if let Some(v) = std::str::from_utf8(&hex).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                continue;
            }
        }
        out.push(b);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The bytes of a video the user picked, for the window to convert.
#[tauri::command]
pub async fn read_video(picked: tauri::State<'_, Mutex<Picked>>, source: String) -> Result<tauri::ipc::Response, String> {
    let path = lock(&picked).file(&source)?;
    if !has_extension(&path, VIDEO_EXTENSIONS) {
        return Err(format!("{source} is not a video"));
    }
    Ok(tauri::ipc::Response::new(read_limited(&path, MAX_SOURCE_VIDEO_BYTES)?))
}

/// The video's bytes are the request body; the theme folder and file name come as headers.
#[tauri::command]
pub async fn add_video(picked: tauri::State<'_, Mutex<Picked>>, request: tauri::ipc::Request<'_>) -> Result<AddedFile, String> {
    let header = |key: &str| request.headers().get(key).and_then(|v| v.to_str().ok()).map(unescape).ok_or("the video was not sent properly");
    let (dir, name) = (header("dir")?, header("name")?);
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else { return Err("the video was not sent properly".into()) };
    let dir = lock(&picked).folder(&dir)?;
    write_video(&dir, &name, bytes.clone())
}

/// Copies `source` (an image or font the user picked) into `dir/images` or `dir/fonts` under a
/// name not used yet there, and returns that name as the theme refers to it. A file already inside
/// `dir` is used where it is, unless it is a GIF, which is converted (see [`prepare`]).
pub fn add_to(dir: &Path, source: &Path, kind: &str) -> Result<AddedFile, String> {
    let (name, bytes, family, converted) = prepare(source, kind)?;
    if !converted {
        if let Some(file) = relative_name(dir, source) {
            return Ok(AddedFile { file, family });
        }
    }
    let sub = if kind == "font" { "fonts" } else { "images" };
    let folder = dir.join(sub);
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot create {}: {e}", display(&folder)))?;
    let (stem, ext) = (stem(&name), Path::new(&name).extension().and_then(|e| e.to_str()).unwrap_or_default());
    for n in 1..10_000 {
        let candidate = if n == 1 { name.clone() } else { format!("{stem}-{n}.{ext}") };
        let dest = folder.join(&candidate);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(&bytes).and_then(|_| f.sync_all()) {
                    drop(f);
                    let _ = std::fs::remove_file(&dest);
                    return Err(format!("cannot copy {name} into the theme folder: {e}"));
                }
                return Ok(AddedFile { file: format!("{sub}/{candidate}"), family });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("cannot copy {name} into the theme folder: {e}")),
        }
    }
    Err(format!("too many files named like {name} in {}", display(&folder)))
}

fn stem(name: &str) -> &str {
    Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name)
}

/// A new theme in the empty working folder `work`: the default theme over a copy of `background`,
/// with the bundled font and its licence from `resources`.
pub fn create_theme(work: &Path, background: &Path, resources: &Path) -> Result<NewTheme, String> {
    // A video is converted by the window, which adds it once the theme is open.
    let video = has_extension(background, VIDEO_EXTENSIONS);
    // Check (and for a GIF, convert) the image before making anything.
    if !video {
        prepare(background, "background")?;
    }
    std::fs::create_dir_all(work).map_err(|e| format!("cannot create the working folder {}: {e}", display(work)))?;
    for f in [DEFAULT_FONT_FILE, LICENCE] {
        std::fs::copy(resources.join(f), work.join(f)).map_err(|e| format!("cannot copy the app's {f}: {e}"))?;
    }
    let image = if video { Value::Null } else { Value::from(add_to(work, background, "background")?.file) };
    let mut theme: Value = serde_json::from_str(DEFAULT_THEME).expect("the default theme is valid JSON");
    theme["background"]["image"] = image;
    let theme_json = format!("{}\n", serde_json::to_string_pretty(&theme).expect("JSON values serialise"));
    write_replacing(&work.join(THEME_FILE), theme_json.as_bytes())?;
    Ok(NewTheme { dir: display(work), theme_json })
}

/// Reads `dir/theme.json`. A theme with problems comes back repaired for editing, with the
/// problems; the file itself is left as it is until the user saves.
pub fn open_dir(dir: &Path) -> Result<Opened, String> {
    let path = dir.join(THEME_FILE);
    if !path.is_file() {
        return Err(format!("{} has no theme.json; open the folder a theme was saved or exported to", display(dir)));
    }
    let bytes = read_limited(&path, MAX_THEME_BYTES as u64)?;
    // Decoded as the bootloader does, so a theme it accepts opens here too.
    let Some(original_json) = decode_text(&bytes) else {
        let problems = vec![PreviewProblem { path: String::new(), message: "theme.json is not plain text (UTF-8 or UTF-16)".into() }];
        return Ok(Opened { dir: display(dir), theme_json: None, original_json: String::new(), problems });
    };
    let (theme_json, problems) = match repair(&original_json) {
        Ok((json, problems)) => (Some(json), problems),
        Err(problems) => (None, problems),
    };
    Ok(Opened { dir: display(dir), theme_json, original_json, problems })
}

/// A file name the theme may use: relative, inside the theme folder (theme.rs `check_file`).
fn safe_name(name: &str) -> bool {
    !(name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains(':')
        || name.split(['/', '\\']).any(|part| part == ".." || part.is_empty() || part == ".")
        || is_reserved_name(name)
        || !name.chars().all(fat_can_hold))
}

/// Every file `theme_json` names, plus the bundled font's licence when the theme uses that font.
/// Read loosely, so a theme that does not validate yet can still be saved.
fn referenced(theme_json: &str) -> Result<Vec<String>, String> {
    let v: Value = serde_json::from_str(theme_json).map_err(|_| "the theme is not valid JSON".to_string())?;
    let mut names: Vec<String> = Vec::new();
    let mut add = |n: &Value| {
        if let Some(n) = n.as_str().filter(|n| !names.iter().any(|x| x == n)) {
            names.push(n.to_string());
        }
    };
    add(&v["background"]["image"]);
    let fonts = v["fonts"].as_array().map(Vec::as_slice).unwrap_or_default();
    for f in fonts {
        add(&f["file"]);
    }
    // Every icon, known class or not: validation reports an unknown class, saving keeps its file.
    if let Some(icons) = v["icons"].as_object() {
        for f in icons.values() {
            add(f);
        }
    }
    // Button and label pictures.
    for list in ["buttons", "labels"] {
        for w in v[list].as_array().map(Vec::as_slice).unwrap_or_default() {
            add(&w["image"]);
        }
    }
    let dejavu = fonts.iter().any(|f| {
        let file = f["file"].as_str().unwrap_or_default();
        let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
        base.starts_with("DejaVu") || f["family"].as_str().is_some_and(|n| n.starts_with("DejaVu"))
    });
    if dejavu {
        add(&Value::from(LICENCE));
    }
    if let Some(bad) = names.iter().find(|n| !safe_name(n)) {
        return Err(format!("\"{bad}\" is not a file name inside the theme folder"));
    }
    Ok(names)
}

/// Both paths name the same existing file or folder.
fn same(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    len(a).is_some() && len(a) == len(b) && matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

/// A temporary name next to `dest` that is not in use.
fn temp_beside(dest: &Path) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let n = N.fetch_add(1, Ordering::Relaxed);
    dest.with_file_name(format!("{name}.{}-{n}.tmp", std::process::id()))
}

/// Replaces `dest` with `bytes` through a temporary file, so a failed write leaves `dest` as it was.
fn write_replacing(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = temp_beside(dest);
    let written = std::fs::File::create(&temp).and_then(|mut f| f.write_all(bytes).and_then(|_| f.sync_all()));
    let result = written.and_then(|_| std::fs::rename(&temp, dest));
    result.map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("cannot write {}: {e}", display(dest))
    })
}

/// Copies `src` over `dest` through a temporary file next to `dest`.
fn copy_replacing(src: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", display(parent)))?;
    }
    let temp = temp_beside(dest);
    let result = std::fs::copy(src, &temp).and_then(|_| std::fs::rename(&temp, dest));
    result.map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("cannot copy {} to {}: {e}", display(src), display(dest))
    })
}

/// Writes the theme in `dir` into `target`: the files it names first, then `theme.json`. In its own
/// folder only `theme.json` is written. Files in `target` that would be replaced by different ones
/// (and its `theme.json`, when `ask_theme_json`) are returned for confirmation unless `overwrite`.
/// A named file missing from `dir` is skipped: in its own folder there is nothing to copy, and in
/// another it is listed in the result.
fn write_folder(dir: &Path, theme_json: &str, target: &Path, overwrite: bool, resources: &Path, ask_theme_json: bool) -> Result<ExportResult, String> {
    let names = referenced(theme_json)?;
    if !target.is_dir() {
        return Err(format!("{} is not a folder", display(target)));
    }
    let mut existing = Vec::new();
    if ask_theme_json && target.join(THEME_FILE).exists() {
        existing.push(THEME_FILE.to_string());
    }
    let own = same(dir, target);
    let mut copies = Vec::new();
    let mut missing = Vec::new();
    for name in &names {
        let mut src = dir.join(name);
        if name == LICENCE && !src.is_file() {
            src = resources.join(LICENCE);
        }
        if !src.is_file() {
            if !own {
                missing.push(name.clone());
            }
            continue;
        }
        let dest = target.join(name);
        if same(&src, &dest) {
            continue;
        }
        if dest.exists() {
            if same_bytes(&src, &dest) {
                continue;
            }
            existing.push(name.clone());
        }
        copies.push((src, dest));
    }
    if !existing.is_empty() && !overwrite {
        return Ok(ExportResult::NeedsConfirm { existing });
    }
    for (src, dest) in &copies {
        copy_replacing(src, dest)?;
    }
    write_replacing(&target.join(THEME_FILE), theme_json.as_bytes())?;
    Ok(ExportResult::Done { missing })
}

/// Saves the theme in `dir` into `target` (its own folder, or a new one it then lives in).
pub fn save_to(dir: &Path, theme_json: &str, target: &Path, overwrite: bool, resources: &Path) -> Result<ExportResult, String> {
    let own = same(dir, target);
    write_folder(dir, theme_json, target, overwrite, resources, !own)
}

/// Exports the theme for the bootloader: only when it validates, its files all load and it draws
/// without crashing.
pub fn export_to(dir: &Path, theme_json: &str, target: &Path, overwrite: bool, resources: &Path) -> Result<ExportResult, String> {
    let theme = match check(theme_json) {
        Ok(t) => t,
        Err(problems) => return Ok(ExportResult::Invalid { problems }),
    };
    if let Err(problems) = vet(&theme, &|name: &str| read_file(dir, name)) {
        return Ok(ExportResult::Invalid { problems });
    }
    write_folder(dir, theme_json, target, overwrite, resources, true)
}

/// Screen sizes an exported theme is drawn at before it is written: the preview sizes and common
/// firmware modes.
const VET_SIZES: [(u32, u32); 7] = [(1600, 900), (1280, 800), (1920, 1080), (1366, 768), (1024, 768), (800, 600), (640, 480)];

/// Loads the theme's files and draws it at every [`VET_SIZES`] with a usual menu and a hard one
/// (many entries, a very long title, every icon). nova-render gives the same results on every target,
/// so a theme that loads and draws here without a problem will not crash the boot screen.
pub fn vet(theme: &Theme, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<(), Vec<PreviewProblem>> {
    let run = || -> Result<(), Vec<PreviewProblem>> {
        let (assets, problems) = Assets::load(theme, read);
        if !problems.is_empty() {
            return Err(problems.into_iter().map(plain).collect());
        }
        let usual: Vec<ViewEntry> = [("CachyOS", "cachyos"), ("Windows Boot Manager", "windows"), ("Firmware settings", "firmware"), ("Reboot", "reboot")]
            .map(|(t, i)| ViewEntry { title: t.into(), icon: Some(i.into()) })
            .into();
        let hard: Vec<ViewEntry> = (0..16)
            .map(|i| ViewEntry {
                title: if i == 3 { "A very long entry title ".repeat(20) } else { format!("Entry {i} ÄÖÜ ñ € 中文") },
                icon: ICON_CLASSES.get(i % (ICON_CLASSES.len() + 1)).map(|c| c.to_string()),
            })
            .collect();
        let views = [
            MenuView { entries: &usual, selected: 0, countdown: Some(5), pose: None, clock: None, focus: Focus::Menu, hover: None, pointer: None },
            MenuView { entries: &hard, selected: 15, countdown: Some(u32::MAX), pose: None, clock: Some((23, 59)), focus: Focus::Button(0), hover: None, pointer: None },
            MenuView { entries: &[], selected: 0, countdown: None, pose: None, clock: None, focus: Focus::Menu, hover: Some(Hit::Button(usize::MAX)), pointer: None },
        ];
        let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
        let names: Vec<String> = (0..nova_render::themes::MAX_THEMES + 1).map(|i| format!("Theme {i} {}", "with a long name ".repeat(i % 4))).collect();
        for (w, h) in VET_SIZES {
            let frame = Frame::new(theme, &assets, w, h);
            for view in &views {
                frame.render(theme, &assets, view, &mut out);
            }
            // The theme list and a notice are drawn over it on the boot screen.
            nova_render::widgets::draw_theme_list(&mut out, theme, &assets, &names, names.len() - 1);
            nova_render::widgets::draw_notice(&mut out, theme, &assets, "Theme \"Space\" not used: theme.json is not valid");
        }
        Ok(())
    };
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| {
        Err(vec![PreviewProblem {
            path: String::new(),
            message: "drawing this theme crashed while checking it, so it was not exported; check its fonts and images".into(),
        }])
    })
}

/// Removes `dir` if it is one of the app's working folders: a folder directly inside `root`.
/// This is the only place the app deletes anything, so it checks the folder every way it can: no
/// `.`/`..` parts, its parent is `root` both as written and after resolving links, and it is a real
/// folder, not a link to one.
pub fn remove_working_folder(root: &Path, dir: &Path) -> bool {
    if !plain_parts(dir) || !plain_parts(root) || dir.parent() != Some(root) {
        return false;
    }
    let real_parent = std::fs::canonicalize(dir).ok().and_then(|d| d.parent().map(Path::to_path_buf));
    if real_parent.is_none() || real_parent != std::fs::canonicalize(root).ok() {
        return false;
    }
    let is_folder = std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
    is_folder && std::fs::remove_dir_all(dir).is_ok()
}

/// Removes working folders in `root` last changed more than `max_age` before `now`; returns how many.
pub fn clean_old_working(root: &Path, now: std::time::SystemTime, max_age: std::time::Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else { return 0 };
    // Last used: the newest of the folder's time and its in-use marker's.
    let old = |e: &std::fs::DirEntry| {
        let modified = e.metadata().and_then(|m| m.modified());
        let marker = std::fs::metadata(e.path().join(WORKING_MARKER)).and_then(|m| m.modified());
        let newest = match (modified, marker) {
            (Ok(a), Ok(b)) => Some(a.max(b)),
            (Ok(a), Err(_)) => Some(a),
            _ => None,
        };
        newest.is_some_and(|m| now.duration_since(m).is_ok_and(|age| age > max_age))
    };
    entries.flatten().filter(|e| old(e) && remove_working_folder(root, &e.path())).count()
}

/// Where the app keeps working folders for themes not saved yet.
pub fn working_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let base = app.path().app_local_data_dir().map_err(|e| format!("cannot find the app's data folder: {e}"))?;
    Ok(base.join("working"))
}

/// Refuses a save or export `target` in the app's working area (`root` or anything inside it).
/// Its folders are cleared out (see [`clean_old_working`]), so a theme saved there would be lost.
pub fn check_target(root: &Path, target: &Path) -> Result<(), String> {
    // No working area yet: nothing can be inside it.
    let Ok(root) = std::fs::canonicalize(root) else { return Ok(()) };
    let real = std::fs::canonicalize(target).map_err(|e| format!("cannot use {}: {e}", display(target)))?;
    if real.starts_with(&root) {
        return Err(format!(
            "Choose a folder outside the app's working area: {} is where the app keeps new themes until they are saved, and it clears that area out.",
            display(target)
        ));
    }
    Ok(())
}

/// Marks the working folder `dir` (a direct child of `root`) as in use now, so another copy of the
/// app does not clear it out; false (and nothing written) for any other folder.
pub fn touch_marker(root: &Path, dir: &Path) -> bool {
    if !plain_parts(dir) || dir.parent() != Some(root) || !dir.is_dir() {
        return false;
    }
    let marker = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(WORKING_MARKER));
    marker.and_then(|f| f.set_modified(std::time::SystemTime::now())).is_ok()
}

/// [`touch_marker`] for the theme being previewed when it is in a working folder, at most once a
/// minute.
pub fn keep_in_use(app: &tauri::AppHandle, dir: &Path) {
    static LAST: Mutex<Option<(PathBuf, std::time::Instant)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|(d, at)| d == dir && at.elapsed() < std::time::Duration::from_secs(60)) {
        return;
    }
    if working_root(app).is_ok_and(|root| touch_marker(&root, dir)) {
        *last = Some((dir.to_path_buf(), std::time::Instant::now()));
    }
}

// ---------------------------------------------------------------------------------------------
// Commands.

fn lock(picked: &Mutex<Picked>) -> std::sync::MutexGuard<'_, Picked> {
    picked.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shows one of the app's dialogs and remembers what the user picked: `kind` "image", "background" or "font"
/// (a file), "theme" (a theme folder to open) or "target" (a folder to save or export into).
/// `None` when the dialog was cancelled.
#[tauri::command]
pub async fn pick(app: tauri::AppHandle, picked: tauri::State<'_, Mutex<Picked>>, kind: String) -> Result<Option<String>, String> {
    let mut d = app.dialog().file();
    if let Some(w) = app.get_webview_window("main") {
        d = d.set_parent(&w);
    }
    let chosen = match kind.as_str() {
        "image" => d.set_title("Choose an image").add_filter("Images (PNG, JPEG)", IMAGE_EXTENSIONS).blocking_pick_file(),
        "background" => d
            .set_title("Choose a background")
            .add_filter("Pictures and videos", &[BACKGROUND_EXTENSIONS, VIDEO_EXTENSIONS].concat())
            .blocking_pick_file(),
        "font" => d.set_title("Choose a font").add_filter("Fonts (TTF, OTF)", FONT_EXTENSIONS).blocking_pick_file(),
        "theme" => d.set_title("Open a theme folder").blocking_pick_folder(),
        "target" => d.set_title("Choose a folder for the theme").blocking_pick_folder(),
        _ => return Err(format!("unknown dialog \"{kind}\"")),
    };
    let Some(chosen) = chosen else { return Ok(None) };
    let path = chosen.into_path().map_err(|e| format!("cannot use that location: {e}"))?;
    let text = path.to_str().ok_or("the app cannot use a path with those characters")?.to_string();
    let path = check_path(&text)?;
    let mut p = lock(&picked);
    if kind == "theme" || kind == "target" {
        p.add_folder(path);
    } else {
        p.add_file(path);
    }
    Ok(Some(text))
}

/// A working folder of the app's own for a theme not saved yet.
fn working_folder(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    static N: AtomicU32 = AtomicU32::new(0);
    let base = working_root(app)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default();
    Ok(base.join(format!("{stamp}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))))
}

fn app_resources(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    resources(app).map_err(|p| p.into_iter().map(|p| p.message).collect::<Vec<_>>().join("; "))
}

#[tauri::command]
pub async fn new_theme(app: tauri::AppHandle, picked: tauri::State<'_, Mutex<Picked>>, background: String) -> Result<NewTheme, String> {
    let background = lock(&picked).file(&background)?;
    let work = working_folder(&app)?;
    let theme = create_theme(&work, &background, &app_resources(&app)?)?;
    lock(&picked).add_folder(work);
    Ok(theme)
}

#[tauri::command]
pub async fn open_theme(picked: tauri::State<'_, Mutex<Picked>>, dir: String) -> Result<Opened, String> {
    let dir = lock(&picked).folder(&dir)?;
    open_dir(&dir)
}

#[tauri::command]
pub async fn add_file(picked: tauri::State<'_, Mutex<Picked>>, dir: String, source: String, kind: String) -> Result<AddedFile, String> {
    let (dir, source) = {
        let p = lock(&picked);
        (p.folder(&dir)?, p.file(&source)?)
    };
    add_to(&dir, &source, &kind)
}

#[tauri::command]
pub async fn save_theme(
    app: tauri::AppHandle,
    picked: tauri::State<'_, Mutex<Picked>>,
    dir: String,
    theme_json: String,
    target: String,
    overwrite: bool,
) -> Result<ExportResult, String> {
    let (dir, target) = {
        let p = lock(&picked);
        (p.folder(&dir)?, p.folder(&target)?)
    };
    check_target(&working_root(&app)?, &target)?;
    let result = save_to(&dir, &theme_json, &target, overwrite, &app_resources(&app)?)?;
    // A new theme's first save: it lives in `target` from now on, so its working folder goes, unless
    // the user saved into (a folder inside) the working folder itself.
    let into_working = matches!((std::fs::canonicalize(&target), std::fs::canonicalize(&dir)), (Ok(t), Ok(d)) if t.starts_with(&d));
    if matches!(result, ExportResult::Done { .. }) && !into_working && remove_working_folder(&working_root(&app)?, &dir) {
        lock(&picked).folders.retain(|f| f != &dir);
    }
    Ok(result)
}

/// Creates folder `target` (and the folders above it) when it is not there yet, unless the nearest
/// folder above it that exists is in the app's working area (see [`check_target`]).
pub fn create_target(root: &Path, target: &Path) -> Result<(), String> {
    if target.is_dir() {
        return Ok(());
    }
    let existing = target.ancestors().find(|a| a.is_dir()).ok_or_else(|| format!("{} is not on a drive that is there", display(target)))?;
    check_target(root, existing)?;
    std::fs::create_dir_all(target).map_err(|e| format!("cannot create {}: {e}", display(target)))
}

/// Exports the theme into `target`; with `create`, `target` (a folder inside a picked one, like
/// `EFI\nova-boot\themes\<name>` on the boot drive) is created first when it is not there.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn export_theme(
    app: tauri::AppHandle,
    picked: tauri::State<'_, Mutex<Picked>>,
    dir: String,
    theme_json: String,
    target: String,
    overwrite: bool,
    create: Option<bool>,
) -> Result<ExportResult, String> {
    let (dir, target) = {
        let p = lock(&picked);
        (p.folder(&dir)?, p.folder(&target)?)
    };
    let root = working_root(&app)?;
    if create.unwrap_or(false) {
        // Only once the theme is known to export, so a refused theme leaves no empty folders.
        if let Err(problems) = check(&theme_json) {
            return Ok(ExportResult::Invalid { problems });
        }
        create_target(&root, &target)?;
    }
    check_target(&root, &target)?;
    export_to(&dir, &theme_json, &target, overwrite, &app_resources(&app)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// An empty folder for one test.
    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("theme-builder-files-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn resources() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("resources")
    }

    fn basic(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bootloader/tests/themes/basic").join(name)
    }

    /// A new theme in `<test>/work` over the basic test theme's background.
    fn new_theme(root: &Path) -> (PathBuf, String) {
        let work = root.join("work");
        let t = create_theme(&work, &basic("background.png"), &resources()).unwrap();
        assert_eq!(Path::new(&t.dir), work);
        (work, t.theme_json)
    }

    fn edit(json: &str, f: impl FnOnce(&mut Value)) -> String {
        let mut v: Value = serde_json::from_str(json).unwrap();
        f(&mut v);
        serde_json::to_string_pretty(&v).unwrap()
    }

    fn done() -> ExportResult {
        ExportResult::Done { missing: Vec::new() }
    }

    /// Names of the files in `dir` ending in ".tmp".
    fn temp_files(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                out.extend(temp_files(&e.path()));
            } else if e.file_name().to_string_lossy().ends_with(".tmp") {
                out.push(e.path().display().to_string());
            }
        }
        out
    }

    fn read(p: &Path) -> Vec<u8> {
        std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn check_path_refuses_unc_and_device() {
        for path in [
            r"\\server\share\a.png",
            "//server/share/a.png",
            r"\\?\C:\a.png",
            r"\\.\pipe\x",
            r"\\.\PhysicalDrive0",
            r"\??\C:\a.png",
            r"\/server/a.png",
            "a.png",
            "../a.png",
            r"C:x",
        ] {
            assert!(check_path(path).is_err(), "{path}");
        }
        let fine = if cfg!(windows) { r"C:\a\b.png" } else { "/a/b.png" };
        assert_eq!(check_path(fine).unwrap(), PathBuf::from(fine));
    }

    #[test]
    fn only_picked_paths_and_files_inside_picked_folders() {
        let mut p = Picked::default();
        let theme = if cfg!(windows) { r"C:\themes\mine" } else { "/themes/mine" };
        let image = if cfg!(windows) { r"D:\pics\bg.png" } else { "/pics/bg.png" };
        assert!(p.folder(theme).is_err());
        assert!(p.file(image).is_err());
        p.add_folder(PathBuf::from(theme));
        p.add_file(PathBuf::from(image));
        assert!(p.folder(theme).is_ok());
        assert!(p.file(image).is_ok());
        let inside = Path::new(theme).join("images").join("a.png");
        assert!(p.file(inside.to_str().unwrap()).is_ok());
        assert!(p.folder(Path::new(theme).join("images").to_str().unwrap()).is_ok());
        // A picked file is not a folder, a sibling is not inside, ".." does not climb out.
        assert!(p.folder(image).is_err());
        assert!(p.file(&format!("{theme}2{}x.png", std::path::MAIN_SEPARATOR)).is_err());
        let up = Path::new(theme).join("..").join("other").join("x.png");
        assert!(p.file(up.to_str().unwrap()).is_err());
        assert!(p.folder(r"\\server\share").unwrap_err().contains("network"));
    }

    #[test]
    fn new_theme_has_background_and_font() {
        let root = tmp("new");
        let (work, json) = new_theme(&root);
        let theme = crate::problems::check(&json).unwrap();
        assert_eq!(theme.background.image.as_deref(), Some("images/background.png"));
        assert_eq!(theme.fonts[0].family, "DejaVu Sans");
        assert_eq!(read(&work.join("images/background.png")), read(&basic("background.png")));
        assert_eq!(read(&work.join("DejaVuSans.ttf")), read(&resources().join("DejaVuSans.ttf")));
        assert!(work.join("DejaVu-LICENSE.txt").is_file());
        assert_eq!(std::fs::read_to_string(work.join("theme.json")).unwrap(), json);
        // Not an image: refused, nothing made.
        let bad = create_theme(&root.join("bad"), &resources().join("DejaVu-LICENSE.txt"), &resources());
        assert!(bad.is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn open_reports_problems_for_hand_edited_json() {
        let root = tmp("open");
        let (work, json) = new_theme(&root);
        let o = open_dir(&work).unwrap();
        assert_eq!((o.theme_json.as_deref(), o.problems.len()), (Some(json.as_str()), 0));
        let hand = edit(&json, |v| v["menu"]["highlight"]["opacity"] = json!(500));
        std::fs::write(work.join("theme.json"), &hand).unwrap();
        let o = open_dir(&work).unwrap();
        assert_eq!(o.problems.len(), 1);
        assert_eq!(o.problems[0].path, "menu.highlight.opacity");
        assert_eq!(o.problems[0].message, "must be a number from 0 to 100, not 500");
        // Opened for repair: a valid theme with a stand-in, and the file as it was.
        let t = crate::problems::check(o.theme_json.as_deref().unwrap()).unwrap();
        assert_eq!(t.menu.highlight.opacity, 100);
        assert_eq!(o.original_json, hand);
        // Opening changed nothing on disk.
        assert_eq!(std::fs::read_to_string(work.join("theme.json")).unwrap(), hand);
        // No usable JSON at all: nothing to edit, only the problem.
        std::fs::write(work.join("theme.json"), "{ not json").unwrap();
        let o = open_dir(&work).unwrap();
        assert!(o.theme_json.is_none());
        assert!(o.problems[0].message.starts_with("theme.json is not valid JSON"));
        std::fs::write(work.join("theme.json"), [0xff, 0xfe, 0x00]).unwrap();
        let o = open_dir(&work).unwrap();
        assert!(o.theme_json.is_none() && !o.problems.is_empty());
        // A folder without a theme is an error in words, not a panic.
        let err = open_dir(&root).unwrap_err();
        assert!(err.contains("no theme.json"), "{err}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// theme.json as Notepad saves it (UTF-8 with a BOM, or "Unicode": UTF-16 LE with a BOM) opens
    /// as the bootloader reads it.
    #[test]
    fn open_reads_bom_and_utf16_like_the_bootloader() {
        let root = tmp("open-bom");
        let (work, json) = new_theme(&root);
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(json.as_bytes());
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(json.encode_utf16().flat_map(u16::to_le_bytes));
        for (what, bytes) in [("UTF-8 with BOM", utf8_bom), ("UTF-16 LE with BOM", utf16)] {
            std::fs::write(work.join("theme.json"), &bytes).unwrap();
            let o = open_dir(&work).unwrap();
            assert!(o.problems.is_empty(), "{what}: {:?}", o.problems.iter().map(|p| &p.message).collect::<Vec<_>>());
            assert_eq!(o.theme_json.as_deref(), Some(json.as_str()), "{what}");
            assert_eq!(o.original_json, json, "{what}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Characters above U+FFFF are fine on Windows but UEFI cannot pass them: such a file is refused
    /// when added, as the theme would refuse its name.
    #[test]
    fn add_refuses_names_the_boot_drive_cannot_hold() {
        let root = tmp("add-ucs2");
        let (work, _) = new_theme(&root);
        let src = root.join("pic\u{1F600}.png");
        std::fs::copy(basic("reboot.png"), &src).unwrap();
        let err = add_to(&work, &src, "image").unwrap_err();
        assert!(err.contains("rename"), "{err}");
        assert!(!work.join("images").join("pic\u{1F600}.png").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Every icon file the theme names is saved with it, whatever its class: validation reports an
    /// unknown class, but saving must not lose the file.
    #[test]
    fn referenced_lists_every_icon() {
        let json = r#"{ "background": { "image": "bg.png" }, "icons": { "beos": "icons/b.png", "windows": "icons/w.png" } }"#;
        let names = referenced(json).unwrap();
        assert!(names.contains(&"icons/b.png".to_string()) && names.contains(&"icons/w.png".to_string()), "{names:?}");
        assert!(referenced(r#"{ "icons": { "beos": "../b.png" } }"#).is_err());
    }

    #[test]
    fn extra_theme_folders_are_created_outside_the_working_area() {
        let root = tmp("create-root");
        let drive = tmp("create-drive");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&drive).unwrap();
        let target = drive.join("EFI").join("nova-boot").join("themes").join("Space");
        create_target(&root, &target).unwrap();
        assert!(target.is_dir());
        create_target(&root, &target).unwrap();
        let inside = root.join("a").join("b");
        assert!(create_target(&root, &inside).is_err());
        assert!(!root.join("a").exists());
    }

    #[test]
    fn referenced_lists_button_and_label_images() {
        let json = r#"{ "buttons": [ { "image": "img/power.png" }, { "image": null } ], "labels": [ { "image": "img/logo.png" } ] }"#;
        let names = referenced(json).unwrap();
        assert!(names.contains(&"img/power.png".to_string()) && names.contains(&"img/logo.png".to_string()), "{names:?}");
        assert!(referenced(r#"{ "labels": [ { "image": "C:/x.png" } ] }"#).is_err());
    }

    #[test]
    fn save_same_folder_atomic() {
        let root = tmp("save-same");
        let (work, json) = new_theme(&root);
        let changed = edit(&json, |v| v["menu"]["size"] = json!(30));
        // A file of the user's that happens to have the name a fixed temporary file would use.
        std::fs::write(work.join("theme.json.tmp"), "mine").unwrap();
        // A theme.json that cannot be replaced: the save fails and the old file is intact.
        let file = work.join("theme.json");
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&file, perms.clone()).unwrap();
        assert!(save_to(&work, &changed, &work, false, &resources()).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), json);
        assert_eq!(read(&work.join("theme.json.tmp")), b"mine");
        std::fs::remove_file(work.join("theme.json.tmp")).unwrap();
        assert_eq!(temp_files(&work), Vec::<String>::new());
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&file, perms).unwrap();
        // Saving into its own folder needs no confirmation and keeps the images.
        assert_eq!(save_to(&work, &changed, &work, false, &resources()).unwrap(), done());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), changed);
        assert_eq!(read(&work.join("images/background.png")), read(&basic("background.png")));
        assert_eq!(temp_files(&work), Vec::<String>::new());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A theme whose file was deleted can still be saved: into its own folder as it is, into another
    /// folder without that file, which is reported.
    #[test]
    fn save_with_a_missing_file() {
        let root = tmp("save-missing");
        let (work, json) = new_theme(&root);
        let icon = add_to(&work, &basic("reboot.png"), "image").unwrap().file;
        let json = edit(&json, |v| v["icons"]["reboot"] = json!(icon));
        std::fs::remove_file(work.join(&icon)).unwrap();
        assert_eq!(save_to(&work, &json, &work, false, &resources()).unwrap(), done());
        assert_eq!(std::fs::read_to_string(work.join("theme.json")).unwrap(), json);
        let target = root.join("saved");
        std::fs::create_dir_all(&target).unwrap();
        let r = save_to(&work, &json, &target, false, &resources()).unwrap();
        assert_eq!(r, ExportResult::Done { missing: vec!["images/reboot.png".into()] });
        assert!(target.join("theme.json").is_file() && target.join("images/background.png").is_file());
        // Export still refuses: the exported theme would be broken.
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        assert!(matches!(export_to(&work, &json, &out, true, &resources()).unwrap(), ExportResult::Invalid { .. }));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reserved_device_names_are_not_written() {
        let root = tmp("reserved");
        let (work, json) = new_theme(&root);
        let bad = edit(&json, |v| v["icons"]["reboot"] = json!("images/con.png"));
        let target = root.join("saved");
        std::fs::create_dir_all(&target).unwrap();
        let err = save_to(&work, &bad, &target, true, &resources()).unwrap_err();
        assert!(err.contains("\"images/con.png\" is not a file name"), "{err}");
        assert!(!target.join("theme.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Only folders directly inside the working root are ever removed.
    #[test]
    fn working_folders_removed_only_inside_the_root() {
        let root = tmp("working");
        let base = root.join("working");
        let a = base.join("1-a");
        let b = base.join("2-b");
        let outside = root.join("theme");
        for d in [&a, &b, &outside, &a.join("images")] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("x.txt"), "x").unwrap();
        }
        let sneaky = base.join("..").join("theme");
        for refused in [&base, &outside, &a.join("images"), &sneaky, &root, &base.join("missing")] {
            assert!(!remove_working_folder(&base, refused), "{}", refused.display());
        }
        assert!(outside.join("x.txt").is_file() && a.join("images").is_dir() && base.is_dir());
        assert!(remove_working_folder(&base, &a));
        assert!(!a.exists() && b.is_dir());
        // A file in the root is not a working folder.
        std::fs::write(base.join("note.txt"), "keep").unwrap();
        assert!(!remove_working_folder(&base, &base.join("note.txt")));
        // Old ones go, new ones stay; nothing outside the root is touched.
        let now = std::time::SystemTime::now();
        let week = std::time::Duration::from_secs(7 * 24 * 3600);
        assert_eq!(clean_old_working(&base, now, week), 0);
        assert!(b.is_dir());
        assert_eq!(clean_old_working(&base, now + 2 * week, week), 1);
        assert!(!b.exists() && base.join("note.txt").is_file() && outside.join("x.txt").is_file());
        assert_eq!(clean_old_working(&root.join("no-such-folder"), now, week), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Saving or exporting into the working area would be removed by the cleanup: refused.
    #[test]
    fn targets_in_the_working_area_refused() {
        let root = tmp("working-target");
        let base = root.join("working");
        let child = base.join("MyTheme");
        let grandchild = child.join("deeper");
        let outside = root.join("themes");
        for d in [&grandchild, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        for refused in [&base, &child, &grandchild] {
            let err = check_target(&base, refused).unwrap_err();
            assert!(err.starts_with("Choose a folder outside the app's working area"), "{err}");
        }
        // Spelled with a trailing separator: still the same folder.
        let spelled = PathBuf::from(format!("{}{}", child.display(), std::path::MAIN_SEPARATOR));
        assert!(check_target(&base, &spelled).is_err());
        assert_eq!(check_target(&base, &outside), Ok(()));
        // A sibling whose name starts like the root's is outside it.
        let sibling = root.join("working2");
        std::fs::create_dir_all(&sibling).unwrap();
        assert_eq!(check_target(&base, &sibling), Ok(()));
        // No working area yet: nothing is inside it.
        assert_eq!(check_target(&root.join("none"), &outside), Ok(()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A working folder in use (marker touched recently) survives another instance's cleanup.
    #[test]
    fn working_folder_in_use_is_kept() {
        let root = tmp("working-marker");
        let base = root.join("working");
        let live = base.join("1-live");
        let stale = base.join("2-stale");
        let outside = root.join("theme");
        for d in [&live, &stale, &outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        assert!(touch_marker(&base, &live));
        assert!(!touch_marker(&base, &outside) && !touch_marker(&base, &base) && !touch_marker(&base, &base.join("missing")));
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        let week = std::time::Duration::from_secs(7 * 24 * 3600);
        let later = std::time::SystemTime::now() + 2 * week;
        // The marker was touched "now" from the point of view of a cleanup two weeks later.
        let marker = std::fs::OpenOptions::new().write(true).open(live.join(WORKING_MARKER)).unwrap();
        marker.set_modified(later).unwrap();
        drop(marker);
        assert_eq!(clean_old_working(&base, later, week), 1);
        assert!(live.is_dir() && !stale.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn save_new_folder_copies_assets() {
        let root = tmp("save-new");
        let (work, json) = new_theme(&root);
        let icon = add_to(&work, &basic("reboot.png"), "image").unwrap().file;
        let json = edit(&json, |v| v["icons"]["reboot"] = json!(icon));
        let target = root.join("saved");
        std::fs::create_dir_all(&target).unwrap();
        assert_eq!(save_to(&work, &json, &target, false, &resources()).unwrap(), done());
        assert_eq!(std::fs::read_to_string(target.join("theme.json")).unwrap(), json);
        for f in ["images/background.png", "images/reboot.png", "DejaVuSans.ttf", "DejaVu-LICENSE.txt"] {
            assert_eq!(read(&target.join(f)), read(&work.join(f)), "{f}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn save_never_deletes_unowned_files() {
        let root = tmp("save-unowned");
        let (work, json) = new_theme(&root);
        std::fs::write(work.join("notes.txt"), "mine").unwrap();
        let target = root.join("saved");
        std::fs::create_dir_all(target.join("images")).unwrap();
        std::fs::write(target.join("readme.txt"), "keep").unwrap();
        std::fs::write(target.join("images/old.png"), "old").unwrap();
        // A different background already there: not replaced without asking.
        std::fs::write(target.join("images/background.png"), "someone else's").unwrap();
        let r = save_to(&work, &json, &target, false, &resources()).unwrap();
        assert_eq!(r, ExportResult::NeedsConfirm { existing: vec!["images/background.png".into()] });
        assert_eq!(read(&target.join("images/background.png")), b"someone else's");
        assert!(!target.join("theme.json").exists());
        assert_eq!(save_to(&work, &json, &target, true, &resources()).unwrap(), done());
        assert_eq!(read(&target.join("images/background.png")), read(&basic("background.png")));
        assert_eq!(read(&target.join("readme.txt")), b"keep");
        assert_eq!(read(&target.join("images/old.png")), b"old");
        assert_eq!(read(&work.join("notes.txt")), b"mine");
        // A theme dropping its background leaves the file where it is.
        let no_bg = edit(&json, |v| v["background"]["image"] = Value::Null);
        assert_eq!(save_to(&target, &no_bg, &target, false, &resources()).unwrap(), done());
        assert!(target.join("images/background.png").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn add_font_reads_family() {
        let root = tmp("add-font");
        let (work, _) = new_theme(&root);
        let added = add_to(&work, &resources().join("DejaVuSans.ttf"), "font").unwrap();
        assert_eq!(added, AddedFile { file: "fonts/DejaVuSans.ttf".into(), family: Some("DejaVu Sans".into()) });
        // Not a font, wrong kind, unknown kind: refused in words.
        for (source, kind) in [(resources().join("DejaVu-LICENSE.txt"), "font"), (basic("reboot.png"), "font"), (basic("reboot.png"), "exe")] {
            assert!(add_to(&work, &source, kind).is_err(), "{} as {kind}", source.display());
        }
        let fake = root.join("fake.ttf");
        std::fs::write(&fake, "not a font").unwrap();
        assert!(add_to(&work, &fake, "font").unwrap_err().contains("fake.ttf"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn add_file_unique_names() {
        let root = tmp("add-unique");
        let (work, _) = new_theme(&root);
        for d in ["a", "b"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::copy(basic("background.png"), root.join("a/bg.png")).unwrap();
        std::fs::copy(basic("reboot.png"), root.join("b/bg.png")).unwrap();
        assert_eq!(add_to(&work, &root.join("a/bg.png"), "image").unwrap().file, "images/bg.png");
        assert_eq!(add_to(&work, &root.join("b/bg.png"), "image").unwrap().file, "images/bg-2.png");
        assert_eq!(read(&work.join("images/bg.png")), read(&basic("background.png")));
        assert_eq!(read(&work.join("images/bg-2.png")), read(&basic("reboot.png")));
        // A file already in the theme folder is used where it is.
        let inside = add_to(&work, &work.join("images/bg-2.png"), "image").unwrap();
        assert_eq!((inside.file.as_str(), inside.family), ("images/bg-2.png", None));
        assert!(!work.join("images/bg-3.png").exists());
        // Not really a PNG: refused.
        std::fs::write(root.join("a/fake.png"), "text").unwrap();
        assert!(add_to(&work, &root.join("a/fake.png"), "image").unwrap_err().contains("fake.png"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn export_refuses_invalid() {
        let root = tmp("export-invalid");
        let (work, json) = new_theme(&root);
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        let bad = edit(&json, |v| v["menu"]["highlight"]["opacity"] = json!(500));
        let ExportResult::Invalid { problems } = export_to(&work, &bad, &target, true, &resources()).unwrap() else { panic!() };
        assert_eq!(problems[0].path, "menu.highlight.opacity");
        // A missing image is refused too: the exported theme would be broken.
        let missing = edit(&json, |v| v["icons"]["windows"] = json!("images/nope.png"));
        let ExportResult::Invalid { problems } = export_to(&work, &missing, &target, true, &resources()).unwrap() else { panic!() };
        assert_eq!(problems[0].path, "icons.windows");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn export_needs_confirm_then_overwrites() {
        let root = tmp("export-confirm");
        let (work, json) = new_theme(&root);
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("theme.json"), "old").unwrap();
        let r = export_to(&work, &json, &target, false, &resources()).unwrap();
        assert_eq!(r, ExportResult::NeedsConfirm { existing: vec!["theme.json".into()] });
        assert_eq!(read(&target.join("theme.json")), b"old");
        assert!(!target.join("images").exists());
        assert_eq!(export_to(&work, &json, &target, true, &resources()).unwrap(), done());
        assert_eq!(std::fs::read_to_string(target.join("theme.json")).unwrap(), json);
        assert_eq!(read(&target.join("images/background.png")), read(&basic("background.png")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn export_includes_licence() {
        let root = tmp("export-licence");
        let (work, json) = new_theme(&root);
        std::fs::remove_file(work.join("DejaVu-LICENSE.txt")).unwrap();
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        assert_eq!(export_to(&work, &json, &target, false, &resources()).unwrap(), done());
        // Taken from the app's bundled copy when the theme folder has none.
        assert_eq!(read(&target.join("DejaVu-LICENSE.txt")), read(&resources().join("DejaVu-LICENSE.txt")));
        assert!(target.join("DejaVuSans.ttf").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Review Focus 4: exporting into the folder the theme lives in keeps every image whole.
    #[test]
    fn export_into_source_folder_keeps_images() {
        let root = tmp("export-same");
        let (work, json) = new_theme(&root);
        let before: Vec<Vec<u8>> = ["images/background.png", "DejaVuSans.ttf"].iter().map(|f| read(&work.join(f))).collect();
        let changed = edit(&json, |v| v["menu"]["size"] = json!(40));
        let r = export_to(&work, &changed, &work, false, &resources()).unwrap();
        assert_eq!(r, ExportResult::NeedsConfirm { existing: vec!["theme.json".into()] });
        assert_eq!(export_to(&work, &changed, &work, true, &resources()).unwrap(), done());
        let after: Vec<Vec<u8>> = ["images/background.png", "DejaVuSans.ttf"].iter().map(|f| read(&work.join(f))).collect();
        assert_eq!(before, after);
        assert_eq!(std::fs::read_to_string(work.join("theme.json")).unwrap(), changed);
        // Same folder written another way (trailing separator): still recognised as the same files.
        let spelled = PathBuf::from(format!("{}{}", work.display(), std::path::MAIN_SEPARATOR));
        assert_eq!(export_to(&work, &changed, &spelled, true, &resources()).unwrap(), done());
        assert_eq!(read(&work.join("images/background.png")), before[0]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn vet_refuses_a_theme_that_panics() {
        let theme = crate::problems::check(crate::problems::DEFAULT_THEME).unwrap();
        let fonts = |n: &str| std::fs::read(resources().join(n)).ok();
        assert!(vet(&theme, &|n| if n == "background.png" { None } else { fonts(n) }).is_err());
        let no_bg = { let mut t = theme.clone(); t.background.image = None; t };
        assert_eq!(vet(&no_bg, &fonts), Ok(()));
        // The panic message is expected; keep it out of the test output.
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = vet(&no_bg, &|_| panic!("decoder bug"));
        std::panic::set_hook(hook);
        let problems = r.unwrap_err();
        assert!(problems[0].message.contains("not exported"), "{problems:?}");
    }

    /// The exported folder drawn by nova-render-cli (the bootloader's renderer on the host) gives the
    /// same pixels as the app's preview of the theme.
    #[test]
    fn export_matches_preview() {
        let root = tmp("export-preview");
        let (work, json) = new_theme(&root);
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        assert_eq!(export_to(&work, &json, &target, false, &resources()).unwrap(), done());

        let ppm = root.join("cli.ppm");
        let bootloader = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bootloader");
        let status = std::process::Command::new("cargo")
            .current_dir(&bootloader)
            .args(["run", "--quiet", "--release", "-p", "nova-render-cli", "--"])
            .arg(&target)
            .args(["1600", "900"])
            .arg(&ppm)
            .args(["--countdown", "5", "--selected", "0"])
            .status()
            .expect("cargo runs nova-render-cli");
        assert!(status.success());
        let cli = read(&ppm);
        let header = b"P6\n1600 900\n255\n";
        assert!(cli.starts_with(header));

        // The app's default sample entries, as nova-render-cli's defaults.
        let entries: Vec<nova_render::scene::ViewEntry> =
            [("CachyOS", "cachyos"), ("Windows Boot Manager", "windows"), ("Firmware settings", "firmware"), ("Reboot", "reboot")]
                .map(|(t, i)| nova_render::scene::ViewEntry { title: t.into(), icon: Some(i.into()) })
                .into();
        let mut cache = crate::preview::PreviewCache::default();
        let rgba = crate::preview::render(&mut cache, &json, &work, &entries, 0, Some(5), 1600, 900).unwrap();
        let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        assert!(cli[header.len()..] == rgb[..], "nova-render-cli and the preview differ");
        // Not a blank frame: the background and text were drawn.
        assert!(rgb.chunks(3).any(|p| p == [255, 255, 255]));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A two-frame GIF, red then blue, 8x6.
    fn red_blue_gif(path: &Path) {
        let mut out = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut out, 8, 6, &[]).unwrap();
            for colour in [[255u8, 0, 0, 255], [0, 0, 255, 255]] {
                let mut rgba: Vec<u8> = colour.repeat(48);
                let mut f = gif::Frame::from_rgba_speed(8, 6, &mut rgba, 10);
                f.delay = 25;
                e.write_frame(&f).unwrap();
            }
        }
        std::fs::write(path, out).unwrap();
    }

    /// A GIF background is converted to an animated PNG in the theme folder; an icon must still be
    /// a PNG or JPEG.
    #[test]
    fn gif_background_becomes_an_animated_png() {
        let root = tmp("gif");
        let (work, _) = new_theme(&root);
        let gif = root.join("waves.gif");
        red_blue_gif(&gif);
        let added = add_to(&work, &gif, "background").unwrap();
        assert_eq!(added, AddedFile { file: "images/waves.png".into(), family: None });
        let clip = nova_render::assets::decode_clip(&read(&work.join("images/waves.png")), Rgb(0, 0, 0)).unwrap();
        assert_eq!((clip.frames.len(), clip.delays_ms.clone()), (2, vec![250, 250]));
        // Added again: another name, the first kept.
        assert_eq!(add_to(&work, &gif, "background").unwrap().file, "images/waves-2.png");
        assert!(add_to(&work, &gif, "image").unwrap_err().contains("not a PNG or JPEG"));
        // A GIF inside the theme folder is converted too, not used as it is.
        std::fs::copy(&gif, work.join("inside.gif")).unwrap();
        assert_eq!(add_to(&work, &work.join("inside.gif"), "background").unwrap().file, "images/inside.png");
        // A new theme can start from a GIF.
        let t = create_theme(&root.join("from-gif"), &gif, &resources()).unwrap();
        assert!(t.theme_json.contains("\"images/waves.png\""));
        // A broken GIF is refused in words, nothing written.
        let bad = root.join("bad.gif");
        std::fs::write(&bad, "GIF89a no").unwrap();
        assert_eq!(add_to(&work, &bad, "background").unwrap_err(), "bad.gif is damaged or not a GIF image");
        assert!(!work.join("images/bad.png").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The exported folder, loaded as the bootloader loads it, draws the same frame as the app's
    /// preview at the same moment: an animated background, a live effect and every animation.
    #[test]
    fn exported_animated_theme_matches_preview_at_the_same_time() {
        let root = tmp("export-anim");
        let (work, json) = new_theme(&root);
        let gif = root.join("waves.gif");
        red_blue_gif(&gif);
        let bg = add_to(&work, &gif, "background").unwrap().file;
        let json = edit(&json, |v| {
            v["background"]["image"] = json!(bg);
            v["background"]["effect"] = json!({ "kind": "snow", "speed": 150, "density": 80, "colors": ["#ffffff"], "seed": 3 });
            v["menu"]["highlight_style"] = json!("outline");
            v["animation"] = json!({ "speed": 120, "entrance": { "style": "rise", "duration_ms": 600 }, "highlight": { "duration_ms": 300 },
                                     "selected": { "icon_scale": 130 }, "idle": { "style": "breathe" }, "exit": { "style": "zoom" } });
        });
        let target = root.join("out");
        std::fs::create_dir_all(&target).unwrap();
        assert_eq!(export_to(&work, &json, &target, false, &resources()).unwrap(), done());
        let entries: Vec<ViewEntry> = ["A", "B", "C"].map(|t| ViewEntry { title: t.into(), icon: None }).into();
        let exported = check(&std::fs::read_to_string(target.join("theme.json")).unwrap()).unwrap();
        let (assets, problems) = Assets::load(&exported, &|n: &str| read_file(&target, n));
        assert_eq!(problems, []);
        let mut cache = crate::preview::PreviewCache::default();
        for (now, from, selected_at, launched_at) in [(100, 1, 0, None), (400, 0, 250, None), (5000, 0, 250, Some(4900))] {
            let m = crate::preview::MotionArgs { now, shown_at: 0, selected_at, from, launched_at };
            let app = crate::preview::render_at(&mut cache, &json, &work, &entries, 1, Some(5), 320, 180, Some(m), Some((9, 30)), false).unwrap();
            let animator = nova_render::anim::Animator { shown_at: 0, selected: 1, from, selected_at, launched_at };
            let pose = animator.pose(&exported, now);
            let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
            let view = MenuView { entries: &entries, selected: 1, countdown: Some(5), pose: Some(&pose), clock: Some((9, 30)), focus: Focus::Menu, hover: None, pointer: None };
            Frame::new(&exported, &assets, 320, 180).render(&exported, &assets, &view, &mut out);
            let boot: Vec<u8> = out.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
            assert!(app.rgba == boot, "differs at {now} ms");
            assert!(app.busy);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
