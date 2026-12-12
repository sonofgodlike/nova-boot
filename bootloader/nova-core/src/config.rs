use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    Linux { kernel: String, initrd: Vec<String>, options: String },
    Efi { path: String, options: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigEntry {
    pub title: String,
    pub kind: EntryKind,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultEntry {
    First,
    Index(usize),
    Title(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `None` waits forever; `Some(0)` boots the default at once.
    pub timeout_secs: Option<u32>,
    pub default: DefaultEntry,
    pub entries: Vec<ConfigEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub line: usize,
    pub message: String,
}

const DEFAULT_TIMEOUT: u32 = 5;

#[derive(Default)]
struct Pending {
    line: usize,
    title: Option<String>,
    kind: Option<String>,
    kernel: Option<String>,
    initrd: Vec<String>,
    options: Option<String>,
    path: Option<String>,
    icon: Option<String>,
}

#[derive(PartialEq)]
enum Section {
    Global,
    Entry,
    Unknown,
}

fn err(errors: &mut Vec<ConfigError>, line: usize, message: impl Into<String>) {
    errors.push(ConfigError { line, message: message.into() });
}

/// Drops a `#` comment; `#` only starts one at line start or after whitespace.
fn strip_comment(s: &str) -> &str {
    let mut prev_ws = true;
    for (i, c) in s.char_indices() {
        if c == '#' && prev_ws {
            return &s[..i];
        }
        prev_ws = c.is_whitespace();
    }
    s
}

fn finish_entry(p: Pending, entries: &mut Vec<ConfigEntry>, errors: &mut Vec<ConfigError>) {
    let line = p.line;
    let title = match p.title.filter(|t| !t.is_empty()) {
        Some(t) => t,
        None => return err(errors, line, "entry has no title"),
    };
    let options = p.options.unwrap_or_default();
    let kind = match p.kind.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("linux") => match p.kernel.filter(|k| !k.is_empty()) {
            Some(kernel) => EntryKind::Linux { kernel, initrd: p.initrd, options },
            None => return err(errors, line, "linux entry has no kernel"),
        },
        Some("efi") => match p.path.filter(|k| !k.is_empty()) {
            Some(path) => EntryKind::Efi { path, options },
            None => return err(errors, line, "efi entry has no path"),
        },
        Some(other) => return err(errors, line, format!("unknown kind '{other}'")),
        None => return err(errors, line, "entry has no kind"),
    };
    entries.push(ConfigEntry { title, kind, icon: p.icon.filter(|i| !i.is_empty()) });
}

pub fn parse_config(text: &str) -> (Config, Vec<ConfigError>) {
    let mut config = Config {
        timeout_secs: Some(DEFAULT_TIMEOUT),
        default: DefaultEntry::First,
        entries: Vec::new(),
    };
    let mut errors = Vec::new();
    let mut section = Section::Global;
    let mut pending: Option<Pending> = None;

    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    for (idx, raw) in text.lines().enumerate() {
        let n = idx + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if let Some(p) = pending.take() {
                finish_entry(p, &mut config.entries, &mut errors);
            }
            if line.eq_ignore_ascii_case("[entry]") {
                section = Section::Entry;
                pending = Some(Pending { line: n, ..Pending::default() });
            } else {
                section = Section::Unknown;
                err(&mut errors, n, format!("unknown section {line}"));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            err(&mut errors, n, "expected key = value");
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match section {
            Section::Unknown => {}
            Section::Global => match key.as_str() {
                "timeout" => match value.parse::<i64>() {
                    Ok(v) if v < 0 => config.timeout_secs = None,
                    Ok(v) if v <= u32::MAX as i64 => config.timeout_secs = Some(v as u32),
                    _ => err(&mut errors, n, format!("bad timeout '{value}'")),
                },
                "default" => match value.parse::<usize>() {
                    Ok(0) => err(&mut errors, n, "default numbers start at 1"),
                    Ok(v) => config.default = DefaultEntry::Index(v - 1),
                    Err(_) if value.is_empty() => err(&mut errors, n, "empty default"),
                    Err(_) => config.default = DefaultEntry::Title(value.into()),
                },
                _ => err(&mut errors, n, format!("unknown key '{key}'")),
            },
            Section::Entry => {
                let p = pending.as_mut().expect("entry section has pending entry");
                match key.as_str() {
                    "title" => p.title = Some(value.into()),
                    "kind" => p.kind = Some(value.into()),
                    "kernel" => p.kernel = Some(normalize_path(value)),
                    "initrd" => p.initrd.push(normalize_path(value)),
                    "path" => p.path = Some(normalize_path(value)),
                    "options" => p.options = Some(value.into()),
                    "icon" => p.icon = Some(value.into()),
                    _ => err(&mut errors, n, format!("unknown key '{key}'")),
                }
            }
        }
    }
    if let Some(p) = pending.take() {
        finish_entry(p, &mut config.entries, &mut errors);
    }
    (config, errors)
}

/// Turns `/` and runs of separators into single `\`, with one leading and no trailing `\`.
pub fn normalize_path(p: &str) -> String {
    let mut out = String::new();
    for part in p.split(|c| c == '/' || c == '\\').filter(|s| !s.is_empty()) {
        out.push('\\');
        out.push_str(part);
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = "# comment
timeout = 5
default = CachyOS          # a title, or a 1-based number

[entry]
title   = CachyOS
kind    = linux
kernel  = \\EFI\\nova-boot\\kernels\\vmlinuz-linux-cachyos
initrd  = \\EFI\\nova-boot\\kernels\\initramfs-linux-cachyos.img
options = root=UUID=xxxx rw quiet
icon    = cachyos

[entry]
title = Some EFI app
kind  = efi
path  = \\EFI\\tools\\shell.efi
";

    fn expected() -> Config {
        Config {
            timeout_secs: Some(5),
            default: DefaultEntry::Title("CachyOS".into()),
            entries: alloc::vec![
                ConfigEntry {
                    title: "CachyOS".into(),
                    kind: EntryKind::Linux {
                        kernel: "\\EFI\\nova-boot\\kernels\\vmlinuz-linux-cachyos".into(),
                        initrd: alloc::vec!["\\EFI\\nova-boot\\kernels\\initramfs-linux-cachyos.img".into()],
                        options: "root=UUID=xxxx rw quiet".into(),
                    },
                    icon: Some("cachyos".into()),
                },
                ConfigEntry {
                    title: "Some EFI app".into(),
                    kind: EntryKind::Efi { path: "\\EFI\\tools\\shell.efi".into(), options: "".into() },
                    icon: None,
                },
            ],
        }
    }

    #[test]
    fn parses_full_example() {
        let (c, e) = parse_config(EXAMPLE);
        assert!(e.is_empty(), "{e:?}");
        assert_eq!(c, expected());
    }

    #[test]
    fn crlf_bom_tabs_comments() {
        let text = EXAMPLE
            .replace(" = ", "\t=\t")
            .replace("quiet\n", "quiet # trailing\n")
            .replace('\n', "\r\n");
        let text = alloc::format!("\u{FEFF}{text}");
        let (c, e) = parse_config(&text);
        assert!(e.is_empty(), "{e:?}");
        assert_eq!(c, expected());
    }

    #[test]
    fn forward_slash_paths() {
        let (c, e) = parse_config("[entry]\ntitle=a\nkind=linux\nkernel = EFI/nova-boot/k\n");
        assert!(e.is_empty(), "{e:?}");
        match &c.entries[0].kind {
            EntryKind::Linux { kernel, .. } => assert_eq!(kernel, "\\EFI\\nova-boot\\k"),
            _ => panic!(),
        }
        assert_eq!(normalize_path("\\\\EFI//x/"), "\\EFI\\x");
        assert_eq!(normalize_path("EFI/a/b"), "\\EFI\\a\\b");
    }

    #[test]
    fn numeric_default() {
        let (c, e) = parse_config("default = 2\n");
        assert!(e.is_empty());
        assert_eq!(c.default, DefaultEntry::Index(1));
        let (c, e) = parse_config("default = 0\n");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].line, 1);
        assert_eq!(c.default, DefaultEntry::First);
    }

    #[test]
    fn timeout_values() {
        assert_eq!(parse_config("").0.timeout_secs, Some(5));
        assert_eq!(parse_config("timeout = -1").0.timeout_secs, None);
        assert_eq!(parse_config("timeout = 0").0.timeout_secs, Some(0));
        let (c, e) = parse_config("timeout = abc");
        assert_eq!(c.timeout_secs, Some(5));
        assert_eq!(e.len(), 1);
    }

    #[test]
    fn bad_entry_skipped() {
        let text = "[entry]\ntitle = NoKernel\nkind = linux\n\n[entry]\ntitle = Weird\nkind = bsd\n\n[entry]\ntitle = Good\nkind = efi\npath = a/b.efi\n";
        let (c, e) = parse_config(text);
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].title, "Good");
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].line, 1);
        assert_eq!(e[1].line, 5);
    }

    #[test]
    fn unknown_key_is_error_not_fatal() {
        let (c, e) = parse_config("bogus = 1\ntimeout = 3\n[entry]\ntitle = A\nkind = efi\npath = x\nwat = 2\n");
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].line, 1);
        assert_eq!(e[1].line, 7);
        assert_eq!(c.timeout_secs, Some(3));
        assert_eq!(c.entries.len(), 1);
    }

    #[test]
    fn empty_file() {
        let (c, e) = parse_config("");
        assert!(c.entries.is_empty());
        assert!(e.is_empty());
    }
}


