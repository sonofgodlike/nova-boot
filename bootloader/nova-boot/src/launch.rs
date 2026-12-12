//! Starting other EFI applications.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use uefi::boot::{self, LoadImageSource};
use uefi::proto::device_path::DevicePath;
use uefi::proto::loaded_image::LoadedImage;
use uefi::proto::BootPolicy;
use uefi::{CString16, Handle};

use crate::fs;

/// The UEFI spec asks boot managers to arm a 5-minute watchdog before
/// starting a boot option; an OS loader that takes over disables it.
const WATCHDOG_SECS: usize = 300;
const WATCHDOG_CODE: u64 = 0x10000;

/// Starts the EFI application at `path` (searched on our own volume `own`
/// first, then on every other volume) with
/// `options` as its load options. Returns only if the app could not be
/// started (`Err`) or exited (`Ok`).
pub fn start_efi(own: Option<Handle>, path: &str, options: &str) -> Result<(), String> {
    let (_, device_path) = fs::find(own, path).ok_or_else(|| format!("File not found: {path}"))?;
    let options = fs::to_cstring16(options)?;
    load_and_start(path, device_path, options)
}

/// Starts the Linux kernel at `kernel` through its EFI stub, passing
/// `initrd=<path>` for each initrd followed by `options` as its command line.
/// The stub reads `initrd=` files from the kernel's own volume, so every
/// initrd must be there. Returns only if the kernel could not be started
/// (`Err`) or its stub returned (`Ok`).
pub fn start_linux(
    own: Option<Handle>,
    kernel: &str,
    initrd: &[String],
    options: &str,
) -> Result<(), String> {
    let (volume, device_path) =
        fs::find(own, kernel).ok_or_else(|| format!("File not found: {kernel}"))?;
    for path in initrd {
        if !fs::exists(volume, path) {
            return Err(match fs::find(own, path) {
                Some(_) => {
                    format!("The initrd must be on the same partition as the kernel: {path}")
                }
                None => format!("File not found: {path}"),
            });
        }
    }
    // The UTF-8 copy is freed here; only the UCS-2 one the kernel reads stays.
    let cmdline = fs::to_cstring16(&nova_core::linux::cmdline(initrd, options)?)?;
    load_and_start(kernel, device_path, cmdline)
}

/// Loads the image at `device_path` (`name` is for messages), gives it
/// `options` as load options and starts it with the watchdog armed. Frees
/// the device path before starting; `options` lives until the image returns.
fn load_and_start(
    name: &str,
    device_path: Box<DevicePath>,
    options: CString16,
) -> Result<(), String> {
    let image = boot::load_image(
        boot::image_handle(),
        LoadImageSource::FromDevicePath {
            device_path: &device_path,
            boot_policy: BootPolicy::ExactMatch,
        },
    )
    .map_err(|e| format!("Could not load {name}: {:?}", e.status()))?;
    // The firmware copied what it needs into the loaded image.
    drop(device_path);

    if !options.is_empty() {
        let set = boot::open_protocol_exclusive::<LoadedImage>(image).map(|mut loaded| {
            let bytes = options.as_bytes();
            // SAFETY: `options` (UCS-2, null-terminated) outlives start_image below.
            unsafe { loaded.set_load_options(bytes.as_ptr(), bytes.len() as u32) };
            // `loaded` is closed here, before the app starts and opens it itself.
        });
        if let Err(e) = set {
            let _ = boot::unload_image(image);
            return Err(format!(
                "Could not set options for {name}: {:?}",
                e.status()
            ));
        }
    }

    let _ = boot::set_watchdog_timer(WATCHDOG_SECS, WATCHDOG_CODE, None);
    let result = boot::start_image(image);
    let _ = boot::set_watchdog_timer(0, WATCHDOG_CODE, None);
    // The app may have left the console in another text mode or in graphics
    // (as some boot programs do); a reset puts it back in mode 0 for the menu.
    let _ = uefi::system::with_stdout(|out| out.reset(false));
    drop(options);
    result.map_err(|e| format!("{name} failed: {:?}", e.status()))
}
