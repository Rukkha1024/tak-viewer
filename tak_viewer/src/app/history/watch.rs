//! Separate process. Only the editor receives input. No eframe storage or instance registration.
use crate::app::*;
use std::sync::mpsc::{channel, Receiver};
use timeline::Film as Timeline;
mod timeline;
mod restore;
mod picture;
mod actions;
mod saves;
pub(crate) mod batch;
pub(in crate::app) mod catalog;
pub(in crate::app) mod delete;
pub(in crate::app) mod bar;
use crate::{ui::replay,model::action_studio::{Snapshot, Studio}};
#[cfg(test)]
mod proof;
#[cfg(test)]
use crate::model::action_source::ActionSource;

#[cfg_attr(test, allow(dead_code))]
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

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub(in crate::app) struct RecordingInfo {
    pub number: usize,
    pub id: String,
    pub start_ms: u64,
    /// Local time as digits, 202601020304. 0 when unknown.
    #[serde(skip)]
    pub start: u64,
    pub elapsed_ms: u64,
    pub complete: bool,
}

#[derive(Default)]
pub(in crate::app) struct Recordings {
    pub(in crate::app) catalog: catalog::Catalog,
    /// Set in the replay window: what the recorded screen showed. Nothing is read there.
    pub(in crate::app) replay: Option<bar::Shown>,
    pub(in crate::app) resolved: Option<PathBuf>,
    pub(in crate::app) previous: Option<bar::Previous>,
    pub(in crate::app) saved: Option<bar::Saved>,
    /// Saved, but its whole row is not read yet. The count, `Watch` and the note come together then.
    pub(in crate::app) settling: Option<String>,
    /// Save As name that ended a recording, until its writer is done.
    pub(in crate::app) moved_to: Option<PathBuf>,
    pub(in crate::app) list: bar::List,
    pub(in crate::app) deleting: std::collections::VecDeque<delete::Task>,
    pub(in crate::app) held: delete::Held,
    #[cfg(test)]
    played: Vec<(PathBuf, Option<String>)>,
}

fn start_stamp(ms: u64) -> u64 {
    if ms == 0 || ms >= 253402300800000 { return 0; }
    let ([y,m,d,h,min,_],offset) = crate::pictures::capture::local_clock_at((ms / 1000) as i64);
    if offset.is_none() { return 0; }
    (((y * 100 + m) * 100 + d) * 100 + h) as u64 * 100 + min as u64
}

fn stamp_text(t: u64) -> String {
    if t == 0 { return String::new(); }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", t / 100_000_000, t / 1_000_000 % 100, t / 10_000 % 100, t / 100 % 100, t % 100)
}

fn start_time(ms: u64) -> String { stamp_text(start_stamp(ms)) }

fn recording_file(path: PathBuf) -> Option<PathBuf> {
    if remote_ui::is_remote_key(&path) { return None; }
    if tak_core::takm::is_takm_path(&path) { return Some(path); }
    (tak_core::tak::is_take_path(&path) || tak_core::c3d::command::is_c3d(&path))
        .then(|| tak_core::takm::path_for(&path, None))
}

impl Recordings {
    pub(in crate::app) fn matches(&self, owner: &Path, path: &Path) -> bool {
        action_log_writer::same_take(owner, self.resolved.as_deref(), path)
    }
}

pub(crate) fn window(path: PathBuf, choice: Option<String>, links: BTreeMap<String, PathBuf>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        persist_window: false,
        persistence_path: Some(PathBuf::new()),
        viewport: egui::ViewportBuilder::default().with_inner_size([1440., 900.]).with_min_inner_size([1120., 700.]),
        ..Default::default()
    };
    eframe::run_native("TAK Viewer · Recording", options, Box::new(move |cc| {
        theme::install_fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx);
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Recording::open(&path, None, choice.as_deref(), links, true));
            ctx.request_repaint();
        });
        #[cfg(windows)]
        if let Some(gl) = &cc.gl { crate::anatomy::device_started(&cc.egui_ctx, gl); }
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
    token: Option<String>,
    path: PathBuf,
    studio: Studio,
    storage: String,
    writable: bool,
    id: Option<String>,
    in_use: Option<tak_core::takm::actions::InUse>,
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

    #[cfg(test)]
    fn load_choice(path: &Path, replacement: Option<PathBuf>, choice: Option<&str>) -> Result<Self, String> {
        Self::open(path, replacement, choice, BTreeMap::new(), true)
    }

    fn open(path: &Path, replacement: Option<PathBuf>, choice: Option<&str>,
            mut links: BTreeMap<String, PathBuf>, interactive: bool) -> Result<Self, String> {
        let embedded = tak_core::takm::is_takm_path(path);
        use crate::storage::recordings;
        let mut token = None;
        let mut revision = 0;
        let mut captured = None;
        let missing = "녹화를 열 수 없어요. 파일과 녹화 번호를 확인해 주세요.";
        let (reader,id) = if embedded {
            let id = recordings::select(path, choice).map_err(|e| {
                if interactive { return missing.to_owned(); }
                if !path.is_file() { return format!("{} 경로를 확인해 주세요. {e}", path.display()); }
                format!("{e} 녹화가 없으면 복사본을 --only로 열고 --send PID --start-recording 후 --send PID --stop-recording으로 마쳐 주세요.")
            })?;
            let (reader, n, block, guard) = tak_core::takm::actions::command_reader(path, &id, 1)
                .map_err(|e| if interactive { missing.to_owned() } else { e.to_string() })?;
            token = Some(guard);
            revision = n;
            captured = Some(block);
            (Box::new(reader) as Box<dyn std::io::Read>, Some(id))
        } else { recordings::open(path, choice).map_err(|_| missing)? };
        let in_use = id.as_deref().and_then(|id| tak_core::takm::actions::playing(path, id));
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
            let linked = links.remove(name);
            let explicit = linked.is_some();
            let mut take = linked.or_else(|| replacement.take()).unwrap_or_else(|| PathBuf::from(name));
            if !take.is_file() {
                if explicit { return Err(format!("연결할 파일을 찾지 못했어요. {}", take.display())); }
                if !interactive {
                    missing_files.insert(name.to_owned());
                    continue;
                }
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
        if let Some(name) = links.keys().next() { return Err(format!("녹화에 없는 경로예요. {name}")); }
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
        let (storage,writable) = match captured {
            Some(block) => saves::load_edits(&mut studio, block, path),
            None => (NOT_KEPT.into(),true),
        };
        Ok(Self { in_use,path:path.to_owned(),studio,storage,writable,revision,token,id,timeline, files, stamps, warning, edits })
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
    /// Nobody removes the recording while this window shows it.
    _in_use: Option<tak_core::takm::actions::InUse>,
    studio: Studio,
    editor: replay::Editor,
    storage: String,
    writable: bool,
    writer: Option<saves::Writer>,
    /// Time of the last change that is not in the file yet.
    dirty: Option<f64>,
    /// What the file holds or is about to hold. None after a failed save.
    saved: Option<Snapshot>,
    /// Ctrl+W in this frame.
    leave: bool,
    /// The frame before asked for the close and everything was saved. This one is the last, without input.
    leaving: bool,
    files: BTreeMap<String, PathBuf>,
    stamps: Stamps,
    opened: [Option<PathBuf>; MAX_VIEWS],
    edits: edit::watch::Pictures,
    app: TakViewerApp,
    film: Timeline,
    warning: String,
    at: f64,
    playing: bool,
    /// Speed while playing. Negative = backwards.
    rate: f64,
    last: Option<f64>,
    layout: serde_json::Value,
    missing: Vec<&'static str>,
    other_files: Vec<String>,
}

impl eframe::App for Window {
    fn persist_egui_memory(&self) -> bool { false }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        raw.dropped_files.clear();
        raw.hovered_files.clear();
        crate::app::input::scene_modes::cancel_lost_drag(ctx, raw, true);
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
                player.present(ctx,self.picture.as_mut());
                player.close_input(ctx);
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
        app.action_log.recordings.replay = Some(Default::default());
        let writer = recording.id.as_ref().zip(recording.token).filter(|_| recording.writable)
            .map(|(id, token)| saves::Writer::new(recording.path.clone(), id.clone(), recording.revision, token));
        let saved = Some(recording.studio.snapshot());
        Self { _in_use:recording.in_use, saved, leave: false, leaving: false, studio:recording.studio, storage:recording.storage,writable:recording.writable,
            writer,dirty:None,editor:Default::default(),
            app, files: recording.files, stamps: recording.stamps, opened: Default::default(),
            edits: recording.edits, film: recording.timeline, warning: recording.warning, at: 0., playing: true, rate: 1.,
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
                let now = self.studio.snapshot();
                self.saved = Some(now.clone());
                self.storage = writer.queue(now);
            }
        }
    }

    /// After the edits of this frame.
    fn close_input(&mut self, ctx: &egui::Context) {
        let button = ctx.input(|i| i.viewport().close_requested());
        let key = std::mem::take(&mut self.leave);
        if (std::mem::take(&mut self.leaving) && button) || !(button || key) { return; }
        if self.hold_failed_close() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else if key && !button {
            self.leaving = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn hold_failed_close(&mut self) -> bool {
        if !self.writer.as_ref().is_some_and(|w| w.attempted || self.dirty.is_some()) { return false; }
        self.save();
        let now = self.studio.snapshot();
        let hold = self.writer.as_mut().and_then(|w| w.keep_open(now, &mut self.storage));
        if let Some(hold) = hold { return hold; }
        if self.storage.is_empty() { return false; }
        if let Some(writer) = self.writer.take() { writer.finish(&mut self.storage); }
        self.writable = false;
        true
    }

    fn finish(&mut self) {
        self.save();
        if let Some(writer) = self.writer.take() { writer.finish(&mut self.storage); }
    }

    fn present(&mut self, ctx:&egui::Context, mut picture:Option<&mut picture::Picture>) {
        let now = ctx.input(|i| i.time);
        if self.leaving { ctx.input_mut(|i| i.events.clear()); }
        let ready = self.app.views.iter().all(|v| !v.busy());
        if self.playing && ready {
            self.at = self.studio.advance(self.at, (now-self.last.unwrap_or(now))*1000.,self.rate);
            let at = self.studio.output_at(self.at);
            if if self.rate<0. { at<=0. } else { at>=self.studio.output_len() } { self.playing=false; }
        }
        self.last=ready.then_some(now);
        if self.playing { ctx.request_repaint_after(Duration::from_millis(16)); }
        let mut image=None;
        if let Some(ref mut p)=picture {
            let inner=self.film.seek(self.shown() as u64)["inner"].clone();
            match p.paint(&inner,|c| self.scene(c,ready)) {
                Err(_)=>self.warning="화면을 그릴 수 없어요. 창을 줄여 주세요.".into(),
                Ok(())=>image=Some(replay::Picture{id:p.id(),size:p.size()}),
            }
        }
        let before=self.at;
        self.edit_frame(ctx,image,now);
        if let Some(p)=picture { self.reset_after_seek(before,&p.ctx); }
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
    /// Recorded time of the picture. The end shows the last moment that is left.
    fn shown(&self) -> f64 { self.studio.shown_at(self.at) }
    fn fitted_pointer(&mut self, at:f64, estimated:bool) -> Option<replay::Pointer> {
        if !self.studio.kept(at) { return None; }
        let ms=at as u64;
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
        let ms=self.shown() as u64;
        let mut parts=Vec::new();
        if let Some(writer) = &mut self.writer { writer.poll(ctx,&mut self.storage); }
        let storage = self.studio.edited() || self.storage!=NOT_KEPT;
        // A refused or failed save of this window, not a note about the file.
        self.editor.failed = !["", "Saving edits…", NOT_KEPT, saves::LOCKED, Studio::NEWER].contains(&self.storage.as_str())
            && self.writer.as_ref().map_or(!self.writable, |w| w.attempted);
        if self.editor.failed { self.saved=None; }
        if storage && self.storage!="Saving edits…" {
            parts.push(if self.editor.failed { format!("Save failed. {}", self.storage.trim_start_matches("편집 저장 실패. ")) }
                else { self.storage.clone() });
        }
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
            "other file names" => "다른 파일의 이름",
            "inactive tab editors" => "다른 탭",
            "the other takes" => "다른 촬영 파일",
            "graph cells of other takes" => "다른 촬영 파일의 그래프",
            other => other,
        }).collect::<Vec<_>>().join(", "))); }
        if !self.other_files.is_empty() { parts.push(format!("화면에서 빠진 파일 · {}", self.other_files.join(", "))); }
        parts.retain(|s| !s.is_empty());
        self.editor.notice=parts.join("\n");
        let estimated=self.film.pointer_at(ms).estimated;
        let pointer=self.fitted_pointer(self.shown(), estimated);
        let mut frame=replay::Frame{studio:&mut self.studio,time:self.at,rate:if self.playing {self.rate} else {0.},
            picture:image,pointer,estimated,editable:self.writable,closing:ctx.input(|i|i.viewport().close_requested()),
            done:vec![],changes:0};
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx,|ui|self.editor.show(ui,&mut frame));
        let replay::Frame{time,rate,done,changes,..}=frame;
        self.at=time;
        let did=|ok:fn(&Request)->bool| done.iter().any(ok);
        if did(|q|matches!(q,Request::Play(_))) {
            self.playing=rate!=0.;
            if self.playing { self.rate=rate; }
        }
        if did(|q|matches!(q,Request::Play(_)|Request::Seek(_))) { self.last=None; }
        self.leave=did(|q|matches!(q,Request::Close));
        let touched=did(|q|!matches!(q,Request::Play(_)|Request::Seek(_)|Request::Close));
        if changes>0 { self.dirty=Some(now); }
        // A cancelled drag or an undo can lead back to what the file holds.
        if touched && self.dirty.is_some() && !self.studio.dragging() && self.saved.as_ref()==Some(&self.studio.snapshot()) {
            self.dirty=None;
        }
        if let Some(t)=self.dirty {
            if now-t>=1. && !ctx.input(|i|i.pointer.any_down()) { self.save(); }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn scene(&mut self,ctx:&egui::Context,ready:bool) {
        let ms = self.studio.shown_at(self.at) as u64;
        let state = self.film.seek(ms);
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
            restore::apply(ctx, &mut self.app, state, &mut self.layout, &self.edits, ms);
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
