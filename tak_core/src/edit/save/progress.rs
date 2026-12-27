use super::*;
use crate::file_stamp::{self, FileStamp};

/// One address chosen by a row reader or the Progress worker. The listed name can only
/// invalidate this choice. Never use it to select a new write destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgressSource {
    path: PathBuf,
    number: (u64, u64),
    created: Option<std::time::SystemTime>,
}

impl ProgressSource {
    pub fn open(listed: &Path) -> std::io::Result<(Self, File)> {
        let path = crate::take_paths::live_address(listed)?;
        let file = File::open(&path)?;
        let source = Self::from_file(path, &file)?;
        takm::actions::observe(&source.path, file_stamp::of(&file.metadata()?));
        Ok((source, file))
    }

    pub(super) fn from_file(path: PathBuf, file: &File) -> std::io::Result<Self> {
        let number = file_stamp::number(file)?;
        let created = file.metadata()?.created().ok();
        Ok(Self { path, number, created })
    }

    pub fn path(&self) -> &Path { &self.path }

    /// Compare the alias and the specific file occupying our address. Failure is a conflict.
    fn checked_file(&self, listed: &Path) -> Result<File, EditError> {
        if crate::take_paths::live_address(listed).ok().as_ref() != Some(&self.path) {
            return Err(conflict());
        }
        let file = File::open(&self.path).map_err(|_| conflict())?;
        if Self::from_file(self.path.clone(), &file).map_err(|_| conflict())? != *self {
            return Err(conflict());
        }
        Ok(file)
    }
}

#[derive(Clone, Debug)]
pub struct ProgressSaved {
    pub path: PathBuf,
    pub source: ProgressSource,
    pub stamp: FileStamp,
    pub fixed_len: u64,
    pub version: Option<FileVersion>,
}

/// Apply a single property change under the marker/Comment writer lock.
pub fn save_progress(
    path: &Path,
    expected: Option<i64>,
    next: Option<i64>,
    stamp: Option<FileStamp>,
    version: Option<&FileVersion>,
) -> Result<ProgressSaved, EditError> {
    let (source, _) = ProgressSource::open(path).map_err(error)?;
    save_bound_progress(&source, path, expected, next, None, stamp, version)
}

/// Only the chosen address can be locked or replaced. Check the user's row independently
/// of the open document, whose version may permit an appended Comment.
pub fn save_bound_progress(
    target: &ProgressSource,
    listed: &Path,
    expected: Option<i64>,
    next: Option<i64>,
    row: Option<file_stamp::TimedStamp>,
    stamp: Option<FileStamp>,
    version: Option<&FileVersion>,
) -> Result<ProgressSaved, EditError> {
    let path = target.path.clone();
    target.checked_file(listed)?;
    if !takm::is_takm_path(listed) || takm::in_input(listed) || listed.to_string_lossy().contains("://") {
        return Err(error("진행 상태는 쓰기 가능한 TAKM에서만 바꿀 수 있어요."));
    }
    if !takm::is_takm_path(&path) || takm::in_input(&path) {
        return Err(error("안전하지 않은 저장 경로예요."));
    }
    comments::drain_shared_writers(&[&path]).map_err(error)?;
    let _lock = takm::lock_path(&path).map_err(error)?;
    let mut source = target.checked_file(listed)?;
    let before = file_stamp::of(&source.metadata().map_err(error)?);
    // Recordings and replay cuts add rows behind the Comments. The row and the open view may be older.
    let rows = |stamp| takm::actions::recording_growth(&path, stamp);
    if row.is_some_and(|s| Some(s) != file_stamp::TimedStamp::known(before) && !rows((s.size, Some(s.modified))))
        || (stamp.is_some_and(|stamp| stamp != before && !rows(stamp)) && version.is_none()) {
        return Err(conflict());
    }
    if let Some(version) = version {
        check_version(&path, version)?;
    }

    let (tmp, backup_path, mut out) = save_temp(&path, ".progress")?;
    let permissions = source.metadata().map_err(error)?.permissions();
    if permissions.readonly() {
        return Err(error("읽기 전용 파일이에요."));
    }
    let fixed_len = takm::progress::write(&mut source, &mut out, expected, next).map_err(|e| {
        if tak::progress::read(&source, before.0, || true).is_ok_and(|(current, _)| current != expected) {
            conflict()
        } else {
            error(e)
        }
    })?;
    out.set_permissions(permissions).map_err(error)?;
    let replacement = ProgressSource::from_file(path.clone(), &out).map_err(error)?;
    drop(out);
    drop(source);
    takm::verify_fixed(&tmp.0).map_err(error)?;
    let new_version = if version.is_some() {
        Some(FileVersion {
            path: path.clone(),
            digest: FileVersion::capture(&tmp.0)?.digest,
        })
    } else {
        None
    };
    let stamp = file_stamp::at(&tmp.0).map_err(error)?;
    let unchanged = || -> Result<(), EditError> {
        let file = target.checked_file(listed)?;
        if file_stamp::of(&file.metadata().map_err(error)?) != before { return Err(conflict()); }
        Ok(())
    };
    unchanged()?;
    let backup = backup_destination(&path, backup_path)?;
    unchanged()?;
    #[cfg(unix)]
    let parent = File::open(path.parent().ok_or(EditError::UnsupportedLayout)?).map_err(error)?;
    std::fs::rename(&tmp.0, &path).map_err(error)?;
    #[cfg(unix)]
    if let Err(e) = parent.sync_all() {
        if let Err(restore) = std::fs::rename(&backup.0, &path) {
            let old = backup.0.display().to_string();
            std::mem::forget(backup);
            return Err(error(format!(
                "저장 후 복구 실패: {e}; {restore}; 이전 파일: {old}"
            )));
        }
        return Err(error(e));
    }
    drop(backup);
    takm::actions::observe(&path, stamp);
    Ok(ProgressSaved {
        path,
        source: replacement,
        stamp,
        fixed_len,
        version: new_version,
    })
}
