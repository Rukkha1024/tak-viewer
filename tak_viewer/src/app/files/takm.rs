//! "`.takm`으로 저장" inside the viewer. A TAK takes no Comments, also not in a CSV: converting it
//! to TAKM here is the way to write them.
//!
//! - Three places, one action for a TAK: the button in the COMMENTS pane (the active view shows a
//!   TAK), the item in the `파일` menu (dim, with the reason under it, when it does not apply), the
//!   item in the Explorer right-click menu of a `.tak` file.
//! - Output `<stem>.takm` next to the TAK (`takm::path_for`), written on a background thread
//!   (`takm::convert`: temporary name, then renamed; the TAK is only read). The sibling
//!   `<stem>.comments.csv`, if any, goes into the new tail (`convert` does it, the CSV is only
//!   read). One conversion at a time.
//! - Already there: never overwritten; opened instead, and said so. Under a repository's
//!   `input/`: refused with the reason. A command run converts nothing (it writes nothing).
//! - Done: every view showing that TAK switches to the `.takm`, keeping frame, camera, marker
//!   selection, chosen plate (`Spot`), range and the file laid over it. That is a file open, so
//!   Ctrl+Z puts the TAK back (the `.takm` stays on disk; the app never deletes files). A TAK no
//!   view shows (Explorer) is converted only; its folder is listed again.

use crate::app::*;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{Receiver, TryRecvError};
use tak_core::edit::DocumentId;
use tak_core::take_paths::{file_name, file_size_mb as mb};
use tak_core::takm;

/// How long the result line stays in the status bar (s).
pub(in crate::app) const NOTE_S: f64 = 8.0;

/// What a conversion thread found.
pub(in crate::app) enum Outcome {
    /// Made (the conversion's numbers).
    Made(takm::Converted),
    /// `<stem>.takm` is there already: not touched, opened instead.
    Exists(PathBuf),
    Failed(String),
}

/// How the conversion of one file ended, for the queue of `takm_batch.rs`. The status bar has its
/// own line.
#[derive(Debug)]
pub(in crate::app) enum End {
    Made,
    /// Not touched, its `.takm` is there already.
    Exists,
    /// With the reason, empty when it stands in a window of its own.
    Refused(String),
}

/// A conversion running in the background.
pub(in crate::app) struct Job {
    request: crate::model::action_source::Request,
    pub(in crate::app) tak: PathBuf,
    had_source: bool,
    phase: Phase,
    identities: Identities,
    resolving: Option<Receiver<Identities>>,
    waiting: Option<Location>,
}

#[cfg(test)]
impl Job {
    pub(in crate::app) fn pending_state(&self) -> String {
        let phase = match &self.phase {
            Phase::Prepare => "preflight",
            Phase::Convert(_) => "conversion worker",
            Phase::Read { view: None, .. } => "destination preflight",
            Phase::Read { view: Some(view), .. } if view.data.is_none() => "staged marker read",
            Phase::Read { .. } => "publish staged result",
        };
        let output = match &self.phase { Phase::Read { out, .. } => Some(out), _ => None };
        format!("{:?}: {phase}, output={output:?}, identities worker={}, waiting on occurrence={:?}",
            self.tak, self.resolving.is_some(), self.waiting)
    }
}

type Identities = HashMap<PathBuf, PathBuf>;

enum Phase {
    Prepare,
    Convert(Receiver<Outcome>),
    /// `exists`: it was there before, nothing was made.
    Read { out: PathBuf, line: String, exists: bool, view: Option<Box<View>> },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(test, derive(Debug))]
pub(in crate::app) struct Location { tab: Option<layout_tabs::TabId>, slot: usize }

struct Occurrence {
    location: Location,
    current: DocumentId,
    // Keep the complete inactive primary, including deferred readers. The real overlay
    // always moves with the live occurrence, rather than being reloaded from a path.
    other: View,
}

pub(in crate::app) struct SwitchBatch { occurrences: Vec<Occurrence>, identities: Identities }
pub(in crate::app) type SharedBatch = Arc<Mutex<SwitchBatch>>;

fn path_identity(path: &Path, identities: &Identities) -> PathBuf {
    identities.get(path).cloned().unwrap_or_else(|| path.components().collect())
}
fn same_path(a: &Path, b: &Path, identities: &Identities) -> bool {
    path_identity(a, identities) == path_identity(b, identities)
}

/// The conversion of one TAK (background thread).
fn convert(tak: &Path) -> Outcome {
    let out = takm::path_for(tak, None);
    if out.exists() {
        return Outcome::Exists(out);
    }
    if takm::in_input(&out) {
        return Outcome::Failed("input/ 폴더 안이라 .takm을 만들지 않아요. TAK를 다른 폴더에 복사해서 여세요.".into());
    }
    match takm::convert(tak, None) {
        Ok(c) => Outcome::Made(c),
        // Made by someone else in between: still never overwritten.
        Err(_) if out.exists() => Outcome::Exists(out),
        Err(e) => Outcome::Failed(e),
    }
}

impl TakViewerApp {
    /// Why `tak` cannot be saved as `.takm` now (plain Korean), Ok when it can. Disk is not
    /// looked at here (the thread does).
    pub(in crate::app) fn takm_allowed(&self, tak: Option<&Path>) -> Result<PathBuf, String> {
        let Some(tak) = tak else { return Err("지금 화면에 TAK를 열면 쓸 수 있어요.".into()) };
        if remote_ui::is_remote_key(tak) {
            let slot=self.views.iter().position(|view|view.path()==Some(tak)).ok_or("이 원격 TAK를 먼저 화면에 열어 주세요.")?;
            if self.no_persist && !self.remote.write_probe {return Err("명령 실행은 서버에 쓰지 않아요.".into());}
            if !tak_core::tak::is_take_path(tak) {return Err("이미 .takm 파일이에요.".into());}
            if self.remote_saving(slot) {return Err("서버에 저장하는 중이에요.".into());}
            return Ok(tak.to_path_buf());
        }
        if !tak_core::tak::is_take_path(tak) && !(self.action_log.converting.as_deref() == Some(tak)
            && tak.extension().is_some_and(|e| e.eq_ignore_ascii_case("c3d"))) {
            return Err("지금 화면의 파일이 TAK가 아니에요(이미 .takm).".into());
        }
        if self.no_persist {
            return Err("명령 실행은 파일을 만들지 않아요.".into());
        }
        if let Some(j) = &self.takm_job {
            return Err(format!("{}을(를) .takm으로 만드는 중이에요. 끝난 뒤에 다시 누르세요.", file_name(&j.tak)));
        }
        Ok(tak.to_path_buf())
    }

    /// Save `tak` as `.takm` (COMMENTS pane button, `파일` menu, Explorer menu): starts the
    /// background conversion, or says why not in the status bar.
    pub(in crate::app) fn save_takm(&mut self, ctx: &egui::Context, tak: PathBuf) {
        let request = self.action_request("convert_request", "Save as .takm", || serde_json::json!({"file": action_queue::path_text(&tak)}));
        if !self.begin_takm(ctx, tak, &request) {
            self.action_log.result(&request, "convert_result", "Conversion refused", ||
                serde_json::json!({"outcome":self.takm_note.as_ref().map(|note| &note.0)}));
        }
    }

    fn begin_takm(&mut self, ctx: &egui::Context, tak: PathBuf, ticket: &crate::model::action_source::Request) -> bool {
        if self.progress_job.is_some() {
            self.takm_note = Some(("진행 상태를 저장 중이에요. 저장이 끝난 뒤 다시 해 주세요.".into(), ctx.input(|i| i.time)));
            return false;
        }
        if self.recording_job() {
            self.takm_note = Some((history::watch::delete::BUSY.into(), ctx.input(|i| i.time)));
            return false;
        }
        let now = ctx.input(|i| i.time);
        let tak = match self.takm_allowed(Some(&tak)) {
            Ok(t) => t,
            Err(why) => {
                self.takm_note = Some((why, now));
                return false;
            }
        };
        if remote_ui::is_remote_key(&tak) {
            if let Some(slot)=self.views.iter().position(|view|view.path()==Some(tak.as_path())) {
                self.with_result(ticket, |app| app.save_remote(ctx,slot,false));
                return self.remote_saving(slot);
            }
            return false;
        }
        let identities = self.takm_known_identities();
        if let Err(reason) = self.takm_source_ready(&tak, &identities) {
            self.takm_note = Some((reason, now));
            return false;
        }
        let locations = self.takm_locations(&tak, &identities);
        self.takm_note = None;
        self.takm_job = Some(Job { request: ticket.clone(), tak, had_source: !locations.is_empty(), phase: Phase::Prepare, identities, resolving: None, waiting: None });
        self.poll_takm(ctx);
        true
    }

    /// Status bar words while a conversion runs.
    pub(in crate::app) fn takm_working(&self) -> Option<String> {
        if let Some(words) = self.takm_batch_working() { return Some(words); }
        self.takm_job.as_ref().map(|j| format!("Saving {} as .takm…", file_name(&j.tak)))
    }

    fn takm_refused(&mut self, reason: String, now: f64) -> Option<End> {
        self.takm_note = Some((reason.clone(), now));
        Some(End::Refused(reason))
    }

    /// Complete conversion and the staged marker read before touching any live view. `None` = it
    /// goes on, or nothing is converted.
    pub(in crate::app) fn poll_takm(&mut self, ctx: &egui::Context) -> Option<End> {
        let Some(job) = self.takm_job.take() else { return None };
        let request = job.request.clone();
        self.with_result(&request, |app| {
            let end = app.advance_conversion(ctx, job);
            if app.takm_job.is_none() {
                if let Some(source) = app.action_log.converting.take() {
                    if matches!(end, Some(End::Made | End::Exists)) {
                        app.record_in(ctx, takm::path_for(&source, None));
                    }
                }
                app.log_action("convert_result", "Finished TAKM conversion", ||
                    serde_json::json!({"outcome":app.takm_note.as_ref().map(|note| &note.0)}));
            }
            end
        })
    }

    fn advance_conversion(&mut self, ctx: &egui::Context, mut job: Job) -> Option<End> {
        let now = ctx.input(|input| input.time);
        // A staged read only polls its own receiver. Hidden tabs and the filesystem are
        // untouched on every waiting frame; full preflight runs on arrivals/topology changes.
        if let Phase::Read { out, view: Some(staged), .. } = &mut job.phase {
            if staged.data.is_none() {
                let Some(loaded) = staged.poll_markers() else { self.takm_job = Some(job); return None };
                match loaded.result {
                    Ok((data, steps)) => {
                        staged.load_steps = steps;
                        self.next_file_id += 1;
                        staged.show(data, loaded.rx, self.next_file_id, self.settings.speed, now);
                        staged.poll_comments();
                    }
                    Err(reason) => {
                        let line = format!("{}을(를) 읽지 못해 화면은 그대로예요: {reason}", file_name(out));
                        return self.takm_refused(line, now);
                    }
                }
            }
        }
        if let Some(waiting) = job.waiting {
            let out = match &job.phase { Phase::Read { out, .. } => out, _ => &job.tak };
            if self.takm_view(waiting).is_some_and(|view| {
                ((view.loading.is_some() || view.waiting_shared_path().is_some()) && view.shared_target().is_some_and(|path| same_path(&path, out, &job.identities)))
                    || view.overlay_loads.iter().flatten().any(|load| same_path(&load.path, out, &job.identities))
            }) {
                self.takm_job = Some(job);
                return None;
            }
            job.waiting = None;
        }
        if let Phase::Convert(rx) = &job.phase {
            let outcome = match rx.try_recv() {
                Ok(outcome) => outcome,
                Err(TryRecvError::Empty) => { self.takm_job = Some(job); return None; }
                Err(TryRecvError::Disconnected) => Outcome::Failed("만드는 작업이 중간에 끝났어요.".into()),
            };
            let (out, line, exists) = match outcome {
                Outcome::Made(c) => {
                    let mut line = format!("Saved {} · {} → {}", file_name(&c.out), mb(c.tak_size), mb(c.takm_size));
                    if c.csv_beside.is_some() { line += &format!(" · Added {} Comments from CSV", c.imported); }
                    if let Some(dir) = c.out.parent() { self.workspace.relist(dir); }
                    (c.out, line, false)
                }
                Outcome::Exists(out) => {
                    if self.takm_batch.is_some() {
                        self.takm_note = Some((format!("Already .takm: {}", file_name(&out)), now));
                        return Some(End::Exists);
                    }
                    let line = format!("Opened existing {}.", file_name(&out));
                    (out, line, true)
                }
                Outcome::Failed(reason) => return self.takm_refused(format!("{}을(를) .takm으로 만들지 못했어요: {reason}", file_name(&job.tak)), now),
            };
            if self.takm_locations(&job.tak, &job.identities).is_empty() {
                if exists && !job.had_source { self.open(ctx, out); }
                self.takm_note = Some((line, now));
                return Some(if exists { End::Exists } else { End::Made });
            }
            job.phase = Phase::Read { out, line, exists, view: None };
        }
        if !self.resolve_takm_identities(ctx, &mut job) { self.takm_job = Some(job); return None; }
        let locations = self.takm_locations(&job.tak, &job.identities);
        if let Err(reason) = self.takm_source_ready(&job.tak, &job.identities) {
            return self.takm_refused(reason, now);
        }
        if matches!(job.phase, Phase::Prepare) {
            if !locations.is_empty() && !self.allow_takm_batch(&locations, &takm::path_for(&job.tak, None), &job.identities) { return Some(End::Refused(String::new())); }
            job.had_source |= !locations.is_empty();
            let source = job.tak.clone();
            let recording = self.action_log.converting.as_ref() == Some(&source);
            #[cfg(test)] let gate = self.takm_gate.take();
            job.phase = Phase::Convert(work_queue::spawn(ctx, move || {
                #[cfg(test)] if let Some(gate) = gate { let _ = gate.recv(); }
                work_queue::or_on_crash(|| {
                    if recording && takm::in_input(&source) { return Outcome::Failed("원본 폴더에는 녹화할 수 없어요.".into()); }
                    match convert(&source) {
                        Outcome::Exists(out) if recording && !matches!(takm::made_from(&out, &source, &|| false), Ok(Some(true))) =>
                            Outcome::Failed("같은 이름의 TAKM이 이 파일에서 만들어졌는지 확인할 수 없어요. 원본을 다른 폴더에 복사해 열어 주세요.".into()),
                        outcome => outcome,
                    }
                }, || Outcome::Failed("만드는 중 내부 오류가 났어요.".into()))
            }));
            self.takm_job = Some(job);
            return None;
        }
        let Phase::Read { out, line, exists, view } = &mut job.phase else { unreachable!() };
        let end = Some(if *exists { End::Exists } else { End::Made });
        if locations.is_empty() { self.takm_note = Some((line.clone(), now)); return end; }
        if !self.allow_takm_batch(&locations, out, &job.identities) { return Some(End::Refused(String::new())); }
        if self.save_destination_reserved(out) {
            return self.takm_refused("이 파일을 저장 중이에요. 끝난 뒤 다시 바꿔 주세요.".into(), now);
        }
        if let Some(shared) = self.takm_shared_file(out, &job.identities) {
            drop_later(view.take());
            self.apply_takm_switch(ctx, locations, shared, None, job.identities);
            self.takm_note = Some((line.clone(), now));
            return end;
        }
        if let Some(waiting) = self.takm_loading_location(out, &job.identities) {
            job.waiting = Some(waiting);
            self.takm_job = Some(job);
            return None;
        }
        if let Some(staged) = view.as_mut().filter(|staged| staged.data.is_some()) {
            let shared = staged.shared_file().expect("loaded TAKM document");
            self.apply_takm_switch(ctx, locations, shared, view.take().map(|view| *view), job.identities);
            self.takm_note = Some((line.clone(), now));
            return end;
        }
        let mut staged = Box::new(View::default());
        staged.start_load(ctx, out.clone(), None);
        *view = Some(staged);
        self.takm_job = Some(job);
        None
    }

    /// Canonicalization is confined to this worker. In-memory stamps resolve loaded views;
    /// newly opened/renamed/pending paths are resolved again before any file or view mutation.
    fn resolve_takm_identities(&self, ctx: &egui::Context, job: &mut Job) -> bool {
        if let Some(rx) = &job.resolving {
            match rx.try_recv() {
                Ok(paths) => { job.identities.extend(paths); job.resolving = None; }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => { job.resolving = None; return false; }
            }
        }
        job.identities.extend(self.takm_known_identities());
        let mut paths = vec![job.tak.clone(), match &job.phase { Phase::Read { out, .. } => out.clone(), _ => takm::path_for(&job.tak, None) }];
        for location in self.takm_live_locations() {
            let Some(view) = self.takm_view(location) else { continue };
            paths.extend(view.path().map(Path::to_path_buf));
            paths.extend(view.shared_target());
            paths.extend(view.overlay_paths().map(Path::to_path_buf));
            paths.extend(view.overlay_owners().filter_map(View::shared_target));
        }
        paths.retain(|path| !job.identities.contains_key(path));
        paths.sort(); paths.dedup();
        if paths.is_empty() { return true; }
        job.resolving = Some(work_queue::spawn(ctx, move || paths.into_iter().map(|path| {
            let there = tak_core::take_paths::resolved(&path);
            (path, there)
        }).collect()));
        false
    }

    fn takm_known_identities(&self) -> Identities {
        let mut identities = Identities::new();
        let mut add = |view: &View| {
            if view.loading.is_some() || view.waiting_shared_path().is_some() { return; }
            if let Some(canonical) = view.source_stamp.as_ref().and_then(|stamp| stamp.lock().ok().and_then(|stamp| stamp.as_ref().map(|stamp| stamp.0.clone()))) {
                if let Some(path) = view.path() { identities.insert(path.to_path_buf(), canonical.clone()); }
                if let Some(path) = view.shared_target() { identities.insert(path, canonical); }
            }
        };
        for location in self.takm_live_locations() {
            if let Some(view) = self.takm_view(location) { add(view); for owner in view.overlay_owners() { add(owner); } }
        }
        identities
    }

    fn takm_shared_file(&mut self, out: &Path, identities: &Identities) -> Option<views::SharedFile> {
        for location in self.takm_live_locations() {
            let Some(view) = self.takm_view(location) else { continue };
            let primary = view.shared_target().is_some_and(|path| same_path(&path, out, identities)) && view.loading.is_none() && view.waiting_shared_path().is_none();
            let overlay = view.overlay_owners().filter_map(View::shared_target).any(|path| same_path(&path, out, identities));
            if !primary && !overlay { continue; }
            let view = self.takm_view_mut(location).expect("matched live view");
            if primary { if let Some(shared) = view.shared_file() { return Some(shared); } }
            if overlay { if let Some(shared) = view.overlay_owners_mut().find(|owner| owner.shared_target().is_some_and(|path| same_path(&path, out, identities))).and_then(View::shared_file) { return Some(shared); } }
        }
        None
    }

    fn takm_loading_location(&self, out: &Path, identities: &Identities) -> Option<Location> {
        self.takm_live_locations().into_iter().find(|&location| self.takm_view(location).is_some_and(|view| {
            ((view.loading.is_some() || view.waiting_shared_path().is_some()) && view.shared_target().is_some_and(|path| same_path(&path, out, identities)))
                || view.overlay_loads.iter().flatten().any(|load| same_path(&load.path, out, identities))
        }))
    }

    /// Same path aliases and the shared edit identity identify a source occurrence.
    fn takm_locations(&self, tak: &Path, identities: &Identities) -> Vec<Location> {
        let source_ids: HashSet<_> = self.takm_live_locations().into_iter().filter_map(|location| {
            let view = self.takm_view(location)?;
            view.shared_target().filter(|path| same_path(path, tak, identities)).and_then(|_| view.document_id())
        }).collect();
        self.takm_live_locations().into_iter().filter(|&location| self.takm_view(location).is_some_and(|view| {
            view.shared_target().is_some_and(|path| same_path(&path, tak, identities))
                || view.document_id().is_some_and(|id| source_ids.contains(&id))
        })).collect()
    }

    fn takm_live_locations(&self) -> Vec<Location> {
        let mut locations: Vec<_> = self.views.iter().enumerate().map(|(slot, _)| Location { tab: self.layout_tabs.active_id(), slot }).collect();
        for tab in self.layout_tabs.tabs() {
            if tab.layout.is_some() {
                locations.extend((0..MAX_VIEWS).map(|slot| Location { tab: Some(tab.id), slot }));
            }
        }
        locations
    }

    fn takm_view(&self, location: Location) -> Option<&View> {
        if location.tab == self.layout_tabs.active_id() { self.views.get(location.slot) }
        else { self.layout_tabs.tab(location.tab?).and_then(|tab| tab.layout.as_ref())?.views.get(location.slot) }
    }

    fn takm_view_mut(&mut self, location: Location) -> Option<&mut View> {
        if location.tab == self.layout_tabs.active_id() { self.views.get_mut(location.slot) }
        else { self.layout_tabs.tab_mut(location.tab?).and_then(|tab| tab.layout.as_mut())?.views.get_mut(location.slot) }
    }

    fn takm_ui_busy(&self, location: Location) -> bool {
        if location.tab == self.layout_tabs.active_id() { self.marker_ui[location.slot].has_pending_work() }
        else { self.layout_tabs.tab(location.tab.unwrap()).and_then(|tab| tab.layout.as_ref()).is_some_and(|runtime| runtime.marker_ui[location.slot].has_pending_work()) }
    }

    /// Refuse before creating a raw sibling: Ctrl+S is the path that saves marker edits.
    fn takm_source_ready(&self, tak: &Path, identities: &Identities) -> Result<(), String> {
        for location in self.takm_locations(tak, identities) {
            let view = self.takm_view(location).expect("live location");
            if view.marker_dirty() || view.comments.pending > 0 || view.comments.failed.is_some()
                || view.edit_refresh.is_some() || self.takm_ui_busy(location)
                || view.document_id().is_some_and(|id| self.overlay_marker_ui.get(&id).is_some_and(marker_edit::MarkerUi::has_pending_work)) {
                return Err(concat!("편집이나 저장이 아직 끝나지 않았어요. ", command_key!(), "+S로 편집을 저장한 뒤 .takm으로 바꿔 주세요.").into());
            }
            if view.loading.is_some() || view.remote_loading.is_some() || view.waiting_shared_path().is_some() || view.data.is_none() {
                return Err("TAK를 읽는 중이에요. 다 읽은 뒤 .takm으로 바꿔 주세요.".into());
            }
        }
        Ok(())
    }

    /// Conversion and history both switch all affected primaries together, keeping overlays.
    fn allow_takm_batch(&mut self, locations: &[Location], out: &Path, identities: &Identities) -> bool {
        if locations.iter().any(|&location| self.takm_view(location).is_some_and(|view| {
            view.overlay_owners().filter_map(View::shared_target).any(|path| same_path(&path, out, identities))
                || view.overlay_loads.iter().flatten().any(|load| same_path(&load.path, out, identities))
        })) {
            self.notice = Some("바꾸려는 .takm을 이미 이 화면에 얹어 보고 있어요. 그 파일을 내린 뒤 다시 바꿔 주세요.".into());
            return false;
        }
        let removed: HashSet<_> = locations.iter().copied().collect();
        let mut files = HashSet::new();
        for location in self.takm_live_locations() {
            let Some(view) = self.takm_view(location) else { continue };
            Self::count_view_files(view, &mut files, removed.contains(&location), |path| path_identity(path, identities));
        }
        files.insert(path_identity(out, identities));
        if files.len() <= MAX_OPEN_FILES { return true; }
        self.notice_open_file_limit();
        false
    }

    /// Tests start here, with a `.takm` that is there already: the staged read and the switch
    /// without a conversion. `true` = handled, also when refused.
    #[cfg(test)]
    pub(in crate::app) fn switch_to_takm(&mut self, ctx: &egui::Context, tak: &Path, out: &Path) -> bool {
        let identities = self.takm_known_identities();
        let locations = self.takm_locations(tak, &identities);
        if locations.is_empty() { return false; }
        if let Err(reason) = self.takm_source_ready(tak, &identities) {
            self.takm_note = Some((reason, ctx.input(|i| i.time)));
            return true;
        }
        if self.takm_job.is_some() || self.save_destination_reserved(out) { return true; }
        let request = self.action_request("convert_request", "Switch to TAKM", || serde_json::json!({"file":action_queue::path_text(tak)}));
        self.takm_job = Some(Job { request, tak: tak.to_path_buf(), had_source: true, phase: Phase::Read { out: out.to_path_buf(), line: format!("Opened {}.", file_name(out)), exists: true, view: None }, identities, resolving: None, waiting: None });
        self.poll_takm(ctx);
        true
    }

    fn apply_takm_switch(&mut self, ctx: &egui::Context, locations: Vec<Location>, shared: views::SharedFile, mut staged: Option<View>, identities: Identities) {
        let now = ctx.input(|i| i.time);
        self.observe(true);
        let mut occurrences = Vec::new();
        for location in locations {
            self.next_file_id += 1;
            let mut incoming = staged.take().unwrap_or_else(|| {
                let mut view = View::default();
                drop_later(view.show_shared_file(shared.clone(), self.next_file_id, self.settings.speed, now));
                view
            });
            let old = self.takm_view_mut(location).expect("preflighted occurrence");
            incoming.cam = old.cam;
            incoming.follow_target = old.follow_target;
            incoming.pb.speed = old.pb.speed;
            incoming.pb.set_frame(old.pb.frame, now);
            incoming.pb.playing = old.pb.playing;
            incoming.range = old.range;
            incoming.apply_uid_selection(&old.edit_selection_state());
            incoming.armed_label = old.armed_label;
            // Forceplate values may still be arriving. Their selected index belongs to
            // the occurrence and must not disappear during the markers-first switch.
            incoming.plate = old.plate.filter(|&plate| incoming.data.as_ref()
                .is_some_and(|data| data.analog_pending || plate < data.plates.len()));
            incoming.fresh = false;
            // Never drawn, or nothing in it to fit: the camera is not one of this file yet.
            incoming.fit_pending = old.fit_pending;
            incoming.fit_to = old.fit_to;
            incoming.fit_source = old.fit_source.clone();
            incoming.preview_fit = old.preview_fit;
            incoming.overlays = std::mem::take(&mut old.overlays);
            incoming.overlay_loads = std::mem::take(&mut old.overlay_loads);
            incoming.shown = old.shown;
            incoming.overlay_ms = old.overlay_ms;
            let current = incoming.document_id().expect("TAKM document");
            let other = std::mem::replace(old, incoming);
            occurrences.push(Occurrence { location, current, other });
        }
        self.handoff_takm_readers(&mut occurrences);
        self.error = None;
        self.push_history(vec![undo::Part::TakmSwitch { batch: Arc::new(Mutex::new(SwitchBatch { occurrences, identities })) }]);
        self.observe(false);
    }

    pub(in crate::app) fn takm_batch_ready(&self, batch: &SharedBatch) -> bool {
        batch.lock().ok().is_some_and(|batch| batch.occurrences.iter().all(|entry| {
            self.takm_view(entry.location).is_some_and(|view| view.document_id() == Some(entry.current)
                && view.loading.is_none() && view.waiting_shared_path().is_none())
        }))
    }

    /// Other opens must reserve the pending destination against the same final file set.
    /// A source closed/replaced while the worker ran is never reopened by its completion.
    pub(in crate::app) fn takm_reserved_replacement(&self) -> Option<(PathBuf, PathBuf)> {
        let job = self.takm_job.as_ref()?;
        if !job.had_source { return None; }
        let out = match &job.phase {
            Phase::Prepare | Phase::Convert(_) => takm::path_for(&job.tak, None),
            Phase::Read { out, .. } => out.clone(),
        };
        Some((job.tak.clone(), path_identity(&out, &job.identities)))
    }

    /// Undo removes all affected primaries together. A surviving overlay or unaffected
    /// primary keeps the document alive; otherwise ask once for the last dirty document.
    pub(in crate::app) fn guard_takm_batch(&mut self, batch: &SharedBatch, redo: bool, skipped: usize) -> bool {
        if self.dirty_prompt.is_some() { return true; }
        let Ok(batch) = batch.lock() else { return true };
        let removed: HashSet<_> = batch.occurrences.iter().map(|entry| entry.location).collect();
        let locations = self.takm_live_locations();
        let mut checked = HashSet::new();
        for entry in &batch.occurrences {
            if let Some(view) = self.takm_view_mut(entry.location) { view.sync_shared(); }
            let Some(view) = self.takm_view(entry.location) else { continue };
            if self.takm_ui_busy(entry.location)
                || self.overlay_marker_ui.get(&entry.current).is_some_and(marker_edit::MarkerUi::has_pending_work) {
                self.notice = Some("편집이나 저장이 끝난 뒤 되돌려 주세요.".into());
                return true;
            }
            if !checked.insert(entry.current) { continue; }
            let survives = locations.iter().any(|&location| self.takm_view(location).is_some_and(|view| {
                (!removed.contains(&location) && view.document_id() == Some(entry.current))
                    || view.overlay_index(entry.current).is_some()
            }));
            if !survives && (view.marker_dirty() || view.comments.pending > 0 || view.comments.failed.is_some()) {
                if let Some(tab) = entry.location.tab {
                    let original = self.layout_tabs.active_id();
                    if original != Some(tab) && self.tab_close_origin.is_none() { self.tab_close_origin = Some((tab, original)); }
                    self.switch_layout_tab_internal(tab);
                }
                self.observe(false);
                return self.guard_primary_dirty(entry.location.slot, marker_edit::PendingTransition::Undo { redo, skipped });
            }
        }
        let mut identities = batch.identities.clone();
        identities.extend(self.takm_known_identities());
        let targets: Vec<_> = batch.occurrences.iter().filter_map(|entry| entry.other.shared_target()).collect();
        // Include each destination, since a save may have renamed one retained side.
        for target in &targets {
            if !self.allow_takm_batch(&removed.iter().copied().collect::<Vec<_>>(), target, &identities) { return true; }
        }
        false
    }

    pub(in crate::app) fn takm_batch_words(&self, batch: &SharedBatch) -> String {
        let Ok(batch) = batch.lock() else { return "Switch TAKM File".into() };
        let Some(first) = batch.occurrences.first() else { return "Switch TAKM File".into() };
        let name = self.takm_view(first.location).and_then(View::path).map(file_name).unwrap_or_default();
        if batch.occurrences.len() == 1 { format!("Open {name}") }
        else { format!("Open {name} · {} views", batch.occurrences.len()) }
    }

    pub(in crate::app) fn swap_takm_batch(&mut self, batch: &SharedBatch, now: f64) -> bool {
        let Ok(mut batch) = batch.lock() else { return false };
        let mut identities = batch.identities.clone();
        identities.extend(self.takm_known_identities());
        // Join any copy opened since the switch; never resurrect an independent document.
        for entry in &mut batch.occurrences {
            if let Some(path) = entry.other.shared_target() {
                if let Some(shared) = self.takm_shared_file(&path, &identities) {
                    if !entry.other.adopt_shared_preserving_state(shared, now) { return false; }
                }
            }
        }
        if batch.occurrences.iter().any(|e| self.action_log.records(self.takm_view(e.location).and_then(View::path))) {
            self.action_log.stop();
        }
        for entry in &mut batch.occurrences {
            let Some(live) = self.takm_view_mut(entry.location) else { return false };
            entry.other.overlays = std::mem::take(&mut live.overlays);
            entry.other.overlay_loads = std::mem::take(&mut live.overlay_loads);
            entry.other.shown = live.shown;
            entry.other.overlay_ms = live.overlay_ms;
            entry.other.sync_shared();
            entry.other.pb.set_frame(entry.other.pb.frame, now);
            std::mem::swap(live, &mut entry.other);
            entry.current = live.document_id().expect("retained document");
        }
        self.handoff_takm_readers(&mut batch.occurrences);
        true
    }

    /// An old primary can still own the sole EMG/Comment/analog reader for an unchanged
    /// live overlay. History is not polled, so move that reader to its live document owner.
    fn handoff_takm_readers(&mut self, occurrences: &mut [Occurrence]) {
        let live = self.takm_live_locations();
        for entry in occurrences {
            if !entry.other.owns_shared_file_work() { continue; }
            let document = entry.other.document_id();
            for &location in &live {
                let Some(target) = self.takm_view_mut(location) else { continue };
                if document.is_some() && target.document_id() == document {
                    if entry.other.transfer_shared_loads(target) { break; }
                } else if document.is_some_and(|id| target.overlay_index(id).is_some())
                    && entry.other.transfer_primary_work_to_overlay(target) { break; }
            }
        }
    }
}

#[cfg(test)]
mod tests;
