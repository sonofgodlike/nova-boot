//! Finding and reading files on the FAT volumes the firmware can see.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use uefi::boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
use uefi::fs::FileSystem;
use uefi::proto::device_path::build::{self, DevicePathBuilder};
use uefi::proto::device_path::DevicePath;
use uefi::proto::loaded_image::LoadedImage;
use uefi::proto::media::fs::SimpleFileSystem;
use uefi::proto::ProtocolPointer;
use uefi::{CString16, Handle};

/// The volume nova-boot was loaded from, if the firmware says.
pub fn own_volume() -> Option<Handle> {
    open::<LoadedImage>(boot::image_handle()).ok()?.device()
}

/// Finds `path` (like `\EFI\x\y.efi`) as a file, on our own volume `own`
/// first, then on every other volume. Returns the volume and the full device
/// path of the file, ready for `boot::load_image`.
pub fn find(own: Option<Handle>, path: &str) -> Option<(Handle, Box<DevicePath>)> {
    let others = boot::find_handles::<SimpleFileSystem>().unwrap_or_default();
    own.into_iter()
        .chain(others.into_iter().filter(|h| Some(*h) != own))
        .find(|h| exists(*h, path))
        .and_then(|h| Some((h, file_device_path(h, path).ok()?)))
}

/// Why [`read_limited`] did not return a file.
#[derive(Debug)]
pub enum ReadError {
    /// The file is `size` bytes, more than the `max` asked for; it was not read.
    TooBig { size: u64, max: u64 },
    /// Missing, or the firmware could not read it.
    Failed(String),
}

impl core::fmt::Display for ReadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ReadError::TooBig { size, max } if max % (1024 * 1024) == 0 => {
                write!(f, "too big: {size} bytes, at most {} MB allowed", max / (1024 * 1024))
            }
            ReadError::TooBig { size, max } => write!(f, "too big: {size} bytes, at most {max} allowed"),
            ReadError::Failed(why) => f.write_str(why),
        }
    }
}

/// Reads the whole file `path` from `volume` if it is at most `max` bytes.
/// The size is checked before anything is allocated, so a huge file on the
/// drive cannot use up the firmware's memory (which would stop every boot).
pub fn read_limited(volume: Handle, path: &str, max: u64) -> Result<Vec<u8>, ReadError> {
    let name = to_cstring16(path).map_err(ReadError::Failed)?;
    let mut fs = FileSystem::new(open::<SimpleFileSystem>(volume).map_err(ReadError::Failed)?);
    let info = fs.metadata(name.as_ref()).map_err(|e| ReadError::Failed(format!("{path}: {e}")))?;
    if info.file_size() > max {
        return Err(ReadError::TooBig { size: info.file_size(), max });
    }
    let bytes = fs.read(name.as_ref()).map_err(|e| ReadError::Failed(format!("{path}: {e}")))?;
    // The file grew between the two calls (it cannot on a boot drive, but never trust it).
    if bytes.len() as u64 > max {
        return Err(ReadError::TooBig { size: bytes.len() as u64, max });
    }
    Ok(bytes)
}

/// Whether `path` exists on `volume` and is a file, not a directory.
pub fn exists(volume: Handle, path: &str) -> bool {
    let (Ok(name), Ok(proto)) = (to_cstring16(path), open::<SimpleFileSystem>(volume)) else {
        return false;
    };
    let mut fs = FileSystem::new(proto);
    matches!(fs.metadata(name.as_ref()), Ok(info) if !info.is_directory())
}

/// The names of the folders in folder `path` on `volume` (not `.` and `..`),
/// looking at no more than `max` entries. Empty when it is not there.
pub fn folders_in(volume: Handle, path: &str, max: usize) -> Vec<String> {
    let (Ok(name), Ok(proto)) = (to_cstring16(path), open::<SimpleFileSystem>(volume)) else {
        return Vec::new();
    };
    let mut fs = FileSystem::new(proto);
    let Ok(entries) = fs.read_dir(name.as_ref()) else { return Vec::new() };
    entries
        .take(max)
        .filter_map(|e| e.ok())
        .filter(|info| info.is_directory())
        .map(|info| format!("{}", info.file_name()))
        .filter(|n| n != "." && n != "..")
        .collect()
}

/// The volume's device path followed by a file path node for `path`.
fn file_device_path(volume: Handle, path: &str) -> Result<Box<DevicePath>, String> {
    let name = to_cstring16(path)?;
    let volume_path = open::<DevicePath>(volume)?;
    let mut buf = Vec::new();
    let mut builder = DevicePathBuilder::with_vec(&mut buf);
    for node in volume_path.node_iter() {
        builder = builder
            .push(&node)
            .map_err(|e| format!("device path: {e:?}"))?;
    }
    builder = builder
        .push(&build::media::FilePath { path_name: &name })
        .map_err(|e| format!("device path: {e:?}"))?;
    let full = builder
        .finalize()
        .map_err(|e| format!("device path: {e:?}"))?;
    Ok(full.to_boxed())
}

pub(crate) fn to_cstring16(s: &str) -> Result<CString16, String> {
    CString16::try_from(s)
        .map_err(|_| format!("cannot be passed to UEFI (unsupported characters): {s}"))
}

/// Opens a protocol without taking it away from drivers that use it
/// (an exclusive open would disconnect e.g. the partition driver).
/// Handles opened here (volumes, our own image) stay installed while
/// nova-boot runs.
pub(crate) fn open<P: ProtocolPointer + ?Sized>(handle: Handle) -> Result<ScopedProtocol<P>, String> {
    // SAFETY: GetProtocol does not change ownership; the handles we open
    // (volumes, our own image) are not uninstalled while nova-boot runs.
    unsafe {
        boot::open_protocol::<P>(
            OpenProtocolParams {
                handle,
                agent: boot::image_handle(),
                controller: None,
            },
            OpenProtocolAttributes::GetProtocol,
        )
    }
    .map_err(|e| format!("cannot open protocol: {:?}", e.status()))
}
