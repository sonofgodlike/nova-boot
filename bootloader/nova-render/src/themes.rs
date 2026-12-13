//! The themes on the boot drive: the default one in `\EFI\nova-boot\theme\`, and more in
//! `\EFI\nova-boot\themes\<name>\`. A theme is named by its folder; the default one by `""`.

use crate::theme::{fat_can_hold, is_reserved_name};
use alloc::string::String;
use alloc::vec::Vec;

/// Most themes listed from `themes\` (the default one comes on top of these).
pub const MAX_THEMES: usize = 32;
/// Longest theme folder name, in characters.
pub const MAX_THEME_NAME: usize = 64;
/// Most folder entries of `themes\` looked at, so a folder with very many files cannot keep the
/// bootloader busy.
pub const MAX_SCANNED: usize = 512;

/// The name the default theme (`""`) is shown by.
pub const DEFAULT_NAME: &str = "Default";

/// Whether `name` can be a folder in `themes\`: 1-64 characters a FAT name can hold, no path
/// separators, not `.` or `..`, not a Windows device name, no space or dot at the end.
pub fn valid_name(name: &str) -> bool {
    let n = name.chars().count();
    (1..=MAX_THEME_NAME).contains(&n)
        && name != "."
        && name != ".."
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':'])
        && name.chars().all(fat_can_hold)
        && !is_reserved_name(name)
}

/// The theme names to offer from the folder names found in `themes\`: the valid ones, each once
/// (ignoring case, as FAT does), sorted ignoring case, at most [`MAX_THEMES`]. Only the first
/// [`MAX_SCANNED`] names are looked at.
pub fn theme_names<I: IntoIterator<Item = String>>(found: I) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in found.into_iter().take(MAX_SCANNED) {
        if valid_name(&name) && !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    names.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()).then_with(|| a.cmp(b)));
    names.truncate(MAX_THEMES);
    names
}

/// The theme after `current` in `names`, going round; the first when `current` is not there.
/// `None` without names.
pub fn next_name<'a>(names: &'a [String], current: &str) -> Option<&'a str> {
    let at = names.iter().position(|n| n == current);
    let i = at.map_or(0, |i| (i + 1) % names.len().max(1));
    names.get(i).map(String::as_str)
}

/// How `name` is shown in the theme list.
pub fn shown_name(name: &str) -> &str {
    if name.is_empty() {
        DEFAULT_NAME
    } else {
        name
    }
}

/// The theme name kept in the `NovaTheme` variable: UTF-8, a valid name, or empty (or absent)
/// for the default theme. Anything else is `None`, and the default theme is used.
pub fn name_from_variable(bytes: &[u8]) -> Option<String> {
    let text = core::str::from_utf8(bytes).ok()?;
    (text.is_empty() || valid_name(text)).then(|| String::from(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::string::ToString;
    use alloc::vec;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn names_are_checked_sorted_and_unique() {
        let found = strings(&["space", "Minecraft", ".", "..", "CON", "a/b", "trailing.", "x\u{1}", "MINECRAFT", "aurora", "", "ok name"]);
        assert_eq!(theme_names(found), strings(&["aurora", "Minecraft", "ok name", "space"]));
        let long = "x".repeat(MAX_THEME_NAME);
        let too_long = "y".repeat(MAX_THEME_NAME + 1);
        assert_eq!(theme_names(vec![long.clone(), too_long]), vec![long]);
        assert!(valid_name("中文 theme") && valid_name("A-b_c (2)"));
        assert!(!valid_name("\u{1F600}") && !valid_name("a?b") && !valid_name("lpt1"));
    }

    #[test]
    fn at_most_32_names_from_at_most_512_entries() {
        let many: Vec<String> = (0..100).map(|i| format!("theme {i:03}")).collect();
        let names = theme_names(many);
        assert_eq!(names.len(), MAX_THEMES);
        assert_eq!(names[0], "theme 000");
        // A valid name after the first 512 entries is not looked at.
        let mut junk: Vec<String> = (0..MAX_SCANNED).map(|_| "..".to_string()).collect();
        junk.push("late".into());
        assert!(theme_names(junk).is_empty());
    }

    #[test]
    fn next_goes_round() {
        let names = strings(&["", "a", "b"]);
        assert_eq!(next_name(&names, ""), Some("a"));
        assert_eq!(next_name(&names, "b"), Some(""));
        assert_eq!(next_name(&names, "gone"), Some(""));
        assert_eq!(next_name(&[], "a"), None);
        assert_eq!(next_name(&strings(&["only"]), "only"), Some("only"));
        assert_eq!(shown_name(""), "Default");
        assert_eq!(shown_name("a"), "a");
    }

    #[test]
    fn variable_contents() {
        assert_eq!(name_from_variable(b"space").as_deref(), Some("space"));
        assert_eq!(name_from_variable(b"").as_deref(), Some(""));
        assert_eq!(name_from_variable(b"..").as_deref(), None);
        assert_eq!(name_from_variable(&[0xff, 0xfe]).as_deref(), None);
        assert_eq!(name_from_variable("x".repeat(65).as_bytes()), None);
    }
}
