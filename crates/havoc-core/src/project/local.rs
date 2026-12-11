use super::{DiscoveryError, linked_or_offline, open_child};
use cap_fs_ext::OsMetadataExt;
use cap_std::{
    ambient_authority,
    fs::{Dir, Metadata},
};
use std::{
    ffi::OsString,
    io,
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW, GetFinalPathNameByHandleW,
};

pub(super) fn open(path: &Path) -> Result<(Dir, PathBuf), DiscoveryError> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(DiscoveryError::NonLocalRoot);
    };
    let drive = match prefix.kind() {
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
        _ => return Err(DiscoveryError::NonLocalRoot),
    };
    if components.next() != Some(Component::RootDir) {
        return Err(DiscoveryError::NonLocalRoot);
    }
    let drive_path = format!("{}:\\", char::from(drive));
    let wide: Vec<u16> = drive_path.encode_utf16().chain([0]).collect();
    // The drive string is absolute and its UTF-16 buffer is NUL terminated.
    let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
    match kind {
        1 => return Err(DiscoveryError::MissingRoot),
        2 | 3 | 5 | 6 => {}
        _ => return Err(DiscoveryError::NonLocalRoot),
    }

    let mut directory = Dir::open_ambient_dir(drive_path, ambient_authority())?;
    for (index, component) in components.enumerate() {
        let Component::Normal(name) = component else {
            return Err(DiscoveryError::NonLocalRoot);
        };
        let name = name.to_str().ok_or(DiscoveryError::InaccessibleRoot)?;
        if index >= 64 || name.contains(':') {
            return Err(DiscoveryError::NonLocalRoot);
        }
        let metadata = directory.symlink_metadata(name)?;
        if linked_or_offline(&metadata) {
            return Err(DiscoveryError::LinkedRoot);
        }
        if !metadata.is_dir() {
            return Err(DiscoveryError::NotDirectory);
        }
        directory = open_child(&directory, name)?;
    }

    let canonical = canonical_path(&directory)?;
    Ok((directory, canonical))
}

pub(super) fn has_reparse_or_remote_attributes(metadata: &Metadata) -> bool {
    metadata.file_attributes()
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

fn canonical_path(directory: &Dir) -> Result<PathBuf, DiscoveryError> {
    let handle = directory.try_clone()?.into_std_file();
    let mut wide = vec![0u16; 32_768];
    // The open directory owns the handle through the call. The buffer has the stated capacity.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            handle.as_raw_handle(),
            wide.as_mut_ptr(),
            wide.len() as u32,
            0,
        )
    } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let Some(canonical) = wide.get(4..len) else {
        return Err(DiscoveryError::InaccessibleRoot);
    };
    if wide[..4] != [92, 92, 63, 92] || canonical.get(1) != Some(&58) {
        return Err(DiscoveryError::NonLocalRoot);
    }
    Ok(PathBuf::from(OsString::from_wide(canonical)))
}
