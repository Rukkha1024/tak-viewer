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
use tak_core::c3d::{ExportFolder, Options, Report, Source};
use tak_core::edit::DocumentSnapshot;

/// The open window and the files it is for.
pub(in crate::app) struct Window { files: Vec<PathBuf>, pub(in crate::app) view: c3d_export::Window }

use crate::model::action_source::Request;
/// Files being written on a worker. An export asked for meanwhile waits its turn.
pub(in crate::app) struct Job { request: Request, files: Vec<String>, rx: Receiver<Done>, line: String, waiting: VecDeque<(Vec<Work>, Options, Request)>, done: Done }

struct Work {
    source: PathBuf,
    input: Option<Capture>,
    output: PathBuf,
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

    /// Open views, active first, including hidden layouts and overlays.
    fn c3d_views(&self) -> impl Iterator<Item = &View> {
        std::iter::once(self.active).chain(self.open_views()).map(|slot| &self.views[slot])
            .chain(view_walk::hidden(&self.layout_tabs).flat_map(|(_, layout)| &layout.views))
            .flat_map(|view| std::iter::once(view).chain(view.overlay_owners()))
    }

    fn c3d_view(&self, file: &Path) -> Option<&View> {
        self.c3d_views().find(|view| view.remote.is_none() && view.path() == Some(file)
                && view.shared_target().as_deref() == Some(file)
                && view.edit_document.as_ref().is_none_or(|doc| doc.lock().is_ok_and(|doc|
                    doc.save_path().unwrap_or(doc.source_path()) == file)))
    }

    pub(in crate::app) fn live_c3d(
        &self, request: &crate::platform::control::Request, ticket: crate::platform::control::Ticket,
    ) -> Result<(), String> {
        use tak_core::c3d::command;
        use tak_core::cli_args::CommandError;
        let batch = request.export_c3d_batch.is_some();
        let args = request.export_c3d.as_ref().or(request.export_c3d_batch.as_ref()).unwrap().clone();
        let dry = request.dry_run;
        command::path_indices(&args, batch)?;
        // Capture once, before the worker resolves aliases or reads any files.
        let mut captures = Vec::new();
        for view in self.c3d_views().filter(|v| v.remote.is_none()) {
            let Some(file) = view.path() else { continue };
            let input = (|| {
                if view.try_shared_target()?.as_deref() != Some(file) { return Ok(None); }
                let doc = view.edit_document.as_ref().map(|d| d.try_lock())
                    .transpose().map_err(|_| "마커 편집 문서를 사용 중이에요.")?;
                if doc.as_ref().is_some_and(|d| d.save_path().unwrap_or(d.source_path()) != file) {
                    return Ok(None);
                }
                Ok::<_, String>(Some(capture(self, view, doc.as_deref())))
            })();
            if let Some(result) = input.transpose() { captures.push((file.to_owned(), result)); }
        }
        std::thread::Builder::new().name("live-c3d".into()).spawn(move || {
            let result = command::export_with(&args, batch, dry, |s| s.into(), |file| {
                let found = captures.iter().find(|(path, _)| Self::same_local_path(path, file));
                let input = found.map(|(_, result)| result.as_ref()).transpose().map_err(String::clone);
                (found.is_some(), input.and_then(|input| read_source(file, input).map(|take| (take, input.is_some_and(|c| c.dirty)))))
            }).map_err(|e| match e { CommandError::Argument(s) | CommandError::Failure(s) => s })
              .and_then(|(report, code)| {
                  if !batch && code != 0 { return Err(report.items[0]["error"].as_str().unwrap_or_default().into()); }
                  Ok(serde_json::json!({"items": report.items, "complete":code == 0}))
              });
            ticket.finish(result);
        }).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn c3d_take(&self, file: &Path) -> Option<OpenTake> {
        let view = self.c3d_view(file)?;
        let take = &view.data.as_ref()?.take;
        Some(OpenTake { whole: (take.start_frame, take.end_frame), working: view.pb.working_range(), rate: take.frame_rate })
    }

    pub(in crate::app) fn show_c3d_export(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let Some(mut window) = self.c3d_window.take() else { return };
        // Keep the export title and × below the layout row, even in a short viewer.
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
            let doc = view.and_then(|v| v.edit_document.as_ref()).and_then(|d| d.lock().ok());
            let input = view.map(|v| capture(self, v, doc.as_deref()));
            // A name that was taken meanwhile gets the next number. No file is ever replaced (user).
            Work { source: source.clone(), input, output: chosen.folder.join(name) }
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
        let folder = work.first().and_then(|item| item.output.parent()).ok_or_else(|| "저장할 폴더를 골라 주세요.".to_owned())
            .and_then(|p| ExportFolder::new(p).map_err(|e| e.to_string()));
        for item in &work {
            let result = folder.as_ref().map_err(String::clone).and_then(|dir| write(item, &options, dir));
            match result {
                Ok(saved) => done.saved.push(saved),
                Err(why) => done.failed.push((name_of(&item.source), why)),
            }
        }
        let _ = tx.send(done);
        wake.request_repaint();
    }).expect("start the export thread");
    Job { request, files, rx, line, waiting: VecDeque::new(), done: Done::default() }
}

#[derive(Default)]
struct Capture {
    stamp: Option<(PathBuf, u64, Option<std::time::SystemTime>)>,
    busy: Option<crate::model::views::SourceStamp>,
    packed: Option<(u64, [u8; 32])>,
    version: Option<tak_core::edit::save::FileVersion>,
    original: Option<Arc<tak_core::view_data::ViewData>>,
    opened: Option<Arc<std::sync::Mutex<tak_core::c3d::Opened>>>,
    edited: Option<DocumentSnapshot>,
    dirty: bool,
}

fn capture(app: &TakViewerApp, view: &View, doc: Option<&tak_core::edit::EditDocument>) -> Capture {
    let mut busy = None;
    let stamp = view.source_stamp.as_ref().and_then(|s| match s.try_lock() {
        Ok(value) => value.clone(),
        Err(_) => { busy = Some(s.clone()); None }
    });
    let version = doc.and_then(|d| app.marker_sessions.get(&d.id())).and_then(|s| s.current_version.clone());
    Capture {
        stamp, busy, packed: view.packed_identity(),
        original: view.data.clone(),
        version,
        opened: view.data.as_ref().and_then(|data| data.c3d.clone()),
        edited: doc.map(|d| d.snapshot()).filter(DocumentSnapshot::is_loaded),
        dirty: doc.is_some_and(|d| d.is_dirty()),
    }
}

fn read_source(file: &Path, input: Option<&Capture>) -> Result<Source, String> {
    read_using(file, input, |path| std::fs::File::open(path))
}

fn read_using(file: &Path, input: Option<&Capture>, open: impl FnOnce(&Path) -> std::io::Result<std::fs::File>) -> Result<Source, String> {
    let Some(c) = input else { return Source::read(file).map_err(|e| read_error(&e.to_string())) };
    let mut source = if let Some(opened) = &c.opened {
        opened.lock().map_err(|_| "열린 C3D를 읽지 못했어요.".to_owned())?.export_source()
    } else {
        let changed = || "열어 둔 파일이 바뀌었거나 확인할 수 없어요. 다시 열어 주세요.".to_owned();
        let stamp = if let Some(busy) = &c.busy {
            let mut attempts = 10;
            loop {
                if let Ok(value) = busy.try_lock() { break value.clone(); }
                if attempts == 0 { return Err("파일 정보를 사용 중이에요. 잠시 뒤 다시 해 주세요.".into()); }
                attempts -= 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        } else { c.stamp.clone() };
        let (path, size, time) = stamp.ok_or_else(changed)?;
        if file.canonicalize().ok().as_ref() != Some(&path) { return Err(changed()); }
        let handle = open(&path).map_err(|_| changed())?;
        let mut source = Source::read_open(file, handle, (size, time), c.version.as_ref(), c.packed).map_err(|_| changed())?;
        if let Some(view) = &c.original {
            if !source.use_open_devices(&view.take)
                || (c.version.is_none() && !source.matches_original(&view.take)) { return Err(changed()); }
        } else if c.version.is_none() { return Err(changed()); }
        source
    };
    if let Some(edited) = &c.edited { source.apply(edited); }
    Ok(source)
}

fn write(work: &Work, options: &Options, folder: &ExportFolder) -> Result<(PathBuf, Report), String> {
    let source = read_source(&work.source, work.input.as_ref())?;
    let mut options = options.clone();
    // The file may have become shorter after it was opened.
    let take = source.take();
    options.frames = options.frames.map(|(first, last)| (first.max(take.start_frame), last.min(take.end_frame))).filter(|(first, last)| first <= last);
    folder.save_numbered(&source, &options, &work.output).map_err(|e| e.to_string())
}

/// The reader speaks English to developers. Its Korean lines are for the person.
fn read_error(why: &str) -> String {
    if why.chars().any(|c| ('가'..='힣').contains(&c)) { why.to_owned() } else { "파일을 읽을 수 없어요.".into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_take_formats() {
        let dir = tak_core::test_support::TempDir::new("formats");
        let raw = tak_core::sample_tak::sample_tak_with_export_plate();
        let mut plain = Vec::new();
        tak_core::takm::write(&mut plain, &raw, "walk.tak", "").unwrap();
        let mut packed = Vec::new();
        tak_core::takm::write_v2_from_v1(&mut packed, &plain).unwrap();
        for (name, bytes) in [("raw.bin", raw), ("plain.takm", plain), ("packed.takm", packed)] {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let mut input = fixture(&path);
            let mut expected = Vec::new();
            let source = Source::read(&path).unwrap();
            source.write(&Options::default(), &mut expected).unwrap();
            for prepared in [true, false] {
                if !prepared {
                    input.version = None;
                    input.edited = None;
                    input.original = Some(Arc::new(tak_core::view_data::ViewData::build(source.take().clone())));
                }
                let mut actual = Vec::new();
                read_source(&path, Some(&input)).unwrap().write(&Options::default(), &mut actual).unwrap();
                assert!(actual == expected, "{name}, prepared={prepared}");
            }
        }
    }

    #[test]
    fn one_take_restore() {
        let dir = tak_core::test_support::TempDir::new("restore");
        let path = dir.join("walk.takm");
        let put = |data: &[u8]| tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(), data, "walk.tak", "").unwrap();
        put(&tak_core::sample_tak::sample_tak_for_label_walk());
        let input = fixture(&path);
        let result = read_using(&path, Some(&input), |file| {
            let backup = dir.join("held.takm");
            std::fs::rename(file, &backup).unwrap();
            put(&tak_core::sample_tak::sample_tak_with_devices());
            let read = std::fs::File::open(file);
            std::fs::remove_file(file).unwrap();
            std::fs::rename(backup, file).unwrap();
            read
        });
        assert!(result.is_err());
    }

    #[test]
    fn one_take_same_stamp() {
        let dir = tak_core::test_support::TempDir::new("same_stamp");
        let path = dir.join("source.takm");
        let original = tak_core::sample_tak::sample_tak_with_export_plate();
        let put = |data: &[u8]| tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(), data, "walk.tak", "").unwrap();
        put(&original);
        let input = fixture(&path);
        let meta = path.metadata().unwrap();
        let mut other = original;
        let key: Vec<u8> = "LKNE".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let pos = other.windows(key.len()).position(|x| x == key).unwrap();
        other[pos] = b'Z';
        let sample = [299u32.to_le_bytes(), 150.5f32.to_le_bytes()].concat();
        let last = other.windows(sample.len()).rposition(|x| x == sample).unwrap();
        other[last + 4..last + 8].copy_from_slice(&42f32.to_le_bytes());
        put(&other);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(meta.modified().unwrap()).unwrap();
        assert_eq!(path.metadata().unwrap().len(), meta.len());
        assert!(Source::read(&path).unwrap().take().trajectories.iter().any(|t| t.name == "ZKNE"));
        assert!(read_source(&path, Some(&input)).is_err());
    }

    fn fixture(path: &Path) -> Capture {
        use tak_core::edit::{EditDocument, PreparedInput};
        let mut doc = EditDocument::unloaded(path.to_owned());
        doc.install_prepared(doc.revision(), PreparedInput::read_from_path(path).unwrap().0).unwrap();
        let meta = path.metadata().unwrap();
        Capture { stamp: Some((path.canonicalize().unwrap(), meta.len(), meta.modified().ok())),
            version: Some(tak_core::edit::save::FileVersion::capture(path).unwrap()),
            edited: Some(doc.snapshot()), ..Default::default() }
    }

    #[test]
    #[ignore = "explicit export timing"]
    fn one_take_timing() {
        let dir = tak_core::test_support::TempDir::new("timing");
        let path = dir.join("long.takm");
        std::fs::write(&path, tak_core::sample_tak::long_takm(150_000)).unwrap();
        let input = fixture(&path);
        for baseline in [true, false, true, false, true, false] {
            let start = std::time::Instant::now();
            let source = if baseline {
                let check = || {
                    let (name, size, time) = input.stamp.as_ref().unwrap();
                    assert_eq!(&path.canonicalize().unwrap(), name);
                    assert_eq!(tak_core::file_stamp::at(&path).unwrap(), (*size, *time));
                };
                check();
                let mut source = Source::read(&path).unwrap();
                check();
                source.apply(input.edited.as_ref().unwrap());
                source
            } else { read_source(&path, Some(&input)).unwrap() };
            let report = source.write(&Options::default(), &mut std::io::sink()).unwrap();
            eprintln!("baseline={baseline} export {} frames {} ms", report.frames, start.elapsed().as_millis());
        }
    }

    #[test]
    fn g1_window_source_version() {
        use tak_core::edit::{EditDocument, PreparedInput};
        let dir = tak_core::test_support::TempDir::new("window_version");
        let source = dir.join("walk.takm");
        let make = |bytes: Vec<u8>| tak_core::takm::write(&mut std::fs::File::create(&source).unwrap(),
            &bytes, "walk.tak", "").unwrap();
        make(tak_core::sample_tak::sample_tak_for_label_walk());
        let mut doc = EditDocument::unloaded(source.clone());
        doc.install_prepared(doc.revision(), PreparedInput::read_from_path(&source).unwrap().0).unwrap();
        let output = dir.join("out.c3d");
        let folder = ExportFolder::new(&dir).unwrap();
        let work = Work { source: source.clone(), output: output.clone(),
            input: Some(fixture(&source)) };
        let options = Options::default();
        write(&work, &options, &folder).unwrap();
        let bytes = std::fs::read(&output).unwrap();
        // Unchanged file, default options, previous window writer.
        let mut reference = Source::read(&source).unwrap();
        reference.apply(&doc.snapshot());
        let mut expected = Vec::new();
        reference.write(&options, &mut expected).unwrap();
        assert_eq!(bytes, expected);
        assert_eq!(bytes.len(), 4528);
        assert_eq!(bytes.iter().fold(0u64, |v,b| v.wrapping_mul(31).wrapping_add(*b as u64)), 0x339fdf38b29d67a2);
        std::fs::remove_file(&output).unwrap();
        make(tak_core::sample_tak::sample_tak_with_devices());
        let result = write(&work, &options, &folder);
        assert!(result.err().unwrap().contains("바뀌"));
        assert!(!output.exists());
        let disk = Work { input: None, ..work };
        assert_eq!(write(&disk, &options, &folder).unwrap().1.frames, 300);
    }

    #[test]
    fn reexport_uses_the_open_c3d_and_unsaved_edits() {
        use tak_core::edit::{DefinitionEdit, EditDocument};
        let dir = tak_core::test_support::TempDir::new("reexport");
        let seed = dir.join("seed.bin");
        let source = dir.join("walk.c3d");
        let output = dir.join("other.c3d");
        std::fs::write(&seed, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
        Source::read(&seed).unwrap().save(&Options::default(), &source, tak_core::c3d::Taken::Refuse).unwrap();
        let opened = tak_core::c3d::open(&source).unwrap();
        let mut doc = EditDocument::unloaded(source.clone());
        doc.install_prepared(doc.revision(), opened.prepare().unwrap().0).unwrap();
        let snap = doc.snapshot();
        let key = snap.track(&snap.track_order()[0]).unwrap().label.unwrap();
        let patch = snap.edit_definition(key, DefinitionEdit::Rename("Changed".into()), Default::default()).unwrap();
        doc.apply(&patch, true).unwrap();
        std::fs::write(&source, b"external").unwrap();
        let work = Work {
            source: source.clone(), output: output.clone(),
            input: Some(Capture { opened: Some(Arc::new(std::sync::Mutex::new(opened))),
                stamp: None, edited: Some(doc.snapshot()), dirty: true, ..Default::default() }),
        };
        write(&work, &Options::default(), &ExportFolder::new(&dir).unwrap()).unwrap();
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
