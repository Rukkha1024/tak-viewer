use super::*;

#[cfg(windows)]
fn replace_file(exe: &Path, staged: &Path, backup: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let target = wide(exe);
    let source = wide(staged);
    let old = wide(backup);
    // All three buffers stay alive through the call. Windows may move the old
    // name to backup even if it fails to install the replacement.
    let ok = unsafe {
        ReplaceFileW(
            target.as_ptr(),
            source.as_ptr(),
            old.as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, not(windows)))]
fn replace_file(exe: &Path, staged: &Path, backup: &Path) -> io::Result<()> {
    // A hard link would make rollback a no-op if the first rename fails.
    fs::copy(exe, backup)?;
    fs::rename(staged, exe)
}

fn digest(path: &Path) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    io::copy(&mut plain_file(path)?, &mut hash)?;
    Ok(hash.finalize().into())
}

// ReplaceFileW can leave the original under another name even on error.
// Keep a verified, flushed copy outside the set of names touched by that call.
fn prepare(
    exe: &Path,
    staged: &Path,
    backup: &Path,
    recovery: &Path,
    pending: &Path,
) -> io::Result<[u8; 32]> {
    if !vacant(backup) || !vacant(pending) {
        return Err(io::Error::other("occupied backup path"));
    }
    plain_file(staged)?;
    OpenOptions::new().write(true).open(staged)?.sync_all()?;
    let mut source = plain_file(exe)?;
    let mut copy = File::create_new(recovery)?;
    io::copy(&mut source, &mut copy)?;
    #[cfg(unix)]
    copy.set_permissions(source.metadata()?.permissions())?;
    copy.sync_all()?;
    drop(copy);
    let original = digest(exe)?;
    if digest(recovery)? != original {
        return Err(io::Error::other("recovery copy differs"));
    }
    File::create_new(pending)?.sync_all()?;
    #[cfg(unix)]
    {
        File::open(pending.parent().unwrap())?.sync_all()?;
        File::open(exe.parent().unwrap())?.sync_all()?;
    }
    Ok(original)
}

pub(super) fn replace(
    exe: &Path,
    staged: &Path,
    backup: &Path,
    log: &mut File,
    verify: impl FnOnce(&mut File) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let recovery = backup.with_file_name(RECOVERY_COPY);
    let pending = backup.with_file_name(PENDING);
    let original = prepare(exe, staged, backup, &recovery, &pending).map_err(|error| {
        let _ = writeln!(log, "Prepare {}: {error}", exe.display());
        REPLACE
    })?;
    let result = match replace_file(exe, staged, backup) {
        Ok(()) => verify(log),
        Err(error) => {
            let _ = writeln!(log, "Replace {}: {error}", exe.display());
            Err(REPLACE)
        }
    };
    if result.is_err() && digest(exe).ok() != Some(original) {
        // A partial backup must never replace an intact program. Try the OS
        // backup first to retain the old image's permissions and identity.
        for candidate in [backup, &recovery] {
            if digest(candidate).ok() != Some(original) {
                continue;
            }
            if let Err(error) = fs::rename(candidate, exe) {
                let _ = writeln!(log, "Restore {}: {error}", candidate.display());
            } else if digest(exe).ok() == Some(original) {
                break;
            }
        }
        if digest(exe).ok() != Some(original) {
            let _ = writeln!(log, "Keeping recovery files beside {}", pending.display());
            return Err(RECOVERY);
        }
    }
    if backup.parent().is_some_and(|dir| plain_folder(dir).is_ok()) {
        for path in [backup, &recovery, &pending] {
            let _ = fs::remove_file(path);
        }
    }
    result
}
