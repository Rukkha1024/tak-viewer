//! `Recordings N` and `Watch` in the status bar, and the list above them.
use super::*;
use crate::model::action_source::{ActionSource, Via};
use crate::ui::action_queue::widget_source;
use crate::ui::explorer::{chevron, ACTIVE_SEL_BG, BUTTON_BG};
use tak_core::takm::actions::Use;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};

/// White `Watch` and its note after a stop (seconds).
pub(in crate::app) const SAVED_S: f64 = 12.;
pub(in crate::app) const SAVED_HERE: &str = "녹화를 이 파일에 저장했어요.";
/// Old Downloads logs start folded.
const OLD_LOGS_OPEN: bool = false;

/// White at 20 %. `from_white_alpha` is brighter.
const OPEN: Color32 = Color32::from_rgba_premultiplied(51, 51, 51, 51);
const WIDTH: f32 = 444.;
/// Column of × at the end of each row.
const END: f32 = 24.;
/// A click right after rows moved can mean another row. A second click right after the first one at
/// the same place is a double click (seconds, as Windows counts it).
const CALM_S: f64 = 0.5;
const ROW: f32 = 24.;
const HEAD: f32 = 22.;
const LINE: f32 = 9.;
const EMPTY: f32 = 50.;
/// Border and padding on each side of the list.
const EDGE: f32 = 7.;
/// The menu and the layout tabs stay free.
const TOP_FREE: f32 = 80.;

/// A recording that just reached its file.
pub(in crate::app) struct Saved { pub path: PathBuf, pub id: Option<String>, pub at: f64 }

/// The recorded file after the window moved on. `now` is the Save As name.
pub(in crate::app) struct Previous { pub path: PathBuf, pub id: Option<String>, pub now: Option<PathBuf> }

/// Comments that take longer than this to read show `Comments …` (seconds).
const LATE_S: f64 = 0.3;

#[derive(Clone, Copy)]
struct Drawn { left: f32, width: f32, window: f32 }

#[derive(Default)]
pub(in crate::app) struct List {
    pub(in crate::app) open: bool,
    pub(in crate::app) old_open: bool,
    /// Opened in this frame. Its click is not a click outside.
    fresh: bool,
    pending: Option<OldLogs>,
    pub(super) previous: Vec<Row>,
    pub(super) logs: Option<Vec<Row>>,
    button: Option<Rect>,
    left: f32,
    /// Where `Recordings N` was drawn last, of which file, and whether it must stay there now.
    drawn: Option<Drawn>,
    key: (Option<layout_tabs::TabId>, usize, Option<PathBuf>),
    held: bool,
    /// Files whose Comments are not read yet, and since when. A view that is shown again must not wait anew.
    unread: Vec<(usize, f64)>,
    /// Where it opened, with the width of the window. A text that comes or goes in the bar must not
    /// move × away under the pointer.
    place: Option<(f32, f32)>,
    /// Where the rows of this file were drawn, and when they last moved on their own.
    rows: Vec<(usize, f32)>,
    moved: f64,
    /// The last click on × or `Undo`.
    clicked: Option<(egui::Pos2, f64)>,
    scroll: f32,
    #[cfg(test)]
    pub(super) rect: Option<Rect>,
    /// Read in place of Downloads.
    #[cfg(test)]
    pub(super) root: Option<PathBuf>,
}

/// Files read for the list. Only the click that opened it is an action.
struct OldLogs(Receiver<(Vec<Row>, Vec<Row>)>);

/// What a row plays, with its name when the list cannot make it from the number.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row { pub path: PathBuf, pub id: Option<String>, pub name: String, pub line: Line }

/// The numbers of a row: recording (0 for an old log), local start as digits, milliseconds, cut off.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::app) struct Line(usize, u64, u64, bool);

impl Line {
    fn of(r: &RecordingInfo) -> Self { Self(r.number, r.start, r.elapsed_ms, !r.complete) }
    fn name(&self) -> String { format!("Recording {}", self.0) }
}

/// What the status bar and the list show. Kept with each recorded screen and drawn from it in the
/// replay. Numbers only: names of other files stay out of a recording.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::app) struct Shown {
    count: Option<usize>,
    /// `Watch` is there. True while it is white.
    watch: Option<bool>,
    list: Option<ShownList>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct ShownList {
    file: ShownFile,
    /// Row that `Watch` plays.
    newest: Option<usize>,
    previous: Vec<Line>,
    old: Option<usize>,
    old_open: bool,
    /// Old logs, only while they are unfolded.
    logs: Vec<Line>,
    scroll: f32,
    /// Numbers of recordings that left the file and still have `Undo`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    deleted: Vec<usize>,
    /// Numbers of rows that cannot be deleted now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    making: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    playing: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum ShownFile { None, Reading, Failed(catalog::Trouble), Rows(Vec<Line>) }

impl Shown {
    pub(in crate::app) fn in_bar(&self) -> bool { self.count.is_some() }

    pub(in crate::app) fn leave_bar(&mut self) { self.count = None; }

    /// Names of other files that the replay leaves blank.
    pub(super) fn has_other_names(&self) -> bool {
        self.list.as_ref().is_some_and(|l| !l.previous.is_empty() || !l.logs.is_empty())
    }
}

/// Rounded up, so a short recording never reads 00:00.
pub(super) fn length(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// `20260102-030405_walk_01` → name and start. Other names stay as they are.
pub(super) fn log_name(dir: &str) -> (String, u64) {
    let digits = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let parts = dir.split_once('_').and_then(|(stamp, name)| Some((stamp.split_once('-')?, name)));
    match parts {
        Some(((d, t), name)) if digits(d, 8) && digits(t, 6) && !name.is_empty() =>
            (name.into(), format!("{d}{}", &t[..4]).parse().unwrap_or(0)),
        _ => (dir.into(), 0),
    }
}

pub(super) fn old_logs(root: Option<PathBuf>) -> Vec<Row> {
    let mut dirs: Vec<_> = root.and_then(|p| p.read_dir().ok()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    dirs.sort_unstable_by(|a, b| b.cmp(a));
    dirs.into_iter().filter_map(|dir| {
        let path = dir.join("actions.jsonl");
        let ms = timeline::length(&path)?;
        let (name, start) = log_name(&dir.file_name()?.to_string_lossy());
        Some(Row { line: Line(0, start, ms, dir.join("incomplete").exists()), path, id: None, name })
    }).collect()
}

/// Play triangle, 8 × 10.
fn play_mark(p: &egui::Painter, left: egui::Pos2, color: Color32) {
    p.add(egui::Shape::convex_polygon(vec![left + vec2(0., -5.), left + vec2(8., 0.), left + vec2(0., 5.)], color, Stroke::NONE));
}

fn width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.into(), FontId::proportional(12.), Color32::WHITE).size().x
}

impl Recordings {
    pub(in crate::app) fn open(&mut self, ctx: &egui::Context) {
        let list = &mut self.list;
        list.open = true;
        list.fresh = true;
        list.old_open = OLD_LOGS_OPEN;
        list.scroll = 0.;
        drop_later(Some((std::mem::take(&mut list.previous), list.logs.take())));
        let previous = self.previous.as_ref().map(|p| p.path.clone());
        #[cfg(test)]
        let root = list.root.clone();
        #[cfg(not(test))]
        let root: Option<PathBuf> = None;
        let (tx, rx) = channel();
        list.pending = Some(OldLogs(rx));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let rows = previous.and_then(|path| Some(catalog::read(&path).ok()?.iter()
                .map(|r| Row { path: path.clone(), id: Some(r.id.clone()), name: String::new(), line: Line::of(r) }).collect()));
            let _ = tx.send((rows.unwrap_or_default(), old_logs(root.or_else(action_log_writer::recordings_dir))));
            ctx.request_repaint();
        });
    }
}

#[derive(Clone, Copy, PartialEq, Hash)]
enum Part { File, Previous, Logs }

enum Item { Head(String), Row(Part, usize, Line, bool, Option<Use>), Deleted(usize), Empty([&'static str; 2]), Line, Fold(String), Choose }

fn delete_id(number: usize) -> egui::Id { egui::Id::new(("recording_delete", number)) }

impl Item {
    /// What the pointer can be on in a row that turns blue: the row, then its ×.
    fn ids(&self) -> [Option<egui::Id>; 2] {
        match self {
            Item::Row(part, n, line, ..) => [Some(egui::Id::new(("recording_row", part, line.0, if line.0 == 0 { *n } else { 0 }))),
                (*part == Part::File).then(|| delete_id(line.0))],
            Item::Choose => [Some(egui::Id::new("recordings_choose")), None],
            _ => [None, None],
        }
    }

    fn height(&self) -> f32 {
        match self {
            Item::Head(_) | Item::Fold(_) => HEAD,
            Item::Row(..) | Item::Deleted(_) | Item::Choose => ROW,
            Item::Empty(_) => EMPTY,
            Item::Line => LINE,
        }
    }
}

enum Pick { Play(Part, usize, ActionSource), Delete(usize, ActionSource), Undo(usize, ActionSource), Fold(ActionSource), Choose(ActionSource) }

/// What a click on `Watch` plays.
pub(super) struct Newest { pub path: PathBuf, pub id: Option<String>, number: Option<usize>, pub tip: String }

impl ShownList {
    fn items(&self, previous: &str) -> Vec<Item> {
        let mut items = Vec::new();
        match &self.file {
            ShownFile::None => if self.previous.is_empty() {
                items.extend([Item::Empty(["여기에 녹화가 없어요.", "녹화한 .takm 파일을 열어 주세요."]), Item::Line]);
            },
            ShownFile::Reading => items.extend([Item::Head("THIS FILE".into()), Item::Empty(["녹화를 읽고 있어요.", ""]), Item::Line]),
            ShownFile::Failed(why) => items.extend([Item::Head("THIS FILE".into()), Item::Empty(["녹화를 읽을 수 없어요.", why.text()]), Item::Line]),
            ShownFile::Rows(rows) => {
                items.push(Item::Head(format!("THIS FILE ({})", rows.len())));
                let state = |n| if self.making.contains(&n) { Some(Use::Making) } else { self.playing.contains(&n).then_some(Use::Playing) };
                let mut all: Vec<_> = rows.iter().enumerate()
                    .map(|(n, line)| (line.0, Item::Row(Part::File, n, *line, !self.old_open && self.newest == Some(n), state(line.0)))).collect();
                all.extend(self.deleted.iter().map(|&n| (n, Item::Deleted(n))));
                all.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
                items.extend(all.into_iter().map(|(_, item)| item));
                if rows.is_empty() { items.push(Item::Empty(["이 파일에는 녹화가 없어요.", "View → Record my actions를 누르면 녹화를 시작해요."])); }
                items.push(Item::Line);
            }
        }
        if !self.previous.is_empty() {
            let name = if previous.is_empty() { String::new() } else { format!(" · {previous}") };
            items.push(Item::Head(format!("PREVIOUS FILE ({}){name}", self.previous.len())));
            items.extend(self.previous.iter().enumerate().map(|(n, line)| Item::Row(Part::Previous, n, *line, false, None)));
            items.push(Item::Line);
        }
        items.push(Item::Fold(self.old.map_or("OLD LOGS IN DOWNLOADS".into(), |n| format!("OLD LOGS IN DOWNLOADS ({n})"))));
        if self.old_open {
            items.extend(self.logs.iter().enumerate().map(|(n, line)| Item::Row(Part::Logs, n, *line, false, None)));
            items.push(Item::Choose);
        }
        items
    }
}

impl TakViewerApp {
    /// TAKM of the open local file.
    pub(super) fn recordings_path(&self) -> Option<PathBuf> {
        let view = self.view();
        if view.remote.is_some() || !layout::live_view::ready(view) { return None; }
        recording_file(view.path()?.to_owned())
    }

    /// Newest first, as the person left it: without the deleted ones, with those on their way back.
    pub(super) fn listed_recordings(&self) -> Option<Vec<&RecordingInfo>> {
        let gone = self.deleted_ids();
        let mut rows: Vec<_> = self.active_recordings()?.iter().filter(|r| !gone.contains(&r.id.as_str())).collect();
        let back = self.deleted_rows().1;
        rows.extend(back.into_iter().filter(|b| !self.active_recordings().is_some_and(|rows| rows.iter().any(|r| r.id == b.id))));
        rows.sort_by_key(|r| std::cmp::Reverse(r.number));
        Some(rows)
    }

    /// Newest first. Leaves out the one still being recorded.
    fn finished_recordings(&self) -> Option<Vec<&RecordingInfo>> {
        let running = self.action_log.running_ids();
        let gone = self.deleted_ids();
        let settling = self.action_log.recordings.settling.as_ref();
        Some(self.active_recordings()?.iter().filter(|r| !running.contains(&r.id) && !gone.contains(&r.id.as_str()) && settling != Some(&r.id)).collect())
    }

    /// The newest finished recording. A cut one only when the file has no other, since another window
    /// can still be recording it. After Save As ended a recording, the one in the old file until the
    /// new file has a later one: until then it only has copies.
    pub(super) fn newest_recording(&self) -> Option<Newest> {
        let old = self.action_log.recordings.previous.as_ref().filter(|p| p.now.is_some() && p.now.as_deref() == self.view().path());
        let rows = self.finished_recordings()?;
        // An id begins with the start time.
        let later = |r: &RecordingInfo| old.and_then(|p| p.id.as_ref()).is_none_or(|id| r.id > *id);
        let whole = rows.iter().find(|r| r.complete && later(r));
        if let Some(r) = whole.or(rows.first().filter(|_| old.is_none())) {
            let cut = if r.complete { "" } else { CUT };
            let tip = [format!("Recording {}", r.number), stamp_text(r.start), length(r.elapsed_ms), cut.into()];
            return Some(Newest { path: self.recordings_path()?, id: Some(r.id.clone()), number: Some(r.number), tip: dots(tip) });
        }
        let old = old?;
        let start = old.id.as_ref().and_then(|id| u64::from_str_radix(id.get(..16)?, 16).ok()).map_or(String::new(), start_time);
        let name = old.path.file_name()?.to_string_lossy().into_owned();
        Some(Newest { path: old.path.clone(), id: old.id.clone(), number: None, tip: dots([name, start]) })
    }

    /// What is on the screen now, or was on the recorded one.
    pub(in crate::app) fn shown_recordings(&self, now: f64) -> Shown {
        let recordings = &self.action_log.recordings;
        if let Some(shown) = &recordings.replay { return shown.clone(); }
        let rows = self.listed_recordings();
        let newest = self.newest_recording();
        let watch = newest.as_ref().map(|n| self.saved_left(n, now) > 0.);
        let live = &recordings.list;
        let list = live.open.then(|| {
            let path = self.recordings_path();
            let next = newest.as_ref().filter(|n| Some(&n.path) == path.as_ref()).and_then(|n| n.id.as_ref());
            let lines = |rows: &[Row]| rows.iter().map(|r| r.line).collect::<Vec<_>>();
            let other = recordings.previous.as_ref().is_some_and(|p| !path.as_ref().is_some_and(|now| recordings.matches(&p.path, now)));
            let used = self.recordings_in_use();
            let numbers = |what| rows.iter().flatten().filter(|r| used.iter().find(|u| u.0 == r.id).is_some_and(|u| u.1 == what)).map(|r| r.number).collect();
            ShownList {
                deleted: self.deleted_rows().0.iter().map(|r| r.number).collect(),
                making: numbers(Use::Making),
                playing: numbers(Use::Playing),
                newest: rows.as_ref().and_then(|rows| rows.iter().position(|r| Some(&r.id) == next)),
                file: match (&rows, self.active_rows()) {
                    _ if path.is_none() => ShownFile::None,
                    (Some(rows), _) => ShownFile::Rows(rows.iter().map(|r| Line::of(r)).collect()),
                    (None, Some(Err(why))) => ShownFile::Failed(why),
                    (None, _) => ShownFile::Reading,
                },
                previous: if other { lines(&live.previous) } else { Vec::new() },
                old: live.logs.as_ref().map(Vec::len),
                old_open: live.old_open,
                logs: if live.old_open { live.logs.as_deref().map(lines).unwrap_or_default() } else { Vec::new() },
                scroll: live.scroll,
            }
        });
        Shown { count: rows.map(|r| r.len()), watch, list }
    }

    /// Seconds that `Watch` stays white: it plays what this window just saved.
    fn saved_left(&self, newest: &Newest, now: f64) -> f64 {
        let recordings = &self.action_log.recordings;
        recordings.saved.as_ref().filter(|s| s.id.is_some() && s.id == newest.id && recordings.matches(&s.path, &newest.path))
            .map_or(0., |s| s.at + SAVED_S - now)
    }

    /// The note after a stop. "This file" only while the recorded file is shown.
    pub(in crate::app) fn recording_note(&self) -> Option<(String, f64)> {
        let (note, at) = self.action_log.note.clone()?;
        let list = &self.action_log.recordings;
        if list.settling.is_some() { return None; }
        let saved = list.saved.as_ref().filter(|_| note == SAVED_HERE);
        let name = saved.filter(|s| !self.recordings_path().is_some_and(|p| list.matches(&s.path, &p)))
            .and_then(|s| s.path.file_name());
        Some((name.map_or(note, |n| format!("녹화를 {}에 저장했어요.", n.to_string_lossy())), at))
    }

    /// Seconds until the bar says that Comments of the active file are still being read. None: read.
    pub(in crate::app) fn comments_late(&mut self, now: f64) -> Option<f64> {
        let view = &self.views[self.active];
        let unread = &mut self.action_log.recordings.list.unread;
        if view.comments.target.is_some() { unread.retain(|u| u.0 != view.file_id); return None; }
        let since = unread.iter().find(|u| u.0 == view.file_id).map(|u| u.1).unwrap_or_else(|| {
            // Views that closed before their Comments came.
            if unread.len() >= MAX_VIEWS * 4 { unread.remove(0); }
            unread.push((view.file_id, now));
            now
        });
        Some(since + LATE_S - now)
    }

    /// Where `Recordings N` must stay: the place of the last frame, while the pointer is on the bar or
    /// a press that began there is down, or the list is open. Never with another width of the window.
    pub(in crate::app) fn held_place(&mut self, ctx: &egui::Context, inner: Rect, end: f32) -> Option<f32> {
        let key = (self.layout_tabs.active_id(), self.active, self.views[self.active].path().map(Path::to_owned));
        let bar = Rect::from_x_y_ranges(ctx.screen_rect().x_range(), inner.y_range());
        let (over, pressed) = ctx.input(|i| (i.pointer.latest_pos().is_some_and(|p| bar.contains(p)), i.pointer.press_origin().is_some_and(|p| bar.contains(p))));
        let live = self.action_log.recordings.replay.is_none();
        let list = &mut self.action_log.recordings.list;
        let same = list.key == key;
        list.key = key;
        list.held = live && list.drawn.is_some_and(|d| d.window == ctx.screen_rect().width() && d.left + d.width <= end)
            && (pressed || same && (over || list.open));
        list.drawn.filter(|_| list.held).map(|d| d.left)
    }

    /// Width of both items, for the bar to keep free.
    pub(in crate::app) fn recording_room(&self, ui: &egui::Ui, shown: &Shown) -> f32 {
        let Some(count) = shown.count else { return 0. };
        let count = width(ui, &format!("Recordings {count}")) + 37.;
        count + if shown.watch.is_some() { width(ui, "Watch") + 30. } else { 0. }
    }

    pub(in crate::app) fn recording_buttons(&mut self, ui: &mut egui::Ui, shown: &Shown, right: f32, now: f64) {
        self.action_log.recordings.list.left = ui.cursor().left() - 6.;
        self.action_log.recordings.list.button = None;
        let Some(count) = shown.count else { return };
        let text = format!("Recordings {count}");
        let mut w = 6. + width(ui, &text) + 7. + 8. + 6.;
        // One digit more or less must not move `Watch`. The space before the triangle takes it.
        let list = &mut self.action_log.recordings.list;
        if let Some(d) = list.drawn.filter(|d| list.held && (d.width - w).abs() < 8.) { w = d.width; }
        if ui.cursor().left() - 6. + w > right { return; }
        // The padding of the item lies in the space after the one before.
        list.drawn = Some(Drawn { left: ui.cursor().left(), width: w, window: ui.ctx().screen_rect().width() });
        ui.add_space(-6.);
        // Fixed ids: an item that comes or goes before these must not lose a click half done.
        let (_, r) = ui.allocate_space(vec2(w, ui.max_rect().height()));
        let item = ui.interact(r, egui::Id::new("recordings_button"), Sense::click());
        let p = ui.painter();
        if shown.list.is_some() { p.rect_filled(r, 0., OPEN); }
        p.text(pos2(r.left() + 6., r.center().y), Align2::LEFT_CENTER, &text, FontId::proportional(12.), theme::STATUS_TEXT);
        theme::triangle(p, pos2(r.right() - 10., r.center().y), theme::Arrow::Up, theme::STATUS_TEXT);
        let item = item.on_hover_cursor(egui::CursorIcon::PointingHand);
        self.action_log.recordings.list.button = Some(r);
        self.action_log.recordings.list.left = r.left();
        let live = self.action_log.recordings.replay.is_none();
        if item.clicked() && live {
            let open = !self.action_log.recordings.list.open;
            self.log_action_from(widget_source(&item, Via::Button), "recordings",
                if open { "Open recordings" } else { "Close recordings" }, || serde_json::json!({"count": count}));
            if open { self.action_log.recordings.open(ui.ctx()); } else { self.action_log.recordings.list.open = false; }
        }
        let Some(white) = shown.watch else { return };
        let w = 7. + 8. + 4. + width(ui, "Watch") + 7.;
        if r.right() + 4. + w > right { return; }
        ui.add_space(4. - ui.spacing().item_spacing.x);
        let (_, r) = ui.allocate_space(vec2(w, 18.));
        let item = ui.interact(r, egui::Id::new("watch_button"), Sense::click());
        let (fill, color) = if white { (Color32::WHITE, BUTTON_BG) } else { (BUTTON_BG, theme::STATUS_TEXT) };
        let p = ui.painter();
        p.rect_filled(r, 2., fill);
        play_mark(p, pos2(r.left() + 7., r.center().y), color);
        p.text(pos2(r.left() + 19., r.center().y), Align2::LEFT_CENTER, "Watch", FontId::proportional(12.), color);
        ui.add_space(10. - ui.spacing().item_spacing.x);
        let Some(newest) = self.newest_recording().filter(|_| live) else { return };
        let left = self.saved_left(&newest, now);
        if left > 0. { ui.ctx().request_repaint_after(Duration::from_secs_f64(left + 0.05)); }
        let item = item.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(newest.tip);
        if item.clicked() {
            self.log_action_from(widget_source(&item, Via::Button), "recordings", "Watch newest recording", || serde_json::json!({"recordings": newest.number}));
            self.play_recording(newest.path, newest.id);
        }
    }

    fn play_recording(&mut self, path: PathBuf, id: Option<String>) {
        self.action_log.recordings.list.open = false;
        #[cfg(test)]
        self.action_log.recordings.played.push((path, id));
        #[cfg(not(test))]
        launch(&path, id);
    }

    /// Above the bar, its left edge on `Recordings N`.
    pub(in crate::app) fn recording_list(&mut self, ctx: &egui::Context, bar: Rect) {
        let replay = self.action_log.recordings.replay.is_some();
        let blocked = self.dirty_prompt.is_some() || self.overlay_prompt().is_some() || self.capture.is_some();
        let list = &mut self.action_log.recordings.list;
        #[cfg(test)]
        { list.rect = None; }
        if blocked { list.open = false; }
        if !list.open && !replay { return; }
        if let Some((previous, logs)) = list.pending.as_ref().and_then(|r| r.0.try_recv().ok()) {
            list.previous = previous;
            list.logs = Some(logs);
            list.pending = None;
        }
        let (fresh, button, left) = (std::mem::take(&mut list.fresh), list.button, list.left);
        let screen = ctx.screen_rect();
        let left = match list.place {
            Some((at, width)) if !replay && !fresh && width == screen.width() => at,
            _ => { list.place = Some((left, screen.width())); left }
        };
        if !replay { self.poll_recordings_in_use(ctx); }
        let Some(shown) = self.shown_recordings(ctx.input(|i| i.time)).list else { return };
        let old_open = shown.old_open;
        let recordings = &self.action_log.recordings;
        let previous = recordings.previous.as_ref().and_then(|p| p.path.file_name()).unwrap_or_default().to_string_lossy();
        let items = shown.items(&previous);
        let name = |part: Part, n: usize, line: &Line| match part {
            Part::Logs => recordings.list.logs.as_ref().and_then(|l| l.get(n)).map_or(String::new(), |r| r.name.clone()),
            _ => line.name(),
        };
        let full = items.iter().map(Item::height).sum::<f32>() + 2. * EDGE;
        let bottom = bar.top() - 4.;
        let most = bottom - (screen.top() + TOP_FREE).min(bottom - 3. * ROW).max(screen.top());
        let size = vec2(WIDTH.min(screen.width() - 8.), full.min(most));
        let left = left.min(screen.right() - 4. - size.x).max(screen.left() + 4.);
        let rect = Rect::from_min_size(pos2(left, bottom - size.y), size);
        let mut pick = None;
        let mut scroll = 0.;
        let mut rows = Vec::new();
        egui::Area::new(egui::Id::new("recording_list")).order(egui::Order::Foreground).fixed_pos(rect.min)
            .constrain(false).fade_in(false).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::click_and_drag());
            let p = ui.painter();
            p.add(ui.style().visuals.popup_shadow.as_shape(rect, 6.));
            p.rect(rect, 6., theme::PANEL_BG, Stroke::NONE);
            p.rect_stroke(rect.shrink(0.5), 6., Stroke::new(1.0_f32, theme::TAB_LINE));
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(EDGE)));
            inside.spacing_mut().item_spacing = egui::Vec2::ZERO;
            // A bar that shows there is more, also away from the pointer.
            if full > size.y { inside.spacing_mut().scroll = egui::style::ScrollStyle::thin(); }
            let mut area = egui::ScrollArea::vertical().id_salt(("recording_rows", old_open)).auto_shrink(false);
            if replay { area = area.vertical_scroll_offset(shown.scroll); }
            let out = area.show(&mut inside, |ui| { pick = draw(ui, items, old_open, &mut rows, name); });
            scroll = out.state.offset.y;
        });
        #[cfg(test)]
        { self.action_log.recordings.list.rect = Some(rect); }
        if replay { return; }
        let now = ctx.input(|i| i.time);
        let list = &mut self.action_log.recordings.list;
        let scrolled = std::mem::replace(&mut list.scroll, scroll) != scroll;
        // A row that comes is no move. The others that it pushes away are.
        let moved = rows.iter().any(|(n, y)| list.rows.iter().any(|(m, old)| m == n && (old - y).abs() > 1.));
        if fresh { list.moved = f64::NEG_INFINITY; } else if moved && !scrolled { list.moved = now; }
        list.rows = rows;
        if now - list.moved < CALM_S && matches!(pick, Some(Pick::Play(..) | Pick::Delete(..) | Pick::Undo(..))) { pick = None; }
        if matches!(pick, Some(Pick::Delete(..) | Pick::Undo(..))) {
            // `Undo` lies where × was. Together they must not take each other back.
            if let Some(at) = ctx.input(|i| i.pointer.interact_pos()) {
                let again = list.clicked.is_some_and(|(last, t)| now - t < CALM_S && last.distance(at) < ROW / 2.);
                list.clicked = Some((at, now));
                if again { pick = None; }
            }
        }
        let outside = !fresh && ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten())
            .is_some_and(|at| !rect.contains(at) && !button.is_some_and(|b| b.contains(at)));
        if outside { self.action_log.recordings.list.open = false; }
        match pick {
            None => {}
            Some(Pick::Fold(source)) => {
                let open = !old_open;
                self.action_log.recordings.list.old_open = open;
                self.log_action_from(source, "recordings", "Old logs", || serde_json::json!({"open": open}));
            }
            Some(Pick::Delete(n, source)) => {
                let id = self.listed_recordings().and_then(|rows| Some(rows.iter().find(|r| r.number == n)?.id.clone()));
                if let Some(id) = id { self.delete_recording(ctx, &id, source); }
            }
            Some(Pick::Undo(n, source)) => self.undelete_recording(ctx, n, source),
            Some(Pick::Play(part, n, source)) => {
                let list = &self.action_log.recordings.list;
                let row = |rows: &[Row]| rows.get(n).map(|r| (r.path.clone(), r.id.clone(), Some(r.line.0).filter(|&n| n > 0)));
                let found = match part {
                    Part::File => self.recordings_path().zip(self.listed_recordings().and_then(|r| r.get(n).map(|r| (Some(r.id.clone()), Some(r.number))))).map(|(path, (id, number))| (path, id, number)),
                    Part::Previous => row(&list.previous),
                    Part::Logs => list.logs.as_deref().and_then(row),
                };
                let Some((path, id, number)) = found else { return };
                // Names of other files stay out of the log, and IDs: a recording can be deleted later.
                self.log_action_from(source, "recordings", "Watch a recording", || serde_json::json!({"recordings": number}));
                self.play_recording(path, id);
            }
            Some(Pick::Choose(source)) => {
                self.log_action_from(source, "recordings", "Choose a log", || serde_json::Value::Null);
                self.action_log.recordings.list.open = false;
                #[cfg(test)]
                let path = ctx.data_mut(|d| d.remove_temp::<PathBuf>(egui::Id::new("test_choose_log")));
                #[cfg(not(test))]
                let path = rfd::FileDialog::new().add_filter("Recording", &["jsonl"]).pick_file();
                if let Some(path) = path { self.play_recording(path, None); }
            }
        }
    }
}

const CUT: &str = "끝이 잘렸어요";
const MAKING: Color32 = Color32::from_rgb(0xff, 0x64, 0x64);
const PLAYING: Color32 = Color32::from_rgb(0x2f, 0xc0, 0xd8);
const CLOSE_BG: Color32 = Color32::from_rgb(0x46, 0x46, 0x46);
const CLOSE_DIM: Color32 = Color32::from_rgb(0x6f, 0x6f, 0x6f);
const UNDO_BG: Color32 = Color32::from_rgb(0x36, 0x36, 0x36);

fn dots<const N: usize>(parts: [String; N]) -> String {
    parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn draw(ui: &mut egui::Ui, items: Vec<Item>, old_open: bool, rows: &mut Vec<(usize, f32)>, name: impl Fn(Part, usize, &Line) -> String) -> Option<Pick> {
    let mut pick = None;
    let w = ui.available_width();
    // One highlighted row: the one under the pointer, else what `Watch` plays.
    let pointer = ui.ctx().pointer_latest_pos().filter(|at| ui.clip_rect().contains(*at));
    let mut y = ui.cursor().top();
    let under = |item: &Item| {
        let top = y;
        y += item.height();
        matches!(item, Item::Row(..) | Item::Deleted(_) | Item::Choose) && pointer.is_some_and(|at| (top..y).contains(&at.y))
    };
    let under = items.iter().position(under);
    // What egui calls hovered can differ from the pointer when it just left. Ask it first, once.
    let hovered = |id| ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let over = items.iter().position(|item| item.ids().into_iter().flatten().any(hovered)).or(under);
    // Text is laid out only for what is in sight.
    for (at, item) in items.into_iter().enumerate() {
        let over_row = over.is_some();
        let over = over == Some(at);
        let (_, r) = ui.allocate_space(vec2(w, item.height()));
        if let Item::Row(Part::File, _, Line(n, ..), ..) | Item::Deleted(n) = &item { rows.push((*n, r.top())); }
        if !ui.is_rect_visible(r) { continue; }
        let response = match &item {
            Item::Row(..) => ui.interact(r, item.ids()[0].unwrap(), Sense::click()),
            Item::Fold(_) => ui.interact(r, egui::Id::new("recordings_old_logs"), Sense::click()),
            Item::Choose => ui.interact(r, item.ids()[0].unwrap(), Sense::click()),
            _ => ui.interact(r, egui::Id::new("recordings_text"), Sense::hover()),
        };
        let p = ui.painter();
        let y = r.center().y;
        let text = |x: f32, y: f32, s: &str, size: f32, color: Color32, room: f32| {
            let job = egui::text::LayoutJob::simple_singleline(s.into(), FontId::proportional(size), color);
            let galley = p.layout_job(theme::one_line(job, room));
            let end = x + galley.size().x;
            p.galley(pos2(x, y - galley.size().y / 2.), galley, color);
            end
        };
        match item {
            Item::Head(s) => { text(r.left() + 8., y, &s, 12., theme::TEXT_DIM, w - 16.); }
            Item::Line => { p.hline(r.x_range(), y.floor() + 0.5, Stroke::new(1.0_f32, theme::TAB_LINE)); }
            Item::Empty(lines) => for (n, line) in lines.into_iter().enumerate() {
                text(r.left() + 8., r.top() + 14. + 20. * n as f32, line, 13., theme::TEXT, w - 16.);
            },
            Item::Fold(s) => {
                chevron(p, pos2(r.left() + 13., y), old_open, theme::TEXT);
                text(r.left() + 24., y, &s, 12., theme::TEXT_DIM, w - 32.);
                if response.clicked() { pick = Some(Pick::Fold(widget_source(&response, Via::Button))); }
            }
            Item::Choose => {
                if over { p.rect_filled(r, 2., ACTIVE_SEL_BG); }
                text(r.left() + 26., y, "Choose a log…", 13., if over { Color32::WHITE } else { theme::TEXT }, w - 34.);
                if response.clicked() { pick = Some(Pick::Choose(widget_source(&response, Via::Button))); }
            }
            Item::Deleted(n) => {
                let button = Rect::from_min_size(pos2(r.right() - 50., y - 9.), vec2(46., 18.));
                let undo = ui.interact(button, egui::Id::new(("recording_undo", n)), Sense::click());
                text(r.left() + 26., y, &format!("Recording {n} deleted"), 13., theme::TEXT_DIM, button.left() - 10. - r.left() - 26.);
                p.rect_filled(button, 2., if undo.hovered() { CLOSE_BG } else { UNDO_BG });
                p.text(button.center(), Align2::CENTER_CENTER, "Undo", FontId::proportional(12.), theme::TEXT);
                if undo.clicked() { pick = Some(Pick::Undo(n, widget_source(&undo, Via::Button))); }
            }
            Item::Row(part, n, line, newest, used) => {
                // Old logs and other files have no ×.
                let close = Rect::from_center_size(pos2(r.right() - 11., y), vec2(18., 18.));
                let close = (part == Part::File).then(|| ui.interact(close, delete_id(line.0), Sense::click()));
                let on = over || newest && !over_row;
                let color = |c| if on { Color32::WHITE } else { c };
                if on { p.rect_filled(r, 2., ACTIVE_SEL_BG); }
                play_mark(p, pos2(r.left() + 10., y), color(theme::TEXT_DIM));
                let start = r.right() - END - 170.;
                let (mark, mark_color) = match used {
                    Some(Use::Making) => ("녹화 중", MAKING),
                    Some(Use::Playing) => ("보는 중", PLAYING),
                    None => (if line.3 { CUT } else { "" }, theme::WARN),
                };
                let cut = if mark.is_empty() { 0. } else { width(ui, mark) + 11. };
                let end = text(r.left() + 26., y, &name(part, n, &line), 13., color(theme::TEXT), start - 10. - cut - r.left() - 26.);
                if !mark.is_empty() { text(end + 11., y, mark, 12., mark_color, cut); }
                text(start, y, &stamp_text(line.1), 12., color(theme::TEXT_DIM), 115.);
                p.text(pos2(r.right() - END - 10., y), Align2::RIGHT_CENTER, length(line.2), FontId::proportional(12.), color(theme::TEXT));
                if let Some(close) = close.as_ref().filter(|c| c.clicked() && used.is_none()) {
                    pick = Some(Pick::Delete(line.0, widget_source(close, Via::Button)));
                }
                if let Some(close) = close.filter(|_| over) {
                    if close.hovered() && used.is_none() { p.rect_filled(close.rect, 2., CLOSE_BG); }
                    let color = if used.is_some() { CLOSE_DIM } else if close.hovered() { Color32::WHITE } else { theme::TEXT };
                    let at = Rect::from_center_size(close.rect.center(), vec2(8., 8.));
                    p.line_segment([at.left_top(), at.right_bottom()], Stroke::new(1.2_f32, color));
                    p.line_segment([at.right_top(), at.left_bottom()], Stroke::new(1.2_f32, color));
                    let why = match used {
                        Some(Use::Making) => "녹화를 멈추면 지울 수 있어요.",
                        Some(Use::Playing) => "재생 창을 닫으면 지울 수 있어요.",
                        None => "Delete",
                    };
                    close.on_hover_text(why);
                }
                // What is still being recorded has no end to play to.
                if response.clicked() && used != Some(Use::Making) { pick = Some(Pick::Play(part, n, widget_source(&response, Via::List))); }
            }
        }
    }
    pick
}
