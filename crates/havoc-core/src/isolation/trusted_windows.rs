use super::IsolationError;
use crate::project::{ProjectRoot, linked_or_offline};
use cap_fs_ext::{FollowSymlinks, MetadataExt, OpenOptionsExt, OpenOptionsFollowExt};
use cap_std::fs::OpenOptions;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr::null_mut};
use windows_sys::Win32::{
    Storage::FileSystem::FILE_SHARE_READ,
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramFilesX64, SHGetKnownFolderPath},
};

struct Folder(*mut u16);

impl Drop for Folder {
    fn drop(&mut self) {
        // SAFETY: this pointer is either null or was allocated by SHGetKnownFolderPath.
        unsafe { CoTaskMemFree(self.0.cast()) };
    }
}

fn program_files() -> Result<PathBuf, IsolationError> {
    let mut folder = Folder(null_mut());
    // SAFETY: the output pointer is writable and the GUID names a Windows known folder.
    let code =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFilesX64, 0, null_mut(), &mut folder.0) };
    if code < 0 || folder.0.is_null() {
        return Err(IsolationError::DockerMissing);
    }
    let mut length = 0;
    // SAFETY: on success the Shell owns a NUL-terminated UTF-16 path until Folder is dropped.
    while length < 32_768 && unsafe { *folder.0.add(length) } != 0 {
        length += 1;
    }
    if length == 0 || length == 32_768 {
        return Err(IsolationError::DockerMissing);
    }
    // SAFETY: length was measured before the terminating NUL and the buffer remains live.
    Ok(OsString::from_wide(unsafe { std::slice::from_raw_parts(folder.0, length) }).into())
}

pub(super) fn docker_executable() -> Result<(PathBuf, std::fs::File), IsolationError> {
    let location = program_files()?.join(r"Docker\Docker\resources\bin");
    let root = ProjectRoot::open(&location).map_err(|_| IsolationError::DockerMissing)?;
    let file = root
        .directory()
        .open_with(
            "docker.exe",
            OpenOptions::new()
                .read(true)
                .follow(FollowSymlinks::No)
                .share_mode(FILE_SHARE_READ),
        )
        .map_err(|_| IsolationError::DockerMissing)?;
    let meta = file.metadata().map_err(|_| IsolationError::DockerMissing)?;
    if !meta.is_file() || linked_or_offline(&meta) || meta.nlink() != 1 {
        return Err(IsolationError::DockerMissing);
    }
    Ok((root.canonical_path().join("docker.exe"), file.into_std()))
}
