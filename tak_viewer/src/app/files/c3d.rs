//! `Export to C3D…` in the File menu and in Explorer's right click, only there (user). The window
//! has the rows of Motive's C3D export in Motive's order. Files are written by `tak_core::c3d`.

use crate::app::*;
use std::sync::mpsc::{Receiver, TryRecvError};
use tak_core::c3d::{Axis, NameSyntax, Options, Report, Source, Units, MOTION_BUILDER, VISUAL_3D};
use tak_core::edit::DocumentSnapshot;

/// The open window: which files, and the choices so far.
pub(in crate::app) struct Window {
    files: Vec<PathBuf>,
    options: Options,
    /// First and last frame of the file, when one open file is exported.
    whole: Option<(i64, i64)>,
    custom_axes: bool,
}

/// Files being written on a worker.
pub(in crate::app) struct Job { count: usize, rx: Receiver<(usize, String)>, line: String }

struct Work { source: PathBuf, edited: Option<DocumentSnapshot>, output: PathBuf, replace: bool }

fn name_of(path: &Path) -> String { path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() }

impl TakViewerApp {
    pub(in crate::app) fn open_c3d_export(&mut self, files: Vec<PathBuf>) {
        let mut files: Vec<PathBuf> = files.into_iter()
            .filter(|path| !workspace::is_remote_root_key(path) && (tak_core::tak::is_take_path(path) || tak_core::takm::is_takm_path(path))).collect();
        files.dedup();
        if files.is_empty() || self.dirty_prompt.is_some() { return; }
        let mut options = self.settings.c3d_export.clone().unwrap_or_default();
        options.frames = None;
        let mut whole = None;
        if let [file] = files.as_slice() {
            // As in Motive: from the start to the end of the working range.
            if let Some(view) = self.c3d_view(file) {
                let data = view.data.as_ref().expect("c3d_view has data");
                whole = Some((data.take.start_frame, data.take.end_frame));
                options.frames = Some(view.pb.working_range());
            }
        }
        let custom_axes = options.axes != MOTION_BUILDER && options.axes != VISUAL_3D;
        self.c3d_window = Some(Window { files, options, whole, custom_axes });
    }

    /// The open view of `file`, the active one first.
    fn c3d_view(&self, file: &Path) -> Option<&View> {
        std::iter::once(self.active).chain(self.open_views()).map(|slot| &self.views[slot])
            .find(|view| view.remote.is_none() && view.data.is_some() && view.path() == Some(file))
    }

    pub(in crate::app) fn show_c3d_export(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let Some(window) = &mut self.c3d_window else { return };
        let (mut open, mut export, mut cancel) = (true, false, ctx.input(|i| i.key_pressed(Key::Escape)));
        let (locked, picture) = (self.dirty_prompt.is_some(), self.auto.is_some());
        let shown = egui::Window::new("Export to C3D").id(egui::Id::new("c3d export")).open(&mut open).fade_in(!picture)
            .collapsible(false).resizable(false).default_width(430.0)
            .default_pos(egui::pos2((area.center().x - 215.0).max(area.left()), area.top() + 42.0))
            .show(ctx, |ui| {
                if locked { ui.disable(); }
                match window.files.as_slice() {
                    [file] => ui.label(RichText::new(name_of(file)).strong()),
                    files => ui.label(RichText::new(format!("{} files", files.len())).strong()),
                };
                ui.separator();
                rows(ui, window);
                ui.separator();
                ui.horizontal(|ui| {
                    export = ui.button("Export…").clicked();
                    cancel |= ui.button("Cancel").clicked();
                });
            });
        if let (Some(shown), Some(regions)) = (shown, &mut self.shot_regions) {
            regions.record("Export to C3D", shown.response.rect);
        }
        if cancel || !open {
            self.c3d_window = None;
        } else if export {
            self.export_c3d(ctx, choose_output);
        }
    }

    /// `choose` asks where to write: a file for one take, a folder for several.
    pub(in crate::app) fn export_c3d(&mut self, ctx: &egui::Context, choose: impl FnOnce(&[PathBuf]) -> Option<PathBuf>) {
        let now = ctx.input(|i| i.time);
        if self.c3d_job.is_some() {
            self.takm_note = Some(("다른 파일을 C3D로 내보내는 중이에요. 끝난 뒤 다시 해 주세요.".into(), now));
            return;
        }
        let Some(files) = self.c3d_window.as_ref().map(|window| window.files.clone()) else { return };
        let Some(output) = choose(&files) else { return };
        let Some(window) = self.c3d_window.take() else { return };
        self.settings.c3d_export = Some(window.options.clone());
        let work: Vec<Work> = files.iter().map(|source| {
            let edited = self.c3d_view(source).and_then(|view| view.edit_document.as_ref())
                .and_then(|session| session.lock().ok().map(|document| document.snapshot())).filter(DocumentSnapshot::is_loaded);
            let several = files.len() > 1;
            let output = if several { output.join(name_of(source)).with_extension("c3d") } else { output.clone() };
            // The file window already asked about replacing. A folder keeps every file it has.
            Work { source: source.clone(), edited, output, replace: !several }
        }).collect();
        self.log_action("export_c3d", "Export to C3D", || serde_json::json!({
            "files": work.iter().map(|w| action_log::path_text(&w.source)).collect::<Vec<_>>(),
            "outputs": work.iter().map(|w| action_log::path_text(&w.output)).collect::<Vec<_>>(), "options": window.options}));
        let line = if let [one] = work.as_slice() { format!("Exporting {}…", name_of(&one.output)) } else { format!("Exporting {} C3D files…", work.len()) };
        let (tx, rx) = std::sync::mpsc::channel();
        let (wake, count, options) = (ctx.clone(), work.len(), window.options);
        std::thread::Builder::new().name("c3d-export".into()).spawn(move || {
            let mut failed = Vec::new();
            let mut last = None;
            for item in &work {
                match write(item, &options) {
                    Ok(report) => last = Some((name_of(&item.output), report)),
                    Err(why) => failed.push(format!("{}: {why}", name_of(&item.source))),
                }
            }
            let saved = work.len() - failed.len();
            let note = match (work.len(), last, failed.first()) {
                (1, Some((name, report)), _) => format!("Exported {name} · {} frames · {} markers · {} force plates", report.frames, report.markers, report.plates),
                (1, None, Some(why)) => format!("C3D로 내보내지 못했어요. {why}"),
                (_, _, None) => format!("Exported {saved} C3D files"),
                (_, _, Some(why)) => format!("Exported {saved} C3D files · {}개는 못 했어요. {why}", failed.len()),
            };
            let _ = tx.send((saved, note));
            wake.request_repaint();
        }).expect("start the export thread");
        self.c3d_job = Some(Job { count, rx, line });
    }

    pub(in crate::app) fn c3d_working(&self) -> Option<String> { self.c3d_job.as_ref().map(|job| job.line.clone()) }

    pub(in crate::app) fn poll_c3d(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.c3d_job else { return };
        let (saved, note) = match job.rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => (0, "C3D 내보내기가 중간에 멈췄어요. 다시 해 주세요.".into()),
        };
        let count = job.count;
        self.c3d_job = None;
        self.log_action("export_c3d_done", note.clone(), || serde_json::json!({"saved": saved, "files": count}));
        self.takm_note = Some((note, ctx.input(|i| i.time)));
    }
}

fn write(work: &Work, options: &Options) -> Result<Report, String> {
    let mut source = Source::read(&work.source).map_err(|e| e.to_string())?;
    if let Some(edited) = &work.edited { source.apply(edited); }
    if !work.replace && work.output.exists() { return Err(format!("{} 파일이 이미 있어서 그대로 뒀어요.", name_of(&work.output))); }
    source.save(options, &work.output, work.replace).map_err(|e| e.to_string())
}

fn choose_output(files: &[PathBuf]) -> Option<PathBuf> {
    let first = files.first()?;
    let dialog = rfd::FileDialog::new().set_title("Export to C3D");
    let dialog = match first.parent() { Some(folder) => dialog.set_directory(folder), None => dialog };
    if files.len() > 1 { return dialog.pick_folder(); }
    let name = Path::new(&name_of(first)).with_extension("c3d");
    dialog.set_file_name(name.to_string_lossy()).add_filter("C3D Format", &["c3d"]).save_file()
        .map(|path| if tak_core::c3d::command::is_c3d(&path) { path } else { PathBuf::from(format!("{}.c3d", path.display())) })
}

fn rows(ui: &mut egui::Ui, window: &mut Window) {
    let options = &mut window.options;
    egui::Grid::new("c3d options").num_columns(2).min_col_width(170.0).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("Start Frame");
        if let (Some((first, last)), Some((start, end))) = (window.whole, &mut options.frames) {
            ui.add(egui::DragValue::new(start).range(first..=last));
            ui.end_row();
            ui.label("End Frame");
            ui.add(egui::DragValue::new(end).range(first..=last));
            *end = (*end).max(*start);
        } else {
            ui.label(RichText::new("Start of file").color(theme::TEXT_DIM));
            ui.end_row();
            ui.label("End Frame");
            ui.label(RichText::new("End of file").color(theme::TEXT_DIM));
        }
        ui.end_row();
        check(ui, "Use Zero Based Frame Index", &mut options.zero_based, true);
        check(ui, "Export Unlabeled Markers", &mut options.unlabeled, true);
        check(ui, "Rename Unlabeled Markers as _000X", &mut options.rename_unlabeled, options.unlabeled);
        ui.label("Units");
        choice(ui, "c3d units", options.units.label(), |ui| {
            for units in Units::ALL { ui.selectable_value(&mut options.units, units, units.label()); }
        });
        ui.end_row();
        ui.label("Axis Convention");
        let preset = match options.axes { _ if window.custom_axes => "Custom", MOTION_BUILDER => "MotionBuilder", _ => "Visual3D / MotionMonitor" };
        choice(ui, "c3d axes", preset, |ui| {
            for (name, axes) in [("MotionBuilder", MOTION_BUILDER), ("Visual3D / MotionMonitor", VISUAL_3D)] {
                if ui.selectable_label(preset == name, name).clicked() { (options.axes, window.custom_axes) = (axes, false); }
            }
            if ui.selectable_label(preset == "Custom", "Custom").clicked() { window.custom_axes = true; }
        });
        ui.end_row();
        for (row, name) in ["X Axis", "Y Axis", "Z Axis"].into_iter().enumerate() {
            ui.label(name);
            ui.add_enabled_ui(window.custom_axes, |ui| {
                let mut axis = options.axes[row];
                choice(ui, name, axis.label(), |ui| for a in Axis::ALL { ui.selectable_value(&mut axis, a, a.label()); });
                set_axis(&mut options.axes, row, axis);
            });
            ui.end_row();
        }
        ui.label("Scale");
        ui.add(egui::DragValue::new(&mut options.scale).speed(0.01).range(0.001..=1000.0).max_decimals(4));
        ui.end_row();
        ui.label("Marker Name Syntax");
        choice(ui, "c3d names", options.names.label(), |ui| {
            for names in NameSyntax::ALL { ui.selectable_value(&mut options.names, names, names.label()); }
        });
        ui.end_row();
    });
}

/// Each file axis is used once: the row that had it takes what this row gives up.
fn set_axis(axes: &mut [Axis; 3], row: usize, axis: Axis) {
    if let Some(other) = (0..3).find(|&other| other != row && axes[other].from == axis.from) { axes[other] = axes[row]; }
    axes[row] = axis;
}

fn check(ui: &mut egui::Ui, name: &str, value: &mut bool, enabled: bool) {
    ui.label(name);
    ui.add_enabled(enabled, egui::Checkbox::new(value, if *value { "On" } else { "Off" }));
    ui.end_row();
}

fn choice(ui: &mut egui::Ui, id: &str, shown: &str, rows: impl FnOnce(&mut egui::Ui)) {
    egui::ComboBox::from_id_salt(id).width(210.0).selected_text(shown).show_ui(ui, rows);
}
