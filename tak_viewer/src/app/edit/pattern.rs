//! Pattern Based preparation ahead of the key press, and the source checks it needs.
use super::*;
use super::run::{read_marker_input, Prepared, SampleHide};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const PATTERN_REFRESH: &str = "마커 화면을 갱신 중이에요. 끝나면 다시 눌러 주세요.";
const PREPARE_FILE_LIMIT: u64 = 256 * 1024 * 1024;
static PATTERN_PREPARING: AtomicBool = AtomicBool::new(false);

struct PatternPermit;
impl PatternPermit {
    fn acquire() -> Option<Self> {
        PATTERN_PREPARING.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok().map(|_| Self)
    }
}
impl Drop for PatternPermit {
    fn drop(&mut self) { PATTERN_PREPARING.store(false, Ordering::Release); }
}

pub(super) struct PreparedSolve {
    pub(super) input: PreparedPattern,
    _permit: PatternPermit,
}

pub(super) struct WarmPattern {
    pub(super) raw: Option<Prepared>,
    pub(super) source: Option<NativeEditStamp>,
    pub(super) verified_view: std::sync::Weak<ViewData>,
    pub(super) solve: PreparedSolve,
    built: std::time::Duration,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct NativeEditStamp {
    length: u64,
    modified: std::time::SystemTime,
    identity: (u64, u128),
    pub(super) changed: (i64, i64),
}

impl NativeEditStamp {
    fn capture(path: &Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        Self::from_file(&file)
    }

    #[cfg(windows)]
    pub(super) fn capture_wsl(path: &Path) -> Option<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES;
        let file = std::fs::OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).open(path).ok()?;
        Self::from_file(&file)
    }

    pub(super) fn from_file(file: &std::fs::File) -> Option<Self> {
        let info = file.metadata().ok()?;
        #[cfg(unix)]
        let (identity, changed) = {
            use std::os::unix::fs::MetadataExt;
            ((info.dev(), info.ino().into()), (info.ctime(), info.ctime_nsec()))
        };
        #[cfg(windows)]
        let (identity, changed) = {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                FileBasicInfo, FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
                BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FILE_ID_INFO,
            };
            let mut basic = std::mem::MaybeUninit::<FILE_BASIC_INFO>::zeroed();
            let mut id = std::mem::MaybeUninit::<FILE_ID_INFO>::zeroed();
            let handle = file.as_raw_handle() as isize;
            // SAFETY: the open file owns the handle. Each information class writes its matching native
            // structure to the supplied buffer, which is read only after the call reports success.
            unsafe {
                if GetFileInformationByHandleEx(handle, FileBasicInfo, basic.as_mut_ptr().cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32) == 0
                {
                    return None;
                }
                let basic = basic.assume_init();
                let identity = if GetFileInformationByHandleEx(handle, FileIdInfo, id.as_mut_ptr().cast(),
                    std::mem::size_of::<FILE_ID_INFO>() as u32) != 0
                {
                    let id = id.assume_init();
                    (id.VolumeSerialNumber, u128::from_le_bytes(id.FileId.Identifier))
                } else {
                    // exFAT exposes a legacy file index and creation time.
                    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
                    if GetFileInformationByHandle(handle, info.as_mut_ptr()) == 0 {
                        return None;
                    }
                    let info = info.assume_init();
                    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
                    (info.dwVolumeSerialNumber.into(), index.into())
                };
                (identity, (basic.ChangeTime, basic.CreationTime))
            }
        };
        #[cfg(not(any(unix, windows)))]
        return None;
        #[cfg(any(unix, windows))]
        (identity.1 != 0 && changed != (0, 0)).then_some(Self {
            length: info.len(),
            modified: info.modified().ok()?,
            identity,
            changed,
        })
    }

    #[cfg(windows)]
    pub(super) fn check_wsl(&self, actual: Option<Self>) -> Result<(), String> {
        match actual.as_ref() {
            Some(actual) if actual == self => Ok(()),
            Some(actual) if actual.length != self.length || actual.modified != self.modified => {
                Err(SOURCE_CHANGED.into())
            }
            _ => Err(edit_error(EditError::FileChangedOnDisk)),
        }
    }
}

#[cfg(windows)]
pub(super) fn is_wsl_share(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    let Some(Component::Prefix(prefix)) = path.components().next() else { return false; };
    match prefix.kind() {
        Prefix::UNC(host, _) | Prefix::VerbatimUNC(host, _) => host.to_str().is_some_and(|host| {
            host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$")
        }),
        _ => false,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct PatternKey {
    pub(super) file: usize,
    pub(super) document: DocumentId,
    pub(super) revision: Revision,
    pub(super) hides: Vec<SampleHide>,
}

impl PatternKey {
    fn same_file(&self, other: &Self) -> bool {
        self.file == other.file && self.document == other.document && self.hides == other.hides
    }
}

pub(super) enum PatternState {
    Building {
        rx: mpsc::Receiver<Option<WarmPattern>>,
        cancelled: Arc<AtomicBool>,
    },
    Ready(WarmPattern),
    Previous(PreparedSolve),
    Unavailable,
}

#[derive(Default)]
pub(in crate::app) struct PatternCache(pub(super) Option<(PatternKey, PatternState)>);

impl PatternCache {
    pub(super) fn clear(&mut self) {
        if let Some((_, PatternState::Building { cancelled, .. })) = &self.0 {
            cancelled.store(true, Ordering::Release);
        }
        drop_later(self.0.take());
    }

    fn poll(&mut self, key: &PatternKey) {
        if let Some((known, state)) = &mut self.0 {
            if !known.same_file(key) {
                self.clear();
            } else if known != key {
                match state {
                    PatternState::Ready(WarmPattern { raw: None, .. }) => {
                        let Some((_, PatternState::Ready(ready))) = self.0.take() else { unreachable!() };
                        self.0 = Some((key.clone(), PatternState::Previous(ready.solve)));
                    }
                    PatternState::Previous(_) => *known = key.clone(),
                    _ => self.clear(),
                }
            }
        }
        if let Some((_, state)) = &mut self.0 {
            if let PatternState::Building { rx, .. } = state {
                match rx.try_recv() {
                    Ok(Some(result)) => *state = PatternState::Ready(result),
                    Ok(None) | Err(mpsc::TryRecvError::Disconnected) => *state = PatternState::Unavailable,
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        }
    }

    pub(super) fn take(&mut self, key: &PatternKey) -> Option<WarmPattern> {
        self.poll(key);
        if !matches!(self.0, Some((_, PatternState::Ready(_)))) {
            self.clear();
            return None;
        }
        let Some((_, PatternState::Ready(prepared))) = self.0.take() else { unreachable!() };
        Some(prepared)
    }
}

impl Drop for PatternCache {
    fn drop(&mut self) { self.clear(); }
}

pub(super) fn check_local_edit_stamp(path: &Path, stamp: Option<&views::SourceStamp>) -> Result<PathBuf, String> {
    let expected = stamp.and_then(|s| s.lock().ok()?.clone())
        .ok_or("파일을 처음 연 시각을 확인할 수 없어요.")?;
    let canonical = tak_core::takm::canonical_target(path).map_err(|e| e.to_string())?;
    let (size, modified) = tak_core::file_stamp::at(path).map_err(|e| e.to_string())?;
    if expected != (canonical.clone(), size, modified) {
        // A recording, or a cut made in the replay window, adds rows behind the markers and Comments.
        let rows = expected.0 == canonical && tak_core::takm::is_takm_path(&canonical)
            && tak_core::takm::actions::recording_growth(&canonical, (expected.1, expected.2));
        if !rows { return Err(SOURCE_CHANGED.into()); }
    }
    Ok(canonical)
}

/// A recording adds rows every five seconds. Keep it waiting while the markers are read.
pub(super) fn hold_writers(path: &Path) -> Option<std::fs::File> {
    if !tak_core::takm::is_takm_path(path) || tak_core::takm::in_input(path) { return None; }
    tak_core::takm::lock_path(path).ok()
}

pub(super) fn validate_prepared_marker_source(
    path: &Path,
    stamp: Option<&views::SourceStamp>,
    native: Option<&NativeEditStamp>,
    expected: Option<&FileVersion>,
    content: Option<&NativeContentCheck>,
) -> Result<(), String> {
    check_local_edit_stamp(path, stamp)?;
    if native.is_some_and(|known| NativeEditStamp::capture(path).as_ref() != Some(known))
        || !content.map_or_else(
            || expected.is_some_and(|known| FileVersion::capture(path).ok().as_ref() == Some(known)),
            |content| content.matches(path),
        )
        || native.is_some_and(|known| NativeEditStamp::capture(path).as_ref() != Some(known))
    {
        return Err(edit_error(EditError::FileChangedOnDisk));
    }
    check_local_edit_stamp(path, stamp)?;
    Ok(())
}

#[cfg(windows)]
pub(super) struct PatternReadGuard {
    // Release deny-write before waking a queued Comment or Save writer.
    pub(super) source: std::fs::File,
    _writers: Option<std::fs::File>,
}

#[cfg(windows)]
pub(super) fn guard_pattern_source(path: &Path, metadata_only: bool) -> Result<PatternReadGuard, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, FILE_SHARE_READ};
    let writers = if tak_core::takm::is_takm_path(path) && !tak_core::takm::in_input(path) {
        Some(tak_core::takm::lock_path(path).map_err(|e| e.to_string())?)
    } else { None };
    let mut options = std::fs::OpenOptions::new();
    options.read(true).share_mode(FILE_SHARE_READ);
    if metadata_only {
        options.access_mode(FILE_READ_ATTRIBUTES);
    }
    let source = options.open(path)
        .map_err(|err| if err.raw_os_error() == Some(32) {
            "다른 프로그램에서 원본을 쓰고 있어요. 쓰기가 끝난 뒤 다시 눌러 주세요.".to_owned()
        } else { err.to_string() })?;
    Ok(PatternReadGuard { source, _writers: writers })
}

#[cfg(windows)]
pub(super) fn open_pattern_source(
    path: &Path, timing: Option<&edit_bench::Timing>, metadata_only: bool,
) -> Result<PatternReadGuard, String> {
    mark(timing, Stamp::SourceOpenStart);
    let guard = guard_pattern_source(path, metadata_only)?;
    mark(timing, Stamp::SourceOpenEnd);
    Ok(guard)
}

impl TakViewerApp {
    pub(in crate::app) fn advance_pattern_preparation(&mut self, ctx: &egui::Context) {
        let tools = self.pattern_edit_tools_slot.take();
        if self.no_persist {
            return;
        }
        if tools == Some(self.active) {
            self.prepare_pattern(ctx, self.active, &[], false);
        } else {
            self.pattern_cache.clear();
        }
    }

    pub(in crate::app) fn pattern_status(&self) -> Option<&'static str> {
        (!self.no_persist && self.view().edit_refresh.is_some()).then_some(PATTERN_REFRESH)
    }

    pub(in crate::app) fn suspend_pattern_build(&mut self) {
        if matches!(self.pattern_cache.0, Some((_, PatternState::Building { .. }))) {
            self.pattern_cache.clear();
        }
    }

    pub(in crate::app) fn suspend_pattern_build_if_busy(&mut self) {
        if matches!(self.pattern_cache.0, Some((_, PatternState::Building { .. }))) && self.pattern_view_busy() {
            self.suspend_pattern_build();
        }
    }

    fn pattern_view_busy(&self) -> bool {
        self.open_views().iter().any(|&k| {
            let view = &self.views[k];
            view.pb.playing || view.loading.is_some() || view.remote_loading.is_some()
                || view.waiting_shared_path().is_some()
        })
    }

    pub(in crate::app) fn prepare_pattern(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        hides: &[SampleHide],
        benchmark: bool,
    ) -> Option<(std::time::Duration, usize, usize, usize)> {
        let view = &self.views[slot];
        let session = view.edit_document.as_ref()?;
        let document = session.lock().ok()?.clone();
        let key = PatternKey {
            file: view.file_id, document: document.id(), revision: document.revision(),
            hides: hides.to_vec(),
        };
        self.pattern_cache.poll(&key);
        if let Some((_, state)) = self.pattern_cache.0.as_ref().filter(|(_, state)| !matches!(state, PatternState::Previous(_))) {
            return match state {
                PatternState::Ready(ready) => Some((
                    ready.built, ready.solve.input.long_cache_bytes(), ready.solve.input.workspace_bytes(),
                    ready.solve.input.composition_cache_bytes(),
                )),
                _ => None,
            };
        }
        let data = view.data.as_ref()?;
        if self.marker_ui[slot].pattern_painted_file != Some(view.file_id)
            || self.marker_command_block(slot, benchmark).is_some()
            || self.pattern_view_busy()
        {
            return None;
        }
        let frames = usize::try_from(data.end_frame.saturating_sub(data.start_frame).saturating_add(1)).ok()?;
        if data.take.file_size > PREPARE_FILE_LIMIT
            || !PreparedPattern::fits(frames, data.markers.len())
            || (!document.snapshot().is_loaded()
                && (view.remote.is_some() || data.c3d.is_some() || tak_core::takm::is_takm_path(document.source_path())))
        {
            self.pattern_cache.clear();
            self.pattern_cache.0 = Some((key, PatternState::Unavailable));
            return None;
        }
        if !self.start_pattern_worker(ctx, key, document, data.clone(), view.source_stamp.clone()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        None
    }

    fn start_pattern_worker(
        &mut self,
        ctx: &egui::Context,
        key: PatternKey,
        mut document: tak_core::edit::EditDocument,
        data: Arc<ViewData>,
        stamp: Option<views::SourceStamp>,
    ) -> bool {
        let (permit, previous) = match self.pattern_cache.0.take() {
            Some((_, PatternState::Previous(PreparedSolve { input, _permit }))) => (_permit, Some(input)),
            None => {
                let Some(permit) = PatternPermit::acquire() else { return false };
                (permit, None)
            }
            _ => unreachable!("preparation already in progress"),
        };
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let wake = ctx.clone();
        let hides = key.hides.clone();
        let revision = key.revision;
        let mut trace = self.bench_pattern_trace.take();
        std::thread::spawn(move || {
            if let Some(trace) = &mut trace { trace.phase("worker_setup"); }
            // SAFETY: names this thread alone. A refusal leaves its priority.
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
                };
                // Background mode lowers CPU, I/O and memory scheduling priority.
                SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
            }
            // Let a play/open action in the triggering UI frame cancel the worker before it
            // allocates or reads the file.
            if let Some(trace) = &mut trace { trace.phase("cancel_window"); }
            std::thread::sleep(std::time::Duration::from_millis(25));
            let started = Instant::now();
            let build = || -> Result<Option<WarmPattern>, String> {
                if stop.load(Ordering::Acquire) { return Ok(None); }
                let mut source = None;
                let raw = if document.snapshot().is_loaded() {
                    None
                } else {
                    if let Some(trace) = &mut trace { trace.phase("source_read"); }
                    let before = NativeEditStamp::capture(document.source_path());
                    let mut raw = read_marker_input(document.source_path(), &data, None, stamp.as_ref(), true)?;
                    source = before.filter(|before| {
                        NativeEditStamp::capture(document.source_path()).as_ref() == Some(before)
                    });
                    if let Some(trace) = &mut trace { trace.phase("document_setup"); }
                    if !hides.is_empty() {
                        raw.input = raw.input.with_benchmark_sample_hides(&hides).map_err(edit_error)?;
                    }
                    document.install_prepared(revision, raw.input.clone()).map_err(edit_error)?;
                    Some(raw)
                };
                if stop.load(Ordering::Acquire) { return Ok(None); }
                if let Some(trace) = &mut trace { trace.phase("solver_prepare"); }
                let snapshot = document.snapshot();
                let input = match previous {
                    Some(previous) => previous.refresh(&snapshot),
                    None => PreparedPattern::new(&snapshot),
                }.map_err(edit_error)?;
                Ok(input.map(|input| {
                    WarmPattern {
                        raw,
                        source,
                        verified_view: Arc::downgrade(&data),
                        solve: PreparedSolve { input, _permit: permit },
                        built: started.elapsed(),
                    }
                }))
            };
            let result = build().ok().flatten();
            if let Some(trace) = &mut trace { trace.phase("worker_reply"); }
            let _ = tx.send(result);
            wake.request_repaint();
            if let Some(trace) = trace { trace.finish(); }
        });
        self.pattern_cache.0 = Some((key, PatternState::Building { rx, cancelled }));
        true
    }

    pub(in crate::app) fn pattern_preparation_started(&self) -> bool {
        matches!(self.pattern_cache.0, Some((_, PatternState::Building { .. } | PatternState::Ready(_))))
    }

    pub(super) fn pattern_preparation_unavailable(&self) -> bool {
        matches!(self.pattern_cache.0, Some((_, PatternState::Unavailable)))
    }
}

#[cfg(test)]
mod pattern_cache_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn native_stamp_distinguishes_files_with_the_same_length_and_modified_time() {
        let dir = tak_core::test_support::TempDir::new("pattern_source_stamp");
        let path = dir.join("take.tak");
        std::fs::write(&path, [1, 2, 3]).unwrap();
        let Some(before) = NativeEditStamp::capture(&path) else {
            // This filesystem uses the full source check.
            return;
        };
        std::fs::rename(&path, dir.join("old.tak")).unwrap();
        std::fs::write(&path, [4, 5, 6]).unwrap();
        let replacement = std::fs::File::options().write(true).open(&path).unwrap();
        replacement.set_times(std::fs::FileTimes::new().set_modified(before.modified)).unwrap();
        drop(replacement);
        let after = NativeEditStamp::capture(&path).unwrap();
        assert_eq!(after.length, before.length);
        assert_eq!(after.modified, before.modified);
        assert_ne!(after.identity, before.identity);
    }

    #[test]
    fn prepared_source_rejects_a_marker_change_with_the_same_length_and_modified_time() {
        use std::io::{Seek, SeekFrom, Write};
        let dir = tak_core::test_support::TempDir::new("pattern_source_content");
        let path = dir.join("take.tak");
        let bytes = tak_core::sample_tak::sample_tak();
        std::fs::write(&path, &bytes).unwrap();
        let (input, _) = PreparedInput::read_from_path(&path).unwrap();
        let mut document = tak_core::edit::EditDocument::unloaded(path.clone());
        document.install_prepared(document.revision(), input).unwrap();
        let snapshot = document.snapshot();
        let sample = snapshot.tracks().flat_map(|track| track.samples.iter())
            .find_map(|sample| {
                let mut hits = bytes.windows(16).enumerate().filter(|(_, bytes)| *bytes == sample.0);
                let (offset, _) = hits.next()?;
                hits.next().is_none().then_some((offset, sample.0[4]))
            }).expect("fixture has an identifiable marker sample");
        let version = FileVersion::capture(&path).unwrap();
        let (_, _, _, content) = PreparedInput::read_local_edit_with_check(
            &path, version.path().to_path_buf(), true,
        ).unwrap();
        let content = content.expect("native fixture has a complete read plan");
        let metadata = std::fs::metadata(&path).unwrap();
        let modified = metadata.modified().unwrap();
        let stamp = Arc::new(std::sync::Mutex::new(Some((version.path().to_path_buf(), metadata.len(), Some(modified)))));
        validate_prepared_marker_source(&path, Some(&stamp), None, Some(&version), Some(&content)).unwrap();
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start((sample.0 + 4) as u64)).unwrap();
        file.write_all(&[sample.1 ^ 1]).unwrap();
        drop(file);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified)).unwrap();
        check_local_edit_stamp(&path, Some(&stamp)).unwrap();
        assert_ne!(FileVersion::capture(&path).unwrap(), version);
        for check in [None, Some(&content)] {
            assert_eq!(validate_prepared_marker_source(&path, Some(&stamp), None, Some(&version), check),
                Err(edit_error(EditError::FileChangedOnDisk)));
        }
    }

    #[test]
    fn an_edit_needs_the_opened_file_with_its_size_and_time() {
        let dir = tak_core::test_support::TempDir::new("pattern_open_stamp");
        let path = dir.join("take.tak");
        std::fs::write(&path, b"take").unwrap();
        let canonical = tak_core::takm::canonical_target(&path).unwrap();
        let time = std::fs::metadata(&path).unwrap().modified().unwrap();
        let check = |known: Option<(PathBuf, u64, Option<std::time::SystemTime>)>| {
            check_local_edit_stamp(&path, Some(&Arc::new(std::sync::Mutex::new(known))))
        };
        assert_eq!(check(Some((canonical.clone(), 4, Some(time)))), Ok(canonical.clone()));
        let second = Duration::from_secs(1);
        for known in [
            (canonical.clone(), 5, Some(time)),
            (canonical.clone(), 4, Some(time + second)),
            (canonical.clone(), 4, Some(time - second)),
            (canonical.clone(), 4, None),
            (dir.join("other.tak"), 4, Some(time)),
        ] {
            assert_eq!(check(Some(known.clone())), Err(SOURCE_CHANGED.into()), "{known:?}");
        }
        assert!(check(None).is_err(), "never opened");
        assert!(check_local_edit_stamp(&path, None).is_err());
        std::fs::remove_file(&path).unwrap();
        let gone = check(Some((canonical, 4, Some(time))));
        assert!(gone.is_err_and(|why| why != SOURCE_CHANGED), "a missing file is told as such");
    }

    #[test]
    fn different_visibility_retires_prepared_data_off_the_ui_thread() {
        let dir = tak_core::test_support::TempDir::new("pattern_cache");
        let path = dir.join("take.tak");
        std::fs::write(&path, tak_core::sample_tak::sample_tak()).unwrap();
        let (raw, _) = PreparedInput::read_from_path(&path).unwrap();
        let mut document = tak_core::edit::EditDocument::unloaded(path);
        document.install_prepared(document.revision(), raw).unwrap();
        let key = |hides| PatternKey {
            file: 1, document: document.id(), revision: document.revision(), hides,
        };
        let hidden = key(vec![([1; 16], 40, 50)]);
        let (tx, rx) = mpsc::channel();
        let mut cache = PatternCache(Some((key(vec![]), PatternState::Building {
            rx, cancelled: Arc::new(AtomicBool::new(false)),
        })));
        cache.poll(&key(vec![]));
        assert!(matches!(cache.0, Some((_, PatternState::Building { .. }))));
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        let permit = loop {
            if let Some(permit) = PatternPermit::acquire() { break permit; }
            watchdog.pause(|| "waiting for the sole preparation slot".into());
        };
        let input = PreparedPattern::new(&document.snapshot()).unwrap().unwrap();
        assert!(tx.send(Some(WarmPattern {
            raw: None, source: None, verified_view: Default::default(),
            solve: PreparedSolve { input, _permit: permit }, built: Duration::ZERO,
        })).is_ok());
        cache.poll(&key(vec![]));
        assert!(matches!(cache.0, Some((_, PatternState::Ready(_)))));

        let (release, blocked) = mpsc::channel();
        struct HoldRetirement(mpsc::Receiver<()>);
        impl Drop for HoldRetirement {
            fn drop(&mut self) { let _ = self.0.recv_timeout(Duration::from_secs(5)); }
        }
        crate::platform::work_queue::retire(HoldRetirement(blocked));
        assert!(cache.take(&hidden).is_none());
        assert!(PatternPermit::acquire().is_none(), "stale buffers must await worker retirement");
        drop(release);
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        loop {
            if PatternPermit::acquire().is_some() { break; }
            watchdog.pause(|| "waiting for stale preparation retirement".into());
        }
    }

    #[test]
    fn a_press_does_not_wait_for_pending_preparation() {
        let document = tak_core::edit::EditDocument::unloaded(PathBuf::from("take.tak"));
        let key = || PatternKey {
            file: 1, document: document.id(), revision: document.revision(), hides: vec![],
        };
        let (_tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut cache = PatternCache(Some((key(), PatternState::Building {
            rx, cancelled: cancelled.clone(),
        })));
        assert!(cache.take(&key()).is_none());
        assert!(cancelled.load(Ordering::Acquire));
    }
}
