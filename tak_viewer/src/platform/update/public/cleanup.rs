use super::*;

fn staging(name: &str) -> bool {
    let Some((pid, stamp)) = name.strip_prefix("update-").and_then(|s| s.split_once('-')) else {
        return false;
    };
    pid.parse::<u32>()
        .is_ok_and(|n| n > 0 && n.to_string() == pid)
        && stamp.parse::<u128>().is_ok_and(|n| n.to_string() == stamp)
}

// Caller owns install.lock. Inspect the entire folder before deleting any file.
pub(super) fn previous(exe: &Path, log: &mut File) {
    let Some(parent) = exe.parent() else { return };
    if plain_folder(parent).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(staging) {
            let _ = clean(&entry.path(), log);
        }
    }
}

fn clean(dir: &Path, log: &mut File) -> io::Result<()> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || !plain(&meta) {
        return Ok(());
    }
    if dir.join(PENDING).try_exists()? {
        for name in [BACKUP, RECOVERY_COPY] {
            let path = dir.join(name);
            if !vacant(&path) {
                writeln!(log, "Keeping recovery backup {}", path.display())?;
            }
        }
        return Ok(());
    }
    let mut files = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        if !matches!(
            item.file_name().to_str(),
            Some(ASSET | EXE | NOTICE | BACKUP | RECOVERY_COPY)
        ) {
            return Ok(());
        }
        let path = item.path();
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || !plain(&meta) {
            return Ok(());
        }
        let mut options = OpenOptions::new();
        options.write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let handle = options.open(&path)?;
        if link_count(&handle)? != 1 {
            return Ok(());
        }
        files.push((path, handle));
    }
    for (path, handle) in files {
        drop(handle);
        fs::remove_file(path)?;
    }
    fs::remove_dir(dir)
}
