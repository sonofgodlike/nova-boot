//! Building the command line for a Linux kernel's EFI stub.

use alloc::format;
use alloc::string::String;

/// The longest kernel command line x86 Linux accepts (COMMAND_LINE_SIZE is
/// 2048 bytes including the terminating zero). The EFI stub converts the
/// UCS-2 load options to UTF-8, so the limit counts UTF-8 bytes.
pub const MAX_CMDLINE_BYTES: usize = 2047;

/// `initrd=<path> [initrd=<path>...] <options>` (options trimmed), at most
/// MAX_CMDLINE_BYTES UTF-8 bytes long. The stub splits arguments at spaces,
/// so an initrd path containing whitespace is refused.
pub fn cmdline(initrd: &[String], options: &str) -> Result<String, String> {
    let mut cmdline = String::new();
    for path in initrd {
        if path.contains(char::is_whitespace) {
            return Err(format!("The initrd path must not contain spaces: {path}"));
        }
        cmdline.push_str("initrd=");
        cmdline.push_str(path);
        cmdline.push(' ');
    }
    cmdline.push_str(options.trim());
    let cmdline = String::from(cmdline.trim_end());
    let bytes = cmdline.len();
    if bytes > MAX_CMDLINE_BYTES {
        return Err(format!(
            "The kernel command line is too long ({bytes} bytes, Linux allows at most {MAX_CMDLINE_BYTES})"
        ));
    }
    Ok(cmdline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;
    use alloc::vec::Vec;

    fn paths(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_initrd_has_no_leading_space() {
        assert_eq!(cmdline(&[], "console=ttyS0 quiet").unwrap(), "console=ttyS0 quiet");
    }

    #[test]
    fn two_initrds_come_first() {
        let initrd = paths(&["\\EFI\\a\\ucode.img", "\\EFI\\a\\initramfs.img"]);
        assert_eq!(
            cmdline(&initrd, "root=/dev/sda2").unwrap(),
            "initrd=\\EFI\\a\\ucode.img initrd=\\EFI\\a\\initramfs.img root=/dev/sda2"
        );
    }

    #[test]
    fn padded_options_are_trimmed() {
        let initrd = paths(&["\\i.img"]);
        assert_eq!(cmdline(&initrd, "  quiet  ").unwrap(), "initrd=\\i.img quiet");
    }

    #[test]
    fn empty_options_leave_no_trailing_space() {
        let initrd = paths(&["\\i.img"]);
        assert_eq!(cmdline(&initrd, "").unwrap(), "initrd=\\i.img");
        assert_eq!(cmdline(&initrd, "   ").unwrap(), "initrd=\\i.img");
        assert_eq!(cmdline(&[], "").unwrap(), "");
    }

    #[test]
    fn initrd_with_space_or_tab_is_refused() {
        for bad in ["\\EFI\\my linux\\i.img", "\\EFI\\a\ti.img"] {
            let err = cmdline(&paths(&[bad]), "quiet").unwrap_err();
            assert!(err.contains("must not contain spaces"), "{err}");
        }
    }

    #[test]
    fn exactly_2047_bytes_is_accepted() {
        let options = "a".repeat(2047);
        assert_eq!(cmdline(&[], &options).unwrap().len(), 2047);
    }

    #[test]
    fn exactly_2048_bytes_is_refused() {
        let err = cmdline(&[], &"a".repeat(2048)).unwrap_err();
        assert!(err.contains("too long"), "{err}");
        assert!(err.contains("2048"), "{err}");
        assert!(err.contains("2047"), "{err}");
    }

    #[test]
    fn initrd_counts_toward_the_limit() {
        let initrd = paths(&["\\i.img"]); // "initrd=\i.img " is 14 bytes
        assert!(cmdline(&initrd, &"a".repeat(2047 - 14)).is_ok());
        assert!(cmdline(&initrd, &"a".repeat(2048 - 14)).is_err());
    }

    #[test]
    fn multibyte_text_is_counted_in_bytes() {
        // 1000 two-byte characters: 1000 chars but 2000 bytes, plus 48 = 2048.
        let options = format!("{}{}", "é".repeat(1000), "a".repeat(48));
        let err = cmdline(&[], &options).unwrap_err();
        assert!(err.contains("2048"), "{err}");
        let options = format!("{}{}", "é".repeat(1000), "a".repeat(47));
        assert!(cmdline(&[], &options).is_ok());
    }
}
