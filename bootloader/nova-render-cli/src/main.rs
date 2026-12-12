//! Renders a theme folder to a binary PPM (P6) image, with the same code the bootloader uses.
//!
//! `nova-render-cli <theme-dir> <width> <height> <out.ppm> [--entries "Title:icon,..."] [--selected N] [--countdown N]`

use nova_render::assets::Assets;
use nova_render::canvas::Canvas;
use nova_render::scene::{Frame, MenuView, ViewEntry};
use nova_render::theme::{parse_theme, Rgb};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str =
    "usage: nova-render-cli <theme-dir> <width> <height> <out.ppm> [--entries \"Title:icon,...\"] [--selected N] [--countdown N]";

/// Largest width or height accepted, so a typo cannot ask for gigabytes.
const MAX_SIDE: u32 = 16384;

/// The app's default preview entries.
const DEFAULT_ENTRIES: &str = "CachyOS:cachyos,Windows Boot Manager:windows,Firmware settings:firmware,Reboot:reboot";

#[derive(Debug, PartialEq)]
struct Args {
    dir: PathBuf,
    width: u32,
    height: u32,
    out: PathBuf,
    entries: Vec<ViewEntry>,
    selected: usize,
    countdown: Option<u32>,
}

/// `"Title:icon,Other"`: entries split on `,`, each title and icon class split at the last `:`.
/// No `:` or an empty class means no icon.
fn parse_entries(s: &str) -> Vec<ViewEntry> {
    s.split(',')
        .filter(|e| !e.is_empty())
        .map(|e| match e.rsplit_once(':') {
            Some((title, icon)) => ViewEntry { title: title.to_string(), icon: (!icon.is_empty()).then(|| icon.to_string()) },
            None => ViewEntry { title: e.to_string(), icon: None },
        })
        .collect()
}

fn parse_side(s: &str, what: &str) -> Result<u32, String> {
    match s.parse::<u32>() {
        Ok(v) if (1..=MAX_SIDE).contains(&v) => Ok(v),
        _ => Err(format!("{what} must be a number from 1 to {MAX_SIDE}, got \"{s}\"\n{USAGE}")),
    }
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let [dir, width, height, out, rest @ ..] = args else { return Err(USAGE.to_string()) };
    let mut a = Args {
        dir: dir.into(),
        width: parse_side(width, "width")?,
        height: parse_side(height, "height")?,
        out: out.into(),
        entries: parse_entries(DEFAULT_ENTRIES),
        selected: 0,
        countdown: None,
    };
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))?;
        let number = || value.parse::<u32>().map_err(|_| format!("{flag} must be a whole number, got \"{value}\""));
        match flag.as_str() {
            "--entries" => a.entries = parse_entries(value),
            "--selected" => a.selected = number()? as usize,
            "--countdown" => a.countdown = Some(number()?),
            _ => return Err(format!("unknown option {flag}\n{USAGE}")),
        }
    }
    Ok(a)
}

/// Binary PPM: header then RGB bytes, row by row.
fn ppm(c: &Canvas) -> Vec<u8> {
    let mut out = format!("P6\n{} {}\n255\n", c.width, c.height).into_bytes();
    out.reserve(c.pixels.len() * 3);
    for &p in &c.pixels {
        out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    out
}

fn run(args: &[String]) -> Result<(), String> {
    let a = parse_args(args)?;
    let json = std::fs::read_to_string(a.dir.join("theme.json"))
        .map_err(|e| format!("cannot read {}: {e}", a.dir.join("theme.json").display()))?;
    let theme = parse_theme(&json).map_err(|problems| {
        let lines: Vec<String> = problems.iter().map(|p| format!("  {}: {}", p.path, p.message)).collect();
        format!("theme.json is not valid:\n{}", lines.join("\n"))
    })?;
    let dir = a.dir.clone();
    let (assets, problems) = Assets::load(&theme, &|name: &str| std::fs::read(dir.join(name)).ok());
    for p in &problems {
        eprintln!("warning: {}: {}", p.path, p.message);
    }

    let start = Instant::now();
    let frame = Frame::new(&theme, &assets, a.width, a.height);
    let prepared = start.elapsed();
    let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
    let view = MenuView { entries: &a.entries, selected: a.selected, countdown: a.countdown, pose: None, clock: None };
    frame.render(&theme, &assets, &view, &mut out);
    let rendered = start.elapsed() - prepared;

    if let Some(parent) = a.out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::write(&a.out, ppm(&out)).map_err(|e| format!("cannot write {}: {e}", a.out.display()))?;
    eprintln!(
        "wrote {} ({}x{}): background {} ms, frame {} ms",
        a.out.display(),
        a.width,
        a.height,
        prepared.as_millis(),
        rendered.as_millis()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn entry(title: &str, icon: Option<&str>) -> ViewEntry {
        ViewEntry { title: title.into(), icon: icon.map(Into::into) }
    }

    #[test]
    fn entries_parse() {
        assert_eq!(
            parse_entries("Firmware settings:firmware,Reboot:reboot,Plain,Odd: title:linux,NoIcon:"),
            [
                entry("Firmware settings", Some("firmware")),
                entry("Reboot", Some("reboot")),
                entry("Plain", None),
                entry("Odd: title", Some("linux")),
                entry("NoIcon", None),
            ]
        );
        assert_eq!(parse_entries(""), []);
    }

    #[test]
    fn args_parse() {
        let a = parse_args(&strings(&["dir", "1600", "900", "out/x.ppm"])).unwrap();
        assert_eq!((a.dir, a.width, a.height, a.out), ("dir".into(), 1600, 900, "out/x.ppm".into()));
        assert_eq!((a.entries, a.selected, a.countdown), (parse_entries(DEFAULT_ENTRIES), 0, None));
        let a = parse_args(&strings(&["d", "8", "6", "o.ppm", "--countdown", "5", "--entries", "A:arch,B", "--selected", "1"])).unwrap();
        assert_eq!((a.entries, a.selected, a.countdown), (vec![entry("A", Some("arch")), entry("B", None)], 1, Some(5)));
        for bad in [
            &["d", "8", "6"][..],
            &["d", "0", "6", "o"],
            &["d", "8", "x", "o"],
            &["d", "99999", "6", "o"],
            &["d", "8", "6", "o", "--selected"],
            &["d", "8", "6", "o", "--selected", "-1"],
            &["d", "8", "6", "o", "--bogus", "1"],
            &["d", "8", "6", "o", "extra"],
        ] {
            assert!(parse_args(&strings(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ppm_bytes() {
        let mut c = Canvas::new(2, 1, Rgb(1, 2, 3));
        c.blend(1, 0, Rgb(255, 128, 0), 255);
        assert_eq!(ppm(&c), b"P6\n2 1\n255\n\x01\x02\x03\xff\x80\x00");
    }

    #[test]
    fn renders_basic_theme_to_file() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/themes/basic");
        let out = std::env::temp_dir().join(format!("nova-render-cli-test-{}.ppm", std::process::id()));
        let args = strings(&[dir.to_str().unwrap(), "64", "36", out.to_str().unwrap(), "--countdown", "3"]);
        run(&args).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        std::fs::remove_file(&out).unwrap();
        let header = b"P6\n64 36\n255\n";
        assert!(bytes.starts_with(header));
        assert_eq!(bytes.len(), header.len() + 64 * 36 * 3);
        // A missing theme folder is an error, not a panic.
        let missing = strings(&["no-such-theme-dir", "8", "8", out.to_str().unwrap()]);
        assert!(run(&missing).unwrap_err().contains("theme.json"));
    }
}
