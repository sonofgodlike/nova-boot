use alloc::string::String;
use alloc::vec::Vec;

use crate::config::{Config, DefaultEntry, EntryKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Boot(EntryKind),
    Reboot,
    FirmwareSetup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub title: String,
    pub action: Action,
    pub icon: Option<String>,
}

/// What nova-boot detected on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Found {
    pub windows: bool,
    pub grub: bool,
}

pub const WINDOWS_PATH: &str = "\\EFI\\Microsoft\\Boot\\bootmgfw.efi";
pub const GRUB_PATH: &str = "\\EFI\\cachyos\\grubx64.efi";

pub fn build_entries(cfg: &Config, found: Found) -> Vec<MenuEntry> {
    let mut out: Vec<MenuEntry> = cfg
        .entries
        .iter()
        .map(|e| MenuEntry {
            title: e.title.clone(),
            action: Action::Boot(e.kind.clone()),
            icon: e.icon.clone(),
        })
        .collect();

    let has_windows = cfg.entries.iter().any(|e| {
        matches!(&e.kind, EntryKind::Efi { path, .. } if path.eq_ignore_ascii_case(WINDOWS_PATH))
    });
    if found.windows && !has_windows {
        out.push(auto_efi("Windows Boot Manager", WINDOWS_PATH, "windows"));
    }
    if found.grub {
        out.push(auto_efi("Boot GRUB", GRUB_PATH, "grub"));
    }
    out.push(MenuEntry { title: "Firmware settings".into(), action: Action::FirmwareSetup, icon: Some("firmware".into()) });
    out.push(MenuEntry { title: "Reboot".into(), action: Action::Reboot, icon: Some("reboot".into()) });
    out
}

fn auto_efi(title: &str, path: &str, icon: &str) -> MenuEntry {
    MenuEntry {
        title: title.into(),
        action: Action::Boot(EntryKind::Efi { path: path.into(), options: String::new() }),
        icon: Some(icon.into()),
    }
}

/// Index of the entry to preselect; anything unresolvable falls back to 0.
pub fn default_index(cfg: &Config, entries: &[MenuEntry]) -> usize {
    match &cfg.default {
        DefaultEntry::First => 0,
        DefaultEntry::Index(i) if *i < entries.len() => *i,
        DefaultEntry::Index(_) => 0,
        DefaultEntry::Title(t) => entries.iter().position(|e| e.title.eq_ignore_ascii_case(t)).unwrap_or(0),
    }
}

/// The countdown to use: the config's timeout only when the default entry
/// boots something, so "Reboot" or "Firmware settings" never run on their own.
pub fn auto_boot_timeout(cfg: &Config, entries: &[MenuEntry], default: usize) -> Option<u32> {
    match entries.get(default) {
        Some(MenuEntry { action: Action::Boot(_), .. }) => cfg.timeout_secs,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigEntry;
    use alloc::vec;

    fn efi(title: &str, path: &str) -> ConfigEntry {
        ConfigEntry {
            title: title.into(),
            kind: EntryKind::Efi { path: path.into(), options: "".into() },
            icon: None,
        }
    }

    fn cfg(entries: Vec<ConfigEntry>, default: DefaultEntry) -> Config {
        Config { timeout_secs: Some(5), default, entries }
    }

    fn titles(e: &[MenuEntry]) -> Vec<&str> {
        e.iter().map(|m| m.title.as_str()).collect()
    }

    #[test]
    fn auto_windows_added_once() {
        let found = Found { windows: true, grub: false };
        let e = build_entries(&cfg(vec![], DefaultEntry::First), found);
        assert_eq!(titles(&e), ["Windows Boot Manager", "Firmware settings", "Reboot"]);
        assert_eq!(e[0].icon.as_deref(), Some("windows"));
        assert_eq!(
            e[0].action,
            Action::Boot(EntryKind::Efi { path: WINDOWS_PATH.into(), options: "".into() })
        );

        let c = cfg(vec![efi("Win", "\\efi\\microsoft\\boot\\BOOTMGFW.EFI")], DefaultEntry::First);
        let e = build_entries(&c, found);
        assert_eq!(titles(&e), ["Win", "Firmware settings", "Reboot"]);
    }

    #[test]
    fn grub_entry_when_found() {
        let c = cfg(vec![efi("A", "\\a.efi")], DefaultEntry::First);
        let e = build_entries(&c, Found { windows: false, grub: true });
        assert_eq!(titles(&e), ["A", "Boot GRUB", "Firmware settings", "Reboot"]);
        assert_eq!(
            e[1].action,
            Action::Boot(EntryKind::Efi { path: GRUB_PATH.into(), options: "".into() })
        );
    }

    #[test]
    fn always_has_reboot_and_firmware() {
        let e = build_entries(&cfg(vec![], DefaultEntry::First), Found::default());
        assert_eq!(titles(&e), ["Firmware settings", "Reboot"]);
        assert_eq!(e[0].action, Action::FirmwareSetup);
        assert_eq!(e[0].icon.as_deref(), Some("firmware"));
        assert_eq!(e[1].action, Action::Reboot);
        assert_eq!(e[1].icon.as_deref(), Some("reboot"));
    }

    #[test]
    fn default_by_title_and_index() {
        let c = cfg(vec![efi("One", "\\1"), efi("Two", "\\2")], DefaultEntry::Title("tWo".into()));
        let e = build_entries(&c, Found::default());
        assert_eq!(default_index(&c, &e), 1);

        let c = Config { default: DefaultEntry::Title("Nope".into()), ..c };
        assert_eq!(default_index(&c, &e), 0);
        let c = Config { default: DefaultEntry::Index(1), ..c };
        assert_eq!(default_index(&c, &e), 1);
        let c = Config { default: DefaultEntry::Index(99), ..c };
        assert_eq!(default_index(&c, &e), 0);
        let c = Config { default: DefaultEntry::First, ..c };
        assert_eq!(default_index(&c, &e), 0);
    }

    #[test]
    fn no_auto_boot_into_reboot_or_firmware() {
        let mut c = cfg(vec![efi("App", "\\a.efi")], DefaultEntry::Title("Reboot".into()));
        c.timeout_secs = Some(0);
        let e = build_entries(&c, Found::default());
        assert_eq!(auto_boot_timeout(&c, &e, default_index(&c, &e)), None);

        let c = Config { default: DefaultEntry::Index(1), ..c }; // Firmware settings
        assert_eq!(auto_boot_timeout(&c, &e, default_index(&c, &e)), None);

        let c = Config { default: DefaultEntry::First, timeout_secs: Some(3), ..c };
        assert_eq!(auto_boot_timeout(&c, &e, default_index(&c, &e)), Some(3));

        let c = Config { timeout_secs: None, ..c };
        assert_eq!(auto_boot_timeout(&c, &e, 0), None);
    }

    #[test]
    fn no_auto_boot_without_entries() {
        let c = cfg(vec![], DefaultEntry::First);
        let e = build_entries(&c, Found::default());
        assert_eq!(auto_boot_timeout(&c, &e, 0), None);
        assert_eq!(auto_boot_timeout(&c, &e, 99), None);
    }
}
