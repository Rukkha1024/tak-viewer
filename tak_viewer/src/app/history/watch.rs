//! Separate process. Only the editor receives input. No eframe storage or instance registration.
use crate::app::*;
use crate::model::action_source::ActionSource;
use std::sync::mpsc::{channel, Receiver};
use timeline::Film as Timeline;
mod timeline;
mod restore;
mod picture;
mod actions;
mod strip;
mod saves;
use crate::{ui::replay,model::action_studio::Studio};
#[cfg(test)]
mod proof;

pub(in crate::app) fn launch(path: &Path, id: Option<String>) {
    let path = path.to_owned();
    std::thread::spawn(move || {
        let result = std::env::current_exe().and_then(|exe|
            std::process::Command::new(exe).arg("--watch-actions").arg(path)
                .args(id.into_iter().flat_map(|id| ["--recording".to_owned(), format!("id={id}")])).spawn());
        match result {
            Ok(mut child) => { let _ = child.wait(); }
            Err(_) => { rfd::MessageDialog::new().set_description("녹화 창을 열 수 없어요. 뷰어를 다시 시작해 주세요.").show(); }
        }
    });
}

#[derive(Default)]
pub(in crate::app) struct Recordings {
    pub(in crate::app) resolved: Option<PathBuf>,
    pub(in crate::app) previous: Option<PathBuf>,
    source: Option<ActionSource>,
    pending: Option<Receiver<Vec<(PathBuf, String, Option<String>)>>>,
    rows: Vec<(PathBuf, String, Option<String>)>,
    visible: bool,
}

fn start_time(ms: u64) -> String {
    if ms == 0 || ms >= 253402300800000 { return String::new(); }
    let ([y,m,d,h,min,_],offset) = crate::pictures::capture::local_clock_at((ms / 1000) as i64);
    if offset.is_none() { return String::new(); }
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02} · ")
}

fn recording_file(path: PathBuf) -> Option<PathBuf> {
    if remote_ui::is_remote_key(&path) { return None; }
    if tak_core::takm::is_takm_path(&path) { return Some(path); }
    (tak_core::tak::is_take_path(&path) || tak_core::c3d::command::is_c3d(&path))
        .then(|| tak_core::takm::path_for(&path, None))
}

fn clock(ms: u64) -> String { format!("{:02}:{:02}.{:01}", ms / 60000, ms / 1000 % 60, ms / 100 % 10) }

impl Recordings {
    pub(in crate::app) fn matches(&self, owner: &Path, path: &Path) -> bool {
        action_log_writer::same_take(owner, self.resolved.as_deref(), path)
    }

    pub(in crate::app) fn open(&mut self, ctx: &egui::Context, source: ActionSource, file: Option<PathBuf>) {
        let previous = self.previous.clone().filter(|p| !file.as_ref().is_some_and(|f| self.matches(p, f)));
        self.rows.clear();
        self.source = Some(source);
        self.visible = true;
        let (tx, rx) = channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut paths: Vec<_> = action_log_writer::recordings_dir().and_then(|p| p.read_dir().ok())
                .into_iter().flatten().flatten().map(|e| e.path()).collect();
            paths.sort_unstable_by(|a,b| b.cmp(a));
            let mut rows = Vec::new();
            for file in file.and_then(recording_file).into_iter().chain(previous.iter().cloned()) {
                let suffix = if previous.as_ref() == Some(&file) {
                    format!(" · {}", file.file_name().unwrap_or_default().to_string_lossy())
                } else { String::new() };
                if let Ok(list) = tak_core::takm::actions::list(&file) {
                    for (i, r) in list.into_iter().enumerate() {
                        let cut = if r.complete { "" } else { " · 끝이 잘렸어요" };
                        rows.push((file.clone(), format!("Recording {} · {}{}{cut}{suffix}", i + 1, start_time(r.start_ms), clock(r.elapsed_ms)), Some(r.id)));
                    }
                }
            }
            rows.extend(paths.into_iter().filter_map(|dir| {
                let cut = if dir.join("incomplete").exists() { " · 끝이 잘렸어요" } else { "" };
                let path = dir.join("actions.jsonl");
                let duration = timeline::length(&path)?;
                let name = format!("{}   ·   {}", dir.file_name()?.to_string_lossy(), clock(duration));
                Some((path, name + cut, None))
            }));
            let _ = tx.send(rows);
            ctx.request_repaint();
        });
    }

    pub(in crate::app) fn show(&mut self, ctx: &egui::Context) {
        if !self.visible { return; }
        if let Some(rows) = self.pending.as_ref().and_then(|r| r.try_recv().ok()) {
            if let Some(source) = self.source.take() {
                crate::ui::action_queue::ui_action_from(ctx, source, "menu", "Watch a recording", ||
                    serde_json::json!({"menu":"View", "recordings":rows.len()}));
            }
            self.rows = rows;
            self.pending = None;
        }
        let mut picked = None;
        let mut selected = None;
        egui::Window::new("Watch a recording").default_width(420.).open(&mut self.visible).show(ctx, |ui| {
            if ui.button("Choose a log…").clicked() {
                picked = rfd::FileDialog::new().add_filter("Recording", &["jsonl"]).pick_file();
            }
            if self.pending.is_some() { ui.spinner(); }
            else if !self.rows.iter().any(|r| r.2.is_some()) {
                ui.label("여기에 녹화가 없어요. 녹화한 .takm 파일을 열고\nView → Watch a recording…을 다시 눌러 주세요.");
            }
            egui::ScrollArea::vertical().max_height(420.).show(ui, |ui| {
                for (path, name, id) in &self.rows {
                    if ui.button(name).clicked() { picked = Some(path.clone()); selected = id.clone(); }
                }
            });
        });
        if let Some(path) = picked { launch(&path, selected); self.visible = false; }
    }
}

pub(crate) fn window(path: PathBuf, choice: Option<String>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        persist_window: false,
        persistence_path: Some(PathBuf::new()),
        viewport: egui::ViewportBuilder::default().with_inner_size([1400., 910.]),
        ..Default::default()
    };
    eframe::run_native("TAK Viewer · Recording", options, Box::new(move |cc| {
        theme::install_fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx);
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Recording::load_choice(&path, None, choice.as_deref()));
            ctx.request_repaint();
        });
        #[cfg(windows)]
        if cc.gl.is_some() { crate::anatomy::device_started(); }
        Ok(Box::new(Window { rx, result: None, picture: None }))
    }))
}

struct Window {
    picture: Option<picture::Picture>,
    rx: Receiver<Result<Recording, String>>,
    result: Option<Result<Player, String>>,
}

struct Recording {
    revision: u64,
    path: PathBuf,
    studio: Studio,
    storage: String,
    writable: bool,
    id: Option<String>,
    edits: edit::watch::Pictures,
    timeline: Timeline,
    files: BTreeMap<String, PathBuf>,
    stamps: Stamps,
    warning: String,
}

/// Size and time of each take when the log was read.
type Stamps = BTreeMap<PathBuf, (u64, Option<std::time::SystemTime>)>;

impl Recording {
    #[cfg(test)]
    fn load(path: &Path, replacement: Option<PathBuf>) -> Result<Self, String> {
        Self::load_choice(path, replacement, None)
    }

    fn load_choice(path: &Path, replacement: Option<PathBuf>, choice: Option<&str>) -> Result<Self, String> {
        let embedded = tak_core::takm::is_takm_path(path);
        let (reader,id) = crate::storage::recordings::open(path, choice)
            .map_err(|_| "녹화를 열 수 없어요. 파일과 녹화 번호를 확인해 주세요.")?;
        let mut timeline = Timeline::load(reader)?;
        let mut warning = String::new();
        let mut files = BTreeMap::new();
        let mut stamps = Stamps::new();
        let mut replacement = replacement;
        let mut missing_files = std::collections::BTreeSet::new();
        let mut changed = std::collections::HashSet::new();
        if embedded {
            files.insert("this file".into(), path.to_owned());
            let take = tak_core::tak::read_take(path).map_err(|_| "촬영 파일을 읽을 수 없어요. 다른 복사본을 열어 주세요.")?;
            let expected = timeline.rows.first().and_then(|(_,r)| r["details"]["marker_digest"].as_str());
            if expected != Some(crate::model::action_replay::take_digest(&take).as_str()) {
                changed.insert("this file".to_owned());
                warning = "마커가 바뀌어 현재 모습만 보여요. 녹화 당시 파일을 열어 주세요.".into();
            }
        }
        let views = timeline.rows.iter().flat_map(|(_,r)| {
            let d = &r["details"];
            d.get("state").unwrap_or(d)["views"].as_array().into_iter().flatten()
        });
        for file in views.flat_map(|v| std::iter::once(&v["file"]).chain(v["overlays"].as_array().into_iter().flatten())) {
            let Some(name) = file["path"].as_str() else { continue };
            if embedded || files.contains_key(name) || missing_files.contains(name) { continue; }
            let mut take = replacement.take().unwrap_or_else(|| PathBuf::from(name));
            if !take.is_file() {
                let Some(chosen) = rfd::FileDialog::new().set_title(format!("파일을 찾지 못했어요. 이 촬영 파일을 골라 주세요. {name}"))
                    .add_filter("Take", &["tak","takm","c3d"]).pick_file() else {
                    missing_files.insert(name.to_owned());
                    continue;
                };
                take = chosen;
            }
            let meta = take.metadata().map_err(|_| "파일을 읽을 수 없어요. 파일 위치를 확인해 주세요.")?;
            if file["size"] != meta.len() || file["modified"] != serde_json::json!(meta.modified().ok())
                || file["unsaved"] == true {
                changed.insert(name.to_owned());
                warning = FILE_CHANGED.into();
            }
            stamps.insert(take.clone(), (meta.len(), meta.modified().ok()));
            files.insert(name.to_owned(), take);
        }
        let edits = restore::pictures(&mut timeline, &files, &changed, &mut warning);
        // Restore removes this internal suffix for edits it could verify.
        for cue in &mut timeline.cues {
            if let Some(text) = cue.text.strip_suffix(" · Edit not shown") {
                cue.text = format!("{text} · 편집을 표시할 수 없어요.");
            }
        }
        if !missing_files.is_empty() { warning.push_str(" 빈 화면은 녹화를 다시 열고 촬영 파일을 골라 주세요."); }
        if timeline.incomplete_edits > 0 {
            warning.push_str(&format!(" 편집 기록 {}건이 끊겨서 건너뛰었어요.", timeline.incomplete_edits));
        }
        if timeline.cut { warning = format!("녹화 끝이 잘렸어요. 남은 부분만 볼 수 있어요. {warning}").trim_end().to_owned(); }
        let mut studio = actions::build(&mut timeline,&files,&edits);
        let mut revision = 0;
        let (storage,writable) = match id.as_deref() {
            Some(key) => saves::load_edits(path,key,&mut studio,&mut revision),
            None => (NOT_KEPT.into(),true),
        };
        Ok(Self { path:path.to_owned(),studio,storage,writable,revision,id,timeline, files, stamps, warning, edits })
    }
}

#[cfg(test)]
pub(in crate::app) fn check_embedded_load(path: &Path) -> (u64, String) {
    let recording = Recording::load(path, None).unwrap();
    assert_eq!(recording.files.get("this file").map(PathBuf::as_path), Some(path));
    let ctx = egui::Context::default();
    let mut player = Player::new(&ctx, recording);
    let start = std::time::Instant::now();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 830.));
    for ms in [0, player.film.duration / 2, player.film.duration] {
        player.playing = false;
        player.at = ms as f64;
        loop {
            let _ = ctx.run(crate::headless::frame_input(rect, start, vec![]), |c| player.draw(c));
            if player.app.view().data.is_some() && !player.app.view().busy() { break; }
            assert!(start.elapsed().as_secs() < 30, "no markers in player");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    (player.film.duration, player.warning)
}

const FILE_CHANGED: &str = "화면이 다를 수 있어요. 녹화 당시 파일을 열어 주세요.";
const NOT_KEPT:&str = "이전 녹화는 편집을 저장할 수 없어요. 새로 녹화해 주세요.";

fn restore_block(studio:&mut Studio, bytes:&[u8]) -> (String,bool) {
    match studio.decode(bytes) {
        Ok(()) => (String::new(),true),
        Err(e) => (e.into(),e != Studio::NEWER),
    }
}


struct Player {
    path: PathBuf,
    studio: Studio,
    editor: replay::Editor,
    strip: strip::Strip,
    storage: String,
    writable: bool,
    id: Option<String>,
    writer: Option<saves::Writer>,
    dirty: Option<f64>,
    files: BTreeMap<String, PathBuf>,
    stamps: Stamps,
    opened: [Option<PathBuf>; MAX_VIEWS],
    edits: edit::watch::Pictures,
    app: TakViewerApp,
    film: Timeline,
    warning: String,
    at: f64,
    playing: bool,
    last: Option<f64>,
    layout: serde_json::Value,
    missing: Vec<&'static str>,
    other_files: Vec<String>,
}

impl eframe::App for Window {
    fn persist_egui_memory(&self) -> bool { false }
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        raw.dropped_files.clear();
        raw.hovered_files.clear();
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if let Some(Ok(p)) = &mut self.result { p.finish(); }
        if let Some(mut p) = self.picture.take() { p.destroy(); }
    }
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.result.is_none() {
            if let Ok(r) = self.rx.try_recv() {
                self.result = Some(r.and_then(|r| {
                    let gl=frame.gl().cloned().ok_or("화면을 그릴 수 없어요. 그래픽 드라이버를 업데이트해 주세요.")?;
                    let p=picture::Picture::new(ctx,gl,|t| frame.register_native_glow_texture(t))
                        .map_err(|_| "화면을 만들 수 없어요. 뷰어를 다시 시작해 주세요.")?;
                    let player=Player::new(&p.ctx,r);
                    self.picture=Some(p);
                    Ok(player)
                }));
            }
        }
        match &mut self.result {
            Some(Ok(player)) => {
                player.close_input(ctx);
                player.present(ctx,self.picture.as_mut());
            }
            other => { egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(Err(e)) = other { ui.label(e.as_str()); } else { ui.spinner(); }
            }); }
        }
    }
}

impl Player {
    fn new(ctx: &egui::Context, recording: Recording) -> Self {
        let mut app = TakViewerApp::build(ctx, None, Vec::new(), None, None);
        app.workspace.restore(Vec::new(), Default::default());
        app.window.settings_read_only = true;
        app.no_persist = true;
        app.anatomy.replay = true;
        let writer = recording.id.as_ref().filter(|_| recording.writable)
            .map(|id| saves::Writer::new(recording.path.clone(),id.clone(),recording.revision));
        Self { path:recording.path, studio:recording.studio, storage:recording.storage,writable:recording.writable,
            id:recording.id,writer,dirty:None,editor:Default::default(),strip:Default::default(),
            app, files: recording.files, stamps: recording.stamps, opened: Default::default(),
            edits: recording.edits, film: recording.timeline, warning: recording.warning, at: 0., playing: true,
            last: None, layout: Default::default(), missing: Vec::new(), other_files: Vec::new() }
    }

    #[cfg(test)]
    fn draw(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("proof").exact_height(102.).show(ctx, |_| {});
        self.scene(ctx,self.app.views.iter().all(|v| !v.busy()));
    }

    fn save(&mut self) {
        if self.dirty.take().is_some() {
            if let Some(writer) = &mut self.writer {
                self.storage = writer.queue(&self.studio);
            }
        }
    }

    fn close_input(&mut self, ctx: &egui::Context) {
        let (button, key) = ctx.input(|i| (i.viewport().close_requested(),
            (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(egui::Key::W)));
        if !button && !key { return; }
        if self.hold_failed_close() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else if key { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
    }

    fn hold_failed_close(&mut self) -> bool {
        if !self.writer.as_ref().is_some_and(|w| w.attempted || self.dirty.is_some()) { return false; }
        self.finish();
        if self.storage.is_empty() { return false; }
        self.writable = false;
        true
    }

    fn finish(&mut self) {
        self.save();
        if let Some(writer) = self.writer.take() { writer.finish(&mut self.storage); }
    }

    fn present(&mut self, ctx:&egui::Context, mut picture:Option<&mut picture::Picture>) {
        let now = ctx.input(|i| i.time);
        let ready = self.app.views.iter().all(|v| !v.busy());
        if self.playing && ready {
            self.at = self.studio.advance(self.at, (now-self.last.unwrap_or(now))*1000.,1.);
            if self.studio.output_at(self.at)>=self.studio.output_len() { self.playing=false; }
        }
        self.last=ready.then_some(now);
        if self.playing { ctx.request_repaint_after(Duration::from_millis(16)); }
        let mut image=None;
        if let Some(ref mut p)=picture {
            p.editor=true;
            p.overview=self.editor.needs_pad(&self.studio);
            let state=self.film.seek(self.at as u64);
            p.view(&state["inner"],0.);
            let mut view=self.studio.zoom_at(self.at);
            for i in 0..2 { view.centre[i] *= p.size()[i] / self.studio.size()[i].max(1.); }
            let anatomy=self.app.settings.scene.anatomy || state["panels"]["scene"]["anatomy"]==true;
            match p.paint(ctx,view,anatomy,|c| self.scene(c,ready)) {
                Err(_)=>self.warning="화면을 그릴 수 없어요. 창을 줄여 주세요.".into(),
                Ok(())=>image=Some(replay::Picture{id:p.id(),size:p.size(),pad:p.pad}),
            }
        }
        let before=self.at;
        self.edit_frame(ctx,image,now);
        if let Some(p)=picture { self.reset_after_seek(before,&p.ctx); }
        if !self.playing && ready && !ctx.input(|i| i.pointer.any_down() || !i.events.is_empty()) {
            let mut strip=std::mem::take(&mut self.strip);
            strip.idle(ctx,self);
            self.strip=strip;
        }
    }

    fn reset_after_seek(&self, before:f64, ctx:&egui::Context) {
        if self.at < before {
            ctx.memory_mut(|m| {
                let options=std::mem::take(&mut m.options);
                *m=Default::default();
                m.options=options;
            });
        }
    }
    fn fitted_pointer(&mut self, ms:u64, estimated:bool) -> Option<replay::Pointer> {
        if !self.studio.kept(ms as f64) { return None; }
        let mut pointer=if estimated && self.app.view().data.is_none() { None } else { self.film.overlay(ms) };
        if let Some(p)=&mut pointer {
            if p.click.is_some_and(|(_,age)|!self.studio.kept(ms as f64-age)) {
                p.click=None;
                p.pressed=false;
            }
            // Window points of this moment, on the editor's fixed size.
            let inner=&self.film.seek(ms)["inner"];
            let size=self.studio.size();
            let fit=|p:&mut [f64;2]| for i in 0..2 {
                if let Some(n)=inner[i+2].as_f64().filter(|n|*n>0.) { p[i]*=size[i]/n; }
            };
            fit(&mut p.at);
            if let Some((at,_))=&mut p.click { fit(at); }
        }
        pointer
    }

    fn edit_frame(&mut self,ctx:&egui::Context,image:Option<replay::Picture>,now:f64) {
        use replay::Request;
        let ms=self.at as u64;
        let mut parts=Vec::new();
        if let Some(writer) = &mut self.writer { writer.poll(ctx,&mut self.storage); }
        let storage = self.studio.edited() || self.storage!=NOT_KEPT;
        if storage && self.storage!="Saving edits…" { parts.push(self.storage.clone()); }
        if !self.film.known { parts.push("녹화가 끊겼어요. 다음 장면으로 이동해 주세요.".into()); }
        let warning = self.warning
            .replace("Reopened file. Unsaved marker edits may differ.", "\n저장하기 전의 마커와 조금 다르게 보일 수 있어요.")
            .replace("Markers not shown: ", "\n보이지 않는 마커: ")
            .replace("Unverified marker edits: ", "\n확인되지 않은 마커 편집: ")
            .replace("Missing recording rows. Marker edits not shown from the first gap.", "\n녹화가 끊긴 뒤의 마커 편집은 보이지 않아요.")
            .replace(" 편집 기록 ", "\n편집 기록 ")
            .replace("남은 부분만 볼 수 있어요. ", "남은 부분만 볼 수 있어요.\n");
        let mut warnings: Vec<_> = warning.lines().map(str::trim).filter(|s|!s.is_empty()).collect();
        warnings.sort_by_key(|s| !(s.starts_with("녹화 끝") || s.starts_with("편집 기록") || s.starts_with("녹화가 끊긴")));
        parts.extend(warnings.into_iter().map(str::to_owned));
        if self.film.first_edit.is_some_and(|t| t<=ms) && self.warning.is_empty() {
            parts.push("마커 편집을 표시할 수 없어요.".into());
        }
        if storage && self.storage=="Saving edits…" { parts.push(self.storage.clone()); }
        if !self.missing.is_empty() { parts.push(format!("화면에서 빠진 항목: {}",self.missing.iter().map(|name| match *name {
            "device filter" => "장치 필터",
            "EMG assignment" => "녹화된 근전도 연결",
            "separate panels" => "분리한 창",
            "open window or menu" => "열린 창이나 메뉴",
            "folder contents" => "폴더 내용",
            "inactive tab editors" => "다른 탭",
            "the other takes" => "다른 촬영 파일",
            "graph cells of other takes" => "다른 촬영 파일의 그래프",
            other => other,
        }).collect::<Vec<_>>().join(", "))); }
        if !self.other_files.is_empty() { parts.push(format!("화면에서 빠진 파일 · {}", self.other_files.join(", "))); }
        parts.retain(|s| !s.is_empty());
        self.editor.notice=parts.join("\n");
        let estimated=self.film.pointer_at(ms).estimated;
        let pointer=self.fitted_pointer(ms, estimated);
        let frame=replay::Frame{studio:&self.studio,time:self.at,playing:self.playing,picture:image,
            film:&self.strip.ids,pointer,estimated};
        let requests=egui::CentralPanel::default().frame(egui::Frame::none())
            .show(ctx,|ui|self.editor.show(ui,frame)).inner;
        for request in requests {
            match request {
                Request::Play(on)=>{self.playing=on; self.last=None;}
                Request::Seek(t)=>{self.at=t; self.last=None;}
                r=>if self.studio.changed_by(|s|r.apply(s)) && self.writable {
                    self.dirty=Some(now);
                }
            }
            self.at=self.studio.recorded_at(self.studio.output_at(self.at));
            ctx.request_repaint();
        }
        if let Some(t)=self.dirty {
            if now-t>=1. && !ctx.input(|i|i.pointer.any_down()) { self.save(); }
            else { ctx.request_repaint_after(Duration::from_millis(100)); }
        }
    }

    fn scene(&mut self,ctx:&egui::Context,ready:bool) {
        let state = self.film.seek(self.at as u64);
        if ready && state.is_object() {
            for (k, v) in state["views"].as_array().into_iter().flatten().take(MAX_VIEWS).enumerate() {
                let target = v["file"]["path"].as_str().and_then(|name| self.files.get(name));
                if target != self.opened[k].as_ref() {
                    self.opened[k] = target.cloned();
                    self.last = None;
                    self.layout = Default::default();
                    drop_later(self.app.views[k].clear());
                    if let Some(path) = target { self.app.open_in(ctx, k, path.clone()); }
                } else if self.app.views[k].data.is_some() {
                    for j in 0..views::OVERLAY_LIMIT {
                        let overlay = v["overlays"][j]["path"].as_str().and_then(|name| self.files.get(name));
                        if overlay.map(PathBuf::as_path) != self.app.views[k].overlay_path_at(j) {
                            if let Some(path) = overlay { self.app.start_overlay_at(ctx, k, j, path.clone(), true); }
                            else { self.app.overlay_off_at(k, j); }
                        }
                    }
                }
            }
            // Saved by another window since the log was read. The reader already holds the stamp.
            for view in &self.app.views {
                let Some(seen) = view.path().and_then(|p| self.stamps.get(p)) else { continue };
                let read = view.source_stamp.as_ref().and_then(|s| s.try_lock().ok()?.clone());
                if self.warning.is_empty() && read.is_some_and(|s| (s.1, s.2) != *seen) {
                    self.warning = FILE_CHANGED.into();
                }
            }
            restore::apply(ctx, &mut self.app, state, &mut self.layout, &self.edits, self.at as u64);
        }
        self.missing = restore::missing(state);
        if ready && self.app.settings.scene.anatomy_display.emg_colors && self.app.settings.emg_bindings.0.is_empty() {
            self.missing.push("EMG assignment");
        }
        self.other_files.clear();
        for view in state["views"].as_array().into_iter().flatten() {
            for file in std::iter::once(&view["file"]).chain(view["overlays"].as_array().into_iter().flatten()) {
                if let Some(name) = file["basename"].as_str() {
                    if file["path"].is_null() && !self.other_files.iter().any(|s|s==name) {
                        self.other_files.push(name.to_owned());
                    }
                }
            }
        }
        self.app.frame(ctx);
    }

}
