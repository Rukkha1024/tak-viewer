//! The files laid over a view: their loads, shared document and cleanup.
use super::*;

/// The second file laid over a view's 3D (plan step 7, Explorer "이 화면에 얹기"): its markers
/// are drawn as white rings at the view's frame with the view's camera. Display only: no
/// selection, Labels, graphs or comments of its own. Accepted only when its frame count and
/// frame rate are the view's (`overlay_mismatch`).
pub const OVERLAY_LIMIT: usize = 2;
pub const FILE_SLOTS: usize = 1 + OVERLAY_LIMIT;

pub struct Overlay {
    pub path: PathBuf,
    pub data: Arc<ViewData>,
    /// A non-drawing view keeps the canonical document and the one set of file workers.
    /// It can hand those workers to a primary view or another overlay before closing.
    pub(super) owner: Box<View>,
    shown_document: Option<DocumentId>,
}

impl Overlay {
    /// Synthetic/already prepared marker data. Normal disk loads use `from_reader` so their
    /// source stamp, Comment read and deferred device jobs survive an overlay-to-view open.
    pub fn from_data(path: PathBuf, data: ViewData) -> Self {
        let (_tx, rx) = channel();
        Self::from_reader(path, data, rx, Box::new(View::default()))
    }

    fn from_reader(path: PathBuf, data: ViewData, rx: Receiver<LoadMsg>, mut owner: Box<View>) -> Self {
        drop_later(owner.show(data, rx, 0, 1.0, 0.0));
        owner.shared_file();
        let shown_document = owner.document_id();
        Self { path, data: owner.data.as_ref().expect("shown overlay data").clone(), owner, shown_document }
    }

    pub fn from_shared(_path: PathBuf, shared: SharedFile) -> Result<Self, String> {
        let mut owner = Box::new(View::default());
        drop_later(owner.show_shared_file(shared, 0, 1.0, 0.0));
        let data = owner.data.as_ref().cloned().ok_or_else(|| "공유 중인 파일을 열 수 없어요".to_owned())?;
        let shown_document = owner.document_id();
        Ok(Self { path: data.take.path.clone(), data, owner, shown_document })
    }

    pub fn document_id(&self) -> Option<DocumentId> { self.owner.document_id() }

    pub fn marker_dirty(&self) -> bool { self.owner.marker_dirty() }

    pub fn shared_file(&mut self) -> Option<SharedFile> { self.owner.shared_file() }

    pub fn owner(&self) -> &View { &self.owner }

    pub fn owner_mut(&mut self) -> &mut View { &mut self.owner }

    pub fn transfer_work_to(&mut self, target: &mut View) -> bool {
        if self.owner.shares_document(target) {
            return !self.owner.owns_shared_file_work() || self.owner.transfer_shared_loads(target);
        }
        for other in target.overlays.iter_mut().flatten() {
            if self.owner.shares_document(&other.owner) {
                return !self.owner.owns_shared_file_work() || self.owner.transfer_shared_loads(&mut other.owner);
            }
        }
        false
    }

    /// Save/rename and marker publications change the same Arc used by the overlay scene.
    /// An unchanged generation does no marker walk and does not rebuild drawing caches.
    pub(super) fn sync_shared(&mut self) -> bool {
        self.owner.sync_shared();
        let Some(data) = self.owner.data.as_ref() else { return false };
        let document = self.owner.document_id();
        let document_changed = self.shown_document != document;
        if Arc::ptr_eq(data, &self.data) && !document_changed { return false; }
        let markers_changed = document_changed || self.data.edit_revision != data.edit_revision || self.path != data.take.path;
        self.shown_document = document;
        self.path = data.take.path.clone();
        drop_later(Some(std::mem::replace(&mut self.data, data.clone())));
        markers_changed
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // A transferred worker has a fresh cancellation token in this retired owner.
        self.owner.cancel_load();
    }
}

/// An overlay load, an existing shared file, or a wait for the app's already running reader.
pub struct OverlayLoad {
    pub path: PathBuf,
    /// Canonical identity captured when this pending overlay was admitted.
    pub identity: Option<PathBuf>,
    pub rx: Receiver<LoadMsg>,
    /// Put back by undo / redo: its arrival is no new action (`app/history/undo.rs`).
    pub quiet: bool,
    pub started: Instant,
    source: Option<Box<View>>,
    shared: Option<SharedFile>,
    waiting_shared: bool,
    pub launch_deferred: bool,
    /// Tests: the sending end of a load started with `hold_overlay` (no reading thread).
    #[cfg(test)]
    pub held: Option<std::sync::mpsc::Sender<LoadMsg>>,
}

/// Why file `b` cannot be laid over file `a` (plain Korean, both numbers), or None: the two must
/// have the same frame count and frame rate (plan step 7).
pub fn overlay_mismatch(a: &ViewData, b: &ViewData) -> Option<String> {
    let name = |d: &ViewData| d.take.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let count = |d: &ViewData| d.end_frame - d.start_frame + 1;
    let mut why = Vec::new();
    if count(a) != count(b) {
        why.push(format!("프레임 수가 달라요 ({} {}개, {} {}개)", name(a), count(a), name(b), count(b)));
    }
    if (a.take.frame_rate - b.take.frame_rate).abs() > 1e-6 {
        why.push(format!("프레임 속도가 달라요 ({} {} Hz, {} {} Hz)", name(a), tak_core::summary::rate_text(a.take.frame_rate), name(b), tak_core::summary::rate_text(b.take.frame_rate)));
    }
    (!why.is_empty()).then(|| format!("얹을 수 없어요: {}", why.join(", ")))
}

impl View {
    pub fn overlay_bound_identity(&self, path: &Path) -> Option<PathBuf> {
        for load in self.overlay_loads.iter().flatten() {
            if load.path == path {
                return load.identity.clone().or_else(|| load.source.as_ref().and_then(|view| view.bound_identity(path)));
            }
        }
        self.overlays.iter().flatten().find(|overlay| overlay.path == path)
            .and_then(|overlay| overlay.owner.bound_identity(path))
    }

    pub fn set_overlay_pending_identity(&mut self, index: usize, identity: PathBuf) {
        if let Some(load) = &mut self.overlay_loads[index] { load.identity = Some(identity); }
    }

    pub fn set_overlay_fresh_open_candidate(&mut self, index: usize, candidate: Option<RetainedDocument>) {
        if let Some(load) = self.overlay_loads[index].as_mut() {
            let source = load.source.get_or_insert_with(|| Box::new(View::default()));
            source.set_fresh_open_candidate(candidate);
        }
    }

    pub fn has_overlays(&self) -> bool { self.overlays.iter().any(Option::is_some) }
    pub fn overlay_loading(&self) -> bool { self.overlay_loads.iter().any(Option::is_some) }

    pub fn overlay_path_at(&self, index: usize) -> Option<&Path> {
        self.overlays[index].as_ref().map(|o| o.path.as_path())
    }

    pub fn overlay_target_at(&self, index: usize) -> Option<&Path> {
        self.overlay_loads[index].as_ref().map(|l| l.path.as_path()).or_else(|| self.overlay_path_at(index))
    }

    pub fn overlay_paths(&self) -> impl Iterator<Item = &Path> {
        self.overlays.iter().flatten().map(|o| o.path.as_path())
            .chain(self.overlay_loads.iter().flatten().map(|l| l.path.as_path()))
    }

    pub fn overlay_owners(&self) -> impl Iterator<Item = &View> {
        self.overlays.iter().flatten().map(Overlay::owner)
    }

    pub fn overlay_owners_mut(&mut self) -> impl Iterator<Item = &mut View> {
        self.overlays.iter_mut().flatten().map(Overlay::owner_mut)
    }

    pub fn overlay_index(&self, document: DocumentId) -> Option<usize> {
        self.overlays.iter().position(|o| o.as_ref().is_some_and(|o| o.document_id() == Some(document)))
    }

    pub fn shared_overlay_file(&mut self, path: &Path) -> Option<SharedFile> {
        let overlay = self.overlays.iter_mut().flatten().find(|o| o.path == path || o.owner.shared_target().as_deref() == Some(path))?;
        overlay.sync_shared();
        overlay.shared_file()
    }

    pub fn overlay_reading_paths(&self) -> impl Iterator<Item = &Path> {
        (0..OVERLAY_LIMIT).filter_map(|index| self.overlay_reading_path_at(index))
    }

    pub fn overlay_reading_path_at(&self, index: usize) -> Option<&Path> {
        self.overlay_loads[index].as_ref().filter(|load| !load.waiting_shared && load.shared.is_none()).map(|load| load.path.as_path())
    }

    pub fn overlay_waiting_path_at(&self, index: usize) -> Option<&Path> {
        self.overlay_loads[index].as_ref().filter(|load| load.waiting_shared && !load.launch_deferred).map(|load| load.path.as_path())
    }

    pub fn attach_overlay_shared(&mut self, index: usize, shared: SharedFile) {
        let load = self.overlay_loads[index].as_mut().expect("waiting overlay");
        load.shared = Some(shared);
        load.waiting_shared = false;
    }

    pub fn start_shared_overlay(&mut self, index: usize, path: PathBuf, shared: SharedFile, quiet: bool) {
        self.wait_overlay_shared(index, path, quiet);
        self.attach_overlay_shared(index, shared);
    }

    pub fn wait_overlay_shared(&mut self, index: usize, path: PathBuf, quiet: bool) {
        self.cancel_overlay_load(index);
        let (_tx, rx) = channel();
        self.overlay_loads[index] = Some(OverlayLoad {
            path, identity: None, rx, quiet, started: Instant::now(), source: None, shared: None, waiting_shared: true,
            launch_deferred: false,
            #[cfg(test)] held: None,
        });
    }

    pub fn cancel_overlay_load(&mut self, index: usize) {
        if let Some(mut load) = self.overlay_loads[index].take() {
            if let Some(source) = &mut load.source { source.cancel_load(); }
            drop_later(Some(load));
        }
    }

    /// Markers appear first; preserve the one reader's forceplate, Comment and lazy EMG jobs
    /// so opening this same file in a primary view never requires another full marker read.
    pub fn start_overlay(&mut self, index: usize, ctx: &egui::Context, path: PathBuf, quiet: bool) {
        self.cancel_overlay_load(index);
        let mut source = Box::new(View::default());
        source.start_load(ctx, path.clone(), None);
        let (_, rx) = source.loading.take().expect("overlay reader started");
        self.overlay_loads[index] = Some(OverlayLoad {
            path,
            identity: None,
            rx,
            quiet,
            started: Instant::now(),
            source: Some(source), shared: None, waiting_shared: false,
            launch_deferred: false,
            #[cfg(test)]
            held: None,
        });
    }

    /// Tests: like `start_overlay`, but the test sends the markers through `held`.
    #[cfg(test)]
    pub fn hold_overlay(&mut self, index: usize, path: PathBuf, quiet: bool) {
        self.cancel_overlay_load(index);
        let (tx, rx) = channel();
        self.overlay_loads[index] = Some(OverlayLoad { path, identity: None, rx, quiet, started: Instant::now(), held: Some(tx), source: None, shared: None, waiting_shared: false, launch_deferred: false });
    }

    /// The overlay's markers, once they are in and this view shows its own file (not while
    /// that is being read: the two are compared on arrival). (file, data or why not, quiet).
    pub fn poll_overlay_at(&mut self, index: usize) -> Option<(PathBuf, Result<Overlay, String>, bool)> {
        if self.loading.is_some() || self.waiting_shared.is_some() || self.data.is_none() {
            return None;
        }
        let pending = self.overlay_loads[index].as_ref()?;
        if pending.waiting_shared { return None; }
        if let Some(shared) = pending.shared.clone() {
            let load = self.overlay_loads[index].take()?;
            let result = Overlay::from_shared(load.path.clone(), shared);
            if result.is_ok() { self.overlay_ms[index] = Some(ms_since(load.started)); }
            return Some((load.path, result, load.quiet));
        }
        let msg = match pending.rx.try_recv() {
            Ok(LoadMsg::Markers(r)) => r.map(|(d, _)| d),
            Ok(LoadMsg::Analog(..)) | Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("읽기가 중간에 끝났어요".to_owned()),
        };
        let mut load = self.overlay_loads[index].take()?;
        if msg.is_ok() {
            self.overlay_ms[index] = Some(ms_since(load.started));
        }
        let path = load.path;
        let mut source = load.source.take().unwrap_or_else(|| Box::new(View::default()));
        if let Some(identity) = load.identity.take() { source.set_pending_identity(identity); }
        let result = match msg {
            Ok(data) => Ok(Overlay::from_reader(path.clone(), data, load.rx, source)),
            Err(error) => {
                source.cancel_load();
                drop_later(Some((source, load.rx)));
                Err(error)
            }
        };
        Some((path, result, load.quiet))
    }

    pub fn take_overlay_at(&mut self, index: usize) -> Option<Overlay> {
        self.cancel_overlay_load(index);
        self.shown[index + 1] = true;
        let removed = self.overlays[index].take();
        if !self.has_overlays() { self.shown[0] = true; }
        removed
    }

    pub fn take_overlays(&mut self) -> [Option<Overlay>; OVERLAY_LIMIT] {
        std::array::from_fn(|index| self.take_overlay_at(index))
    }

    pub fn transfer_overlay_work_to(&mut self, target: &mut View) -> bool {
        let mut transferred = false;
        for overlay in self.overlays.iter_mut().flatten() {
            transferred |= overlay.transfer_work_to(target);
        }
        transferred
    }

    pub fn transfer_primary_work_to_overlay(&mut self, target: &mut View) -> bool {
        let Some(index) = self.document_id().and_then(|id| target.overlay_index(id)) else { return false };
        let owner = target.overlays[index].as_mut().expect("matching overlay").owner_mut();
        !self.owns_shared_file_work() || self.transfer_shared_loads(owner)
    }

    pub fn overlay_analog_work_pending(&self) -> bool {
        self.overlay_owners().any(|owner| owner.analog_work_pending()
            || owner.data.as_ref().is_some_and(|data| data.analog_pending))
    }

    pub fn poll_overlay_file_work(&mut self, ctx: &egui::Context) {
        self.poll_overlay_file_work_gated(ctx, |_| false);
    }

    pub fn poll_overlay_file_work_gated(&mut self, ctx: &egui::Context, allow_emg: impl Fn(Option<DocumentId>) -> bool) {
        let mut changed = false;
        for overlay in self.overlays.iter_mut().flatten() {
            if overlay.owner.file_work_pending() {
                overlay.owner.poll_started_comment_ids();
                overlay.owner.poll_comments();
                overlay.owner.poll_analog();
                if allow_emg(overlay.document_id()) { overlay.owner.request_emg(ctx); }
            }
            changed |= overlay.sync_shared();
        }
        if changed { drop_later(Some(std::mem::take(&mut self.lanes))); }
    }

    pub fn overlay_frame_at(&self, index: usize) -> Option<i64> {
        let (d, o) = (self.data.as_ref()?, self.overlays[index].as_ref()?);
        Some(self.pb.frame - d.start_frame + o.data.start_frame)
    }

    #[cfg(test)]
    pub fn overlay_path(&self) -> Option<&Path> { self.overlay_path_at(0) }
    #[cfg(test)]
    pub fn overlay_target(&self) -> Option<&Path> { self.overlay_target_at(0) }
    #[cfg(test)]
    pub fn overlay_owner(&self) -> Option<&View> { self.overlay_owners().next() }
    #[cfg(test)]
    pub fn overlay_owner_mut(&mut self) -> Option<&mut View> { self.overlay_owners_mut().next() }
    #[cfg(test)]
    pub fn overlay_document_id(&self) -> Option<DocumentId> { self.overlay_owner()?.document_id() }
    #[cfg(test)]
    pub fn overlay_reading_path(&self) -> Option<&Path> { self.overlay_reading_paths().next() }
    #[cfg(test)]
    pub fn overlay_waiting_shared_path(&self) -> Option<&Path> { self.overlay_waiting_path_at(0) }
    #[cfg(test)]
    pub fn overlay_frame(&self) -> Option<i64> { self.overlay_frame_at(0) }
    #[cfg(test)]
    pub fn poll_overlay(&mut self) -> Option<(PathBuf, Result<Overlay, String>, bool)> { self.poll_overlay_at(0) }
}
