//! `Export to C3D…` in the File menu and in Explorer's right click, only there (user). The window is
//! `ui/c3d_export.rs`. Files are written by `tak_core::c3d`.

use crate::app::*;
use crate::model::c3d_export::{first_options, OpenTake};
use crate::model::folder_browser::{Browser, Start};
use crate::storage::file_ops::{Done as FolderDone, Outcome};
use crate::storage::folder_reader::LocalDisk;
use crate::ui::c3d_export::{self, Chosen, Event};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use tak_core::c3d::{Options, Report, Source, Taken};
use tak_core::edit::DocumentSnapshot;

/// The open window and the files it is for.
pub(in crate::app) struct Window { files: Vec<PathBuf>, pub(in crate::app) view: c3d_export::Window }

use crate::model::action_source::Request;
/// Files being written on a worker. An export asked for meanwhile waits its turn.
pub(in crate::app) struct Job { request: Request, files: Vec<String>, rx: Receiver<Done>, line: String, waiting: VecDeque<(Vec<Work>, Options, Request)>, done: Done }

struct Work {
    source: PathBuf,
    opened: Option<Arc<std::sync::Mutex<tak_core::c3d::Opened>>>,
    edited: Option<DocumentSnapshot>,
    output: PathBuf,
    taken: Taken,
}

/// What came of the files so far: the new files, and the failed ones with the reason.
#[derive(Default)]
struct Done { saved: Vec<(PathBuf, Report)>, failed: Vec<(String, String)> }

impl Done {
    /// One line in one language. It names every file that failed.
    fn note(&self) -> String {
        let failed = self.failed.iter().map(|(file, why)| format!("{file}: {why}")).collect::<Vec<_>>().join(" · ");
        match (&self.saved[..], self.failed.len()) {
            ([(path, report)], 0) => format!("Exported {} · {} frames · {} markers · {} force plates", name_of(path), report.frames, report.markers, report.plates),
            (saved, 0) => format!("Exported {} C3D files", saved.len()),
            ([], _) => format!("C3D로 내보내지 못했어요. {failed}"),
            (saved, count) => format!("C3D 파일 {}개를 만들었고 {count}개는 못 만들었어요. {failed}", saved.len()),
        }
    }
}

use tak_core::take_paths::file_name as name_of;

impl TakViewerApp {
    pub(in crate::app) fn open_c3d_export(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let mut files: Vec<PathBuf> = files.into_iter()
            .filter(|path| !workspace::is_remote_root_key(path) && (tak_core::tak::is_take_path(path) || tak_core::takm::is_takm_path(path)
                || tak_core::c3d::command::is_c3d(path))).collect();
        files.dedup();
        let Some(first) = files.first() else { return };
        if self.dirty_prompt.is_some() { return; }
        let own = std::path::absolute(first).ok().and_then(|path| path.parent().map(Path::to_path_buf)).unwrap_or_default();
        let recent: Vec<PathBuf> = self.settings.c3d_folders.iter().map(PathBuf::from).collect();
        let saved = self.workspace.roots().iter().filter(|root| !workspace::is_remote_root_key(root));
        let start = Start {
            workspace: saved.map(|root| (root.clone(), self.workspace.name_of(root).map_or_else(|| workspace::folder_name(root), str::to_owned))).collect(),
            // The folder of the last export, else the folder of the take.
            here: recent.first().unwrap_or(&own).clone(), fallback: Some(own), recent,
            wanted: files.iter().map(|file| name_of(&Path::new(&name_of(file)).with_extension("c3d"))).collect(),
        };
        let disk = LocalDisk { utc_offset_minutes: capture::local_clock().1.unwrap_or(0) };
        let options = self.settings.c3d_export.as_ref().map_or_else(first_options, Options::remembered);
        let open = match files.as_slice() { [file] => self.c3d_take(file), _ => None };
        let view = c3d_export::Window::new(Browser::new(Arc::new(disk), ctx.clone(), start), options, open);
        self.close_c3d_export();
        self.c3d_window = Some(Window { files, view });
    }

    /// `--shot-c3d-sample`: the window with made-up folders.
    pub(crate) fn open_c3d_sample(&mut self, ctx: &egui::Context) {
        let Some(view) = crate::pictures::c3d_sample::window(ctx) else { return };
        self.c3d_window = Some(Window { files: vec![], view });
    }

    pub(in crate::app) fn close_c3d_export(&mut self) { drop_later(self.c3d_window.take()); }

    /// The open view of `file`, the active one first.
    fn c3d_view(&self, file: &Path) -> Option<&View> {
        std::iter::once(self.active).chain(self.open_views()).map(|slot| &self.views[slot])
            .chain(view_walk::hidden(&self.layout_tabs).flat_map(|(_, layout)| &layout.views))
            .flat_map(|view| std::iter::once(view).chain(view.overlay_owners()))
            .find(|view| view.remote.is_none() && view.path() == Some(file)
                && view.shared_target().as_deref() == Some(file)
                && view.edit_document.as_ref().is_none_or(|doc| doc.lock().is_ok_and(|doc|
                    doc.save_path().unwrap_or(doc.source_path()) == file)))
    }

    fn c3d_take(&self, file: &Path) -> Option<OpenTake> {
        let view = self.c3d_view(file)?;
        let take = &view.data.as_ref()?.take;
        Some(OpenTake { whole: (take.start_frame, take.end_frame), working: view.pb.working_range(), rate: take.frame_rate })
    }

    pub(in crate::app) fn show_c3d_export(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let Some(mut window) = self.c3d_window.take() else { return };
        // The tab row of the layouts lies in front of every window: title and × stay below it.
        let area = egui::Rect::from_min_max(egui::pos2(area.left(), area.top() + layout_tabs::TAB_STRIP_HEIGHT), area.max);
        if self.auto.is_some() { crate::pictures::c3d_sample::keep_focus(ctx); }
        // The green handles can move while the window is open.
        if let (true, [file]) = (window.view.open.is_some(), window.files.as_slice()) { window.view.open = self.c3d_take(file).or(window.view.open); }
        let (event, rect) = c3d_export::show(ctx, area, &mut window.view, self.dirty_prompt.is_some(), self.auto.is_some());
        if let (Some(rect), Some(regions)) = (rect, &mut self.shot_regions) { regions.record("Export to C3D", rect); }
        match event {
            Some((source, Event::Cancel)) => {
                self.log_action_from(source, "c3d_cancel", "Closed C3D export", || serde_json::Value::Null);
                return drop_later(Some(window));
            }
            Some((source, Event::Export(chosen))) => return self.with_source(source, |app| app.export_c3d(ctx, window, chosen)),
            Some((source, Event::MakeFolder(op))) => {
                if self.with_source(source, |app| app.file_op(ctx, op)) {
                    self.file_job.as_mut().expect("just started").for_export = true;
                } else {
                    let why = self.takm_note.take().map_or_else(String::new, |(why, _)| why);
                    window.view.browser.draft_done(Err(why));
                }
            }
            None => {}
        }
        self.c3d_window = Some(window);
    }

    /// A folder asked for in the window was made, or not.
    pub(in crate::app) fn c3d_folder_made(&mut self, outcome: &Outcome) {
        let Some(window) = &mut self.c3d_window else { return };
        window.view.browser.draft_done(match &outcome.done {
            Some(FolderDone::Folder(path)) => Ok(path.clone()),
            _ => Err(outcome.skipped.first().cloned().unwrap_or_else(|| "폴더를 만들지 못했어요.".into())),
        });
    }

    pub(in crate::app) fn export_c3d(&mut self, ctx: &egui::Context, window: Window, chosen: Chosen) {
        let options = Options { frames: chosen.frames, ..window.view.options.clone() };
        self.settings.c3d_export = Some(options.clone());
        push_recent(&mut self.settings.c3d_folders, chosen.folder.to_string_lossy().into_owned());
        let work: Vec<Work> = window.files.iter().zip(&chosen.names).map(|(source, name)| {
            let view = self.c3d_view(source);
            let opened = view.and_then(|v| v.data.as_ref()?.c3d.clone());
            let edited = view.and_then(|view| view.edit_document.as_ref())
                .and_then(|session| session.lock().ok().map(|document| document.snapshot())).filter(DocumentSnapshot::is_loaded);
            // A name that was taken meanwhile gets the next number. No file is ever replaced (user).
            Work { source: source.clone(), opened, edited, output: chosen.folder.join(name), taken: Taken::Number }
        }).collect();
        drop_later(Some(window));
        let request = self.action_request("export_c3d", "Export to C3D", || serde_json::json!({
            "files": work.iter().map(|w| action_queue::path_text(&w.source)).collect::<Vec<_>>(),
            "outputs": work.iter().map(|w| action_queue::path_text(&w.output)).collect::<Vec<_>>(), "options": options}));
        match &mut self.c3d_job {
            Some(job) => job.waiting.push_back((work, options, request)),
            None => self.c3d_job = Some(start(ctx, work, options, request)),
        }
    }

    pub(in crate::app) fn c3d_working(&self) -> Option<String> { self.c3d_job.as_ref().map(|job| job.line.clone()) }

    pub(in crate::app) fn poll_c3d(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.c3d_job.take() else { return };
        let first_saved = job.done.saved.len();
        let file_count = job.files.len();
        match job.rx.try_recv() {
            Ok(done) => { job.done.saved.extend(done.saved); job.done.failed.extend(done.failed); }
            Err(TryRecvError::Empty) => { self.c3d_job = Some(job); return; }
            Err(TryRecvError::Disconnected) => job.done.failed.extend(job.files.drain(..).map(|file| (file, "내보내기가 중간에 멈췄어요. 다시 해 주세요.".into()))),
        }
        self.log_action_from(self.result_source(&job.request), "export_c3d_done", "Finished C3D export", || serde_json::json!({
            "saved": job.done.saved.len() - first_saved, "files": file_count,
            "outputs": job.done.saved[first_saved..].iter().map(|(path, _)| action_queue::path_text(path)).collect::<Vec<_>>()}));
        if let Some((work, options, request)) = job.waiting.pop_front() {
            self.c3d_job = Some(Job { waiting: job.waiting, done: job.done, ..start(ctx, work, options, request) });
            return;
        }
        let note = job.done.note();
        self.takm_note = Some((note, ctx.input(|i| i.time)));
    }
}

fn start(ctx: &egui::Context, work: Vec<Work>, options: Options, request: Request) -> Job {
    let line = if let [one] = work.as_slice() { format!("Exporting {}…", name_of(&one.output)) } else { format!("Exporting {} C3D files…", work.len()) };
    let files = work.iter().map(|item| name_of(&item.source)).collect();
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = ctx.clone();
    std::thread::Builder::new().name("c3d-export".into()).spawn(move || {
        let mut done = Done::default();
        for item in &work {
            match write(item, &options) {
                Ok(saved) => done.saved.push(saved),
                Err(why) => done.failed.push((name_of(&item.source), why)),
            }
        }
        let _ = tx.send(done);
        wake.request_repaint();
    }).expect("start the export thread");
    Job { request, files, rx, line, waiting: VecDeque::new(), done: Done::default() }
}

fn write(work: &Work, options: &Options) -> Result<(PathBuf, Report), String> {
    let mut source = match &work.opened {
        Some(opened) => opened.lock().map_err(|_| "열린 C3D를 읽지 못했어요.".to_owned())?.export_source(),
        None => Source::read(&work.source).map_err(|e| read_error(&e.to_string()))?,
    };
    if let Some(edited) = &work.edited { source.apply(edited); }
    let mut options = options.clone();
    // The file may have become shorter after it was opened.
    let take = source.take();
    options.frames = options.frames.map(|(first, last)| (first.max(take.start_frame), last.min(take.end_frame))).filter(|(first, last)| first <= last);
    source.save(&options, &work.output, work.taken).map_err(|e| e.to_string())
}

/// The reader speaks English to developers. Its Korean lines are for the person.
fn read_error(why: &str) -> String {
    if why.chars().any(|c| ('가'..='힣').contains(&c)) { why.to_owned() } else { "파일을 읽을 수 없어요.".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexport_uses_the_open_c3d_and_unsaved_edits() {
        use tak_core::edit::{DefinitionEdit, EditDocument};
        let dir = tak_core::test_support::TempDir::new("reexport");
        let seed = dir.join("seed.bin");
        let source = dir.join("walk.c3d");
        let output = dir.join("other.c3d");
        std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
        Source::read(&seed).unwrap().save(&Options::default(), &source, Taken::Refuse).unwrap();
        let opened = tak_core::c3d::open(&source).unwrap();
        let mut doc = EditDocument::unloaded(source.clone());
        doc.install_prepared(doc.revision(), opened.prepare().unwrap().0).unwrap();
        let snap = doc.snapshot();
        let key = snap.track(&snap.track_order()[0]).unwrap().label.unwrap();
        let patch = snap.edit_definition(key, DefinitionEdit::Rename("Changed".into()), Default::default()).unwrap();
        doc.apply(&patch, true).unwrap();
        std::fs::write(&source, b"external").unwrap();
        let work = Work {
            source: source.clone(), opened: Some(Arc::new(std::sync::Mutex::new(opened))),
            edited: Some(doc.snapshot()), output: output.clone(), taken: Taken::Number,
        };
        write(&work, &Options::default()).unwrap();
        assert_eq!(tak_core::c3d::read(&output).unwrap().trajectories[0].name, "Changed");
        assert_eq!(std::fs::read(source).unwrap(), b"external");
    }

    #[test]
    fn the_note_names_every_file_that_failed() {
        let report = Report { frames: 5, markers: 4, analog_channels: 0, plates: 2 };
        let saved = |names: &[&str]| names.iter().map(|name| (PathBuf::from(format!("/d/{name}")), report)).collect();
        let failed = |names: &[&str]| names.iter().map(|name| ((*name).to_owned(), "파일을 읽을 수 없어요.".to_owned())).collect();
        let note = |good: &[&str], bad: &[&str]| Done { saved: saved(good), failed: failed(bad) }.note();
        assert_eq!(note(&["a (1).c3d"], &[]), "Exported a (1).c3d · 5 frames · 4 markers · 2 force plates");
        assert_eq!(note(&["a.c3d", "b.c3d"], &[]), "Exported 2 C3D files");
        assert_eq!(note(&["a.c3d"], &["b.tak", "c.tak"]), "C3D 파일 1개를 만들었고 2개는 못 만들었어요. b.tak: 파일을 읽을 수 없어요. · c.tak: 파일을 읽을 수 없어요.");
        assert_eq!(note(&[], &["b.tak"]), "C3D로 내보내지 못했어요. b.tak: 파일을 읽을 수 없어요.");
        assert_eq!(read_error("Truncated channel samples"), "파일을 읽을 수 없어요.");
        assert_eq!(read_error(".takm 파일이 아니에요."), ".takm 파일이 아니에요.");
    }
}
