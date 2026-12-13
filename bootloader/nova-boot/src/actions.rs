//! What buttons do that leaves the menu: power off, restart, restart into
//! the firmware settings; and the chosen theme, kept in a UEFI variable.

use alloc::format;
use alloc::string::String;
use nova_render::themes::{name_from_variable, MAX_THEME_NAME};
use uefi::runtime::{self, ResetType, VariableAttributes, VariableVendor};
use uefi::{cstr16, guid, CStr16, Status};

/// Nova's own vendor GUID for its UEFI variables. Made up for nova-boot
/// ("nova" "boot" in the first bytes); no other program uses it.
pub const NOVA_VENDOR: VariableVendor = VariableVendor(guid!("6e6f7661-626f-6f74-8e3a-5c1d7a4b2f90"));

/// `NovaTheme`: the name of the theme folder in `\EFI\nova-boot\themes\`
/// chosen last, as UTF-8; absent (or empty) for the default theme.
const NOVA_THEME: &CStr16 = cstr16!("NovaTheme");

/// Does not return on real firmware.
pub fn power_off() {
    runtime::reset(ResetType::SHUTDOWN, Status::SUCCESS, None)
}

/// Does not return on real firmware.
pub fn restart() {
    runtime::reset(ResetType::COLD, Status::SUCCESS, None)
}

const BOOT_TO_FW_UI: u64 = 0x1;
const OS_INDICATIONS: &CStr16 = cstr16!("OsIndications");
const OS_INDICATIONS_SUPPORTED: &CStr16 = cstr16!("OsIndicationsSupported");

/// Asks the firmware to open its settings on the next boot, then reboots.
pub fn reboot_to_firmware() -> Result<(), String> {
    if read_u64(OS_INDICATIONS_SUPPORTED).unwrap_or(0) & BOOT_TO_FW_UI == 0 {
        return Err("Not supported by this PC".into());
    }
    let value = read_u64(OS_INDICATIONS).unwrap_or(0) | BOOT_TO_FW_UI;
    runtime::set_variable(OS_INDICATIONS, &VariableVendor::GLOBAL_VARIABLE, stored(), &value.to_le_bytes())
        .map_err(|e| format!("Could not ask the firmware for its settings: {:?}", e.status()))?;
    restart();
    Ok(())
}

/// Non-volatile, readable by boot services and at runtime.
fn stored() -> VariableAttributes {
    VariableAttributes::NON_VOLATILE | VariableAttributes::BOOTSERVICE_ACCESS | VariableAttributes::RUNTIME_ACCESS
}

fn read_u64(name: &CStr16) -> Option<u64> {
    let mut buf = [0u8; 8];
    let (data, _) = runtime::get_variable(name, &VariableVendor::GLOBAL_VARIABLE, &mut buf).ok()?;
    let mut bytes = [0u8; 8];
    bytes[..data.len()].copy_from_slice(data);
    Some(u64::from_le_bytes(bytes))
}

/// The theme chosen last: `Some("")` or `None` (nothing chosen, or a value
/// that is no theme name) for the default theme.
pub fn chosen_theme() -> Option<String> {
    // A name is at most 64 characters of up to 4 bytes each; a bigger value
    // does not fit and is not read.
    let mut buf = [0u8; MAX_THEME_NAME * 4];
    let (data, _) = runtime::get_variable(NOVA_THEME, &NOVA_VENDOR, &mut buf).ok()?;
    name_from_variable(data)
}

/// Keeps `name` as the theme to use from now on (`""`: the default theme).
pub fn remember_theme(name: &str) -> Result<(), String> {
    let result = if name.is_empty() {
        match runtime::delete_variable(NOVA_THEME, &NOVA_VENDOR) {
            Err(e) if e.status() == Status::NOT_FOUND => Ok(()),
            other => other,
        }
    } else {
        runtime::set_variable(NOVA_THEME, &NOVA_VENDOR, stored(), name.as_bytes())
    };
    result.map_err(|e| format!("could not remember the theme: {:?}", e.status()))
}
