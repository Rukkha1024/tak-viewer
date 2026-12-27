//! Places a person keeps files in: Desktop, Documents, Downloads and the drives.

use std::path::PathBuf;

/// `(path, shown name)` in the order of `This PC`. It asks the disks: call it from a worker.
#[cfg(windows)]
pub(crate) fn this_pc() -> Vec<(PathBuf, String)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
    use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads};
    /// A disk inside this computer. A card reader or a lost network drive answers slowly.
    const DRIVE_FIXED: u32 = 3;

    let folders = [(&FOLDERID_Desktop, "Desktop"), (&FOLDERID_Documents, "Documents"), (&FOLDERID_Downloads, "Downloads")];
    let mut places: Vec<(PathBuf, String)> =
        folders.into_iter().filter_map(|(id, name)| Some((known_folder(id)?, name.to_owned()))).collect();
    // SAFETY: no arguments. Every bit is one drive letter.
    let drives = unsafe { GetLogicalDrives() };
    for letter in ('A'..='Z').enumerate().filter(|(bit, _)| drives & (1 << bit) != 0).map(|(_, letter)| letter) {
        let path = format!("{letter}:\\");
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut label = [0u16; 64];
        // SAFETY: `wide` ends with 0. The label buffer has the length given, the rest is not asked for.
        let named = unsafe {
            GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED
                && GetVolumeInformationW(wide.as_ptr(), label.as_mut_ptr(), label.len() as u32, std::ptr::null_mut(),
                    std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) != 0
        };
        let end = label.iter().position(|&c| c == 0).unwrap_or(label.len());
        let label = String::from_utf16_lossy(&label[..end]);
        let name = match label.as_str() {
            _ if !named => format!("{letter}:"),
            "" => format!("Local Disk ({letter}:)"),
            label => format!("{label} ({letter}:)"),
        };
        places.push((PathBuf::from(path), name));
    }
    places
}

#[cfg(not(windows))]
pub(crate) fn this_pc() -> Vec<(PathBuf, String)> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|home| home.is_absolute());
    let mut places: Vec<(PathBuf, String)> = home.into_iter()
        .flat_map(|home| ["Desktop", "Documents", "Downloads"].map(|name| (home.join(name), name.to_owned())))
        .filter(|(path, _)| path.is_dir()).collect();
    places.push((PathBuf::from("/"), "/".into()));
    let mut volumes: Vec<(PathBuf, String)> = std::fs::read_dir("/Volumes").into_iter().flatten().flatten()
        .map(|volume| (volume.path(), volume.file_name().to_string_lossy().into_owned())).collect();
    volumes.sort();
    places.extend(volumes);
    places
}

/// A folder that Windows lets the person move, such as Downloads.
#[cfg(windows)]
pub(crate) fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath};

    let mut raw = std::ptr::null_mut();
    // SAFETY: the shell returns an allocated, NUL-terminated path. It is copied, then freed once, also on failure.
    unsafe {
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, 0, &mut raw);
        let path = if hr >= 0 && !raw.is_null() {
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1;
            }
            Some(PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, len))))
        } else {
            None
        };
        CoTaskMemFree(raw.cast());
        path
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_pc_lists_full_paths_with_a_name_each() {
        let places = super::this_pc();
        assert!(!places.is_empty());
        assert!(places.iter().all(|(path, name)| path.is_absolute() && !name.is_empty()), "{places:?}");
    }
}
