//! Process and operating system services, user folders and drives, window tracking, clocks, threads and updates.
pub(crate) mod bench_timing;
pub(crate) mod control;
#[cfg(windows)]
pub(crate) mod cpu_graphics;
pub(crate) mod desktop_drop;
#[cfg(windows)]
pub(crate) mod gpu_choice;
pub(crate) mod instances;
pub(crate) mod places;
pub(crate) mod update;
pub(crate) mod version;
pub(crate) mod work_queue;

/// Own a platform file lock until the operation or probe ends.
pub(crate) struct FileLock(std::fs::File);

impl FileLock {
    fn try_exclusive(file: std::fs::File) -> Result<Self, std::fs::TryLockError> {
        file.try_lock()?;
        Ok(Self(file))
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // A child between fork and exec can keep the open file alive after close.
        if cfg!(unix) {
            let _ = self.0.unlock();
        }
    }
}
