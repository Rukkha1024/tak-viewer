//! Settings → Channels: what each recorded channel is. The short name is for GRAPH, the muscle and its side
//! are for EMG Colors on the body. Nothing is worked out from a short name or a name in the file.
//! The rows on screen are everyone's or those of the person in the file, and a change goes only there: every button,
//! field and begun text belongs to one `Key`, so nothing begun for one file, person or table arrives at another.
mod search;
#[cfg(test)]
mod tests;

use crate::model::action_source::{ActionSource, By, Via};
use crate::model::activity::{targets::{self, Muscle}, Assignment, Bindings, DeviceSignature};
use crate::model::graph_cells::ChannelNames;
use crate::ui::action_queue::{text_source, widget_source};
use crate::ui::{input::select_all, theme};
use eframe::egui::{self, vec2, Align2, Color32, Event, FontId, Id, Key, Modifiers, Rect, RichText, Stroke, TextEdit, Ui};
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

pub struct Device {
    /// Keys the short names.
    pub title: String,
    pub caption: String,
    pub channels: usize,
    /// Only for a device of the file in the active view. Muscles belong to exactly this device.
    pub signature: Option<Arc<DeviceSignature>>,
}

pub struct Table<'a> {
    pub devices: Vec<Device>,
    /// The file in the active view and the code of its person.
    pub file: usize,
    pub person: Option<String>,
    pub names: &'a mut ChannelNames,
    pub bindings: &'a mut Bindings,
}

const SIDES: [&str; 2] = ["L", "R"];
const ROW_H: f32 = 21.0;
const GAP: f32 = 8.0;
/// Channel, short name, muscle, L and R.
const WIDTHS: [f32; 5] = [54.0, 88.0, 290.0, 26.0, 26.0];
const LIST_ROWS: usize = 8;
/// Width of the Settings window, which holds the table without a scroll bar.
pub(crate) const WIDTH: f32 = 520.0;

/// Whose rows are on screen. Changes go there and nowhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Owner {
    Everyone,
    Person,
}

/// A device in the list: exactly the one of the file, or only a title with short names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Pick {
    Device(Arc<DeviceSignature>),
    Names(String),
}

impl Device {
    fn pick(&self) -> Pick { self.signature.clone().map_or_else(|| Pick::Names(self.title.clone()), Pick::Device) }
}

/// Devices with one name are told apart by their channels, and by a number when these are as many.
fn captions(devices: &[Device]) -> Vec<String> {
    let mut names: Vec<String> = devices.iter().map(|d| d.caption.clone()).collect();
    for step in 0..2 {
        let before = names.clone();
        for (i, name) in names.iter_mut().enumerate() {
            if before.iter().filter(|n| **n == before[i]).count() < 2 { continue; }
            *name = if step == 0 { format!("{name} · {} channels", devices[i].channels) }
                else { format!("{name} · {}", before[..=i].iter().filter(|n| **n == before[i]).count()) };
        }
    }
    names
}

/// One line of the table. A muscle without a side (or a side without a muscle) is not saved yet.
#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    muscle: Option<String>,
    side: Option<usize>,
}

impl Row {
    fn of(id: &str) -> Self {
        let side = ["_l", "_r"].iter().position(|end| id.ends_with(end));
        Row { muscle: Some(if side.is_some() { id[..id.len() - 2].to_owned() } else { id.to_owned() }), side }
    }

    fn id(&self) -> Option<String> {
        Some(format!("{}_{}", self.muscle.as_ref()?, ["l", "r"][self.side?]))
    }

    fn text(&self) -> &str {
        self.muscle.as_deref().map_or("", |id| targets::by_id(id).map_or(id, |m| m.name))
    }
}

struct Sheet {
    rows: Vec<Row>,
    /// Muscles on the other devices of this file.
    elsewhere: Vec<String>,
}

impl Sheet {
    /// Where this muscle and side already are, for channel `ch`.
    fn taken(&self, ch: usize, muscle: &str, side: Option<usize>) -> Option<String> {
        let wanted = Row { muscle: Some(muscle.to_owned()), side };
        if let Some(at) = self.rows.iter().enumerate().position(|(i, row)| i != ch && *row == wanted) {
            return Some(format!("on channel {at}"));
        }
        wanted.id().is_some_and(|id| self.elsewhere.contains(&id)).then(|| "on another device".into())
    }

    /// The side all muscles share.
    fn common_side(&self) -> Option<usize> {
        let mut sides = self.rows.iter().filter(|r| r.muscle.is_some()).map(|r| r.side);
        let first = sides.next()??;
        sides.all(|s| s == Some(first)).then_some(first)
    }

    /// A new muscle goes on the side of its own row, else of the next row above that has one, else `all`.
    fn side_for(&self, ch: usize, all: Option<usize>) -> Option<usize> {
        self.rows[..=ch].iter().rev().find_map(|r| r.side).or_else(|| self.common_side()).or(all)
    }

    fn fits_side(&self, side: usize) -> bool {
        self.rows.iter().enumerate().all(|(ch, row)| row.muscle.as_ref().is_none_or(|m| {
            !self.rows[..ch].iter().any(|r| r.muscle.as_ref() == Some(m))
                && !self.elsewhere.contains(&format!("{m}_{}", ["l", "r"][side]))
        }))
    }

    fn set_all(&mut self, side: usize) {
        for row in &mut self.rows { row.side = row.muscle.is_some().then_some(side); }
    }

    fn sideless(&self) -> usize { self.rows.iter().filter(|r| r.muscle.is_some() && r.side.is_none()).count() }

    fn assignments(&self) -> Vec<Assignment> {
        self.rows.iter().enumerate().filter_map(|(channel, row)| Some(Assignment { channel, structure_id: row.id()? })).collect()
    }
}

/// The muscle field with the keyboard.
#[derive(Clone)]
struct Typing {
    channel: usize,
    text: String,
    changed: bool,
    open: bool,
    marked: Option<usize>,
}

/// The person of a file. Two files without a code may be two people.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Who {
    Code(String),
    File(usize),
}

impl Who {
    fn of(file: usize, person: Option<&str>) -> Self { person.map_or(Who::File(file), |code| Who::Code(code.to_owned())) }
}

/// Exactly one device, the person of the file and whose rows. Unfinished rows never leave this place.
type Place = (Arc<DeviceSignature>, Who, Owner);

/// What the table on screen was drawn for. It is part of the ID of everything in it. A press or a text begun under
/// another key finds nothing with its ID any more.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TableKey {
    file: usize,
    device: Pick,
    who: Who,
    owner: Option<Owner>,
}

impl TableKey {
    fn id(&self) -> Id { table_id().with(self) }
}

/// One look at the table: the same file, device and person, without closing Settings.
#[derive(Clone, Default)]
struct Visit {
    /// Pressed by the person, not worked out.
    chosen: Option<Owner>,
    /// The table was somebody's during this visit. An undo that empties it does not offer it to everyone again.
    narrowed: bool,
}

/// The first table of a device: who fills it in, and everything they saved. Another content is not theirs.
#[derive(Clone)]
struct First {
    who: Who,
    saved: Vec<Vec<Assignment>>,
}

#[derive(Clone, Default)]
struct Editor {
    selected: BTreeMap<usize, Pick>,
    drafts: BTreeMap<usize, String>,
    /// Rows that are not saved yet.
    half: BTreeMap<Place, BTreeMap<usize, Row>>,
    all: BTreeMap<Place, usize>,
    typing: Option<Typing>,
    /// The field to go to in the next frame.
    after_press: Option<usize>,
    /// The key of the last picture and its rows.
    at: Option<(TableKey, usize)>,
    visit: Visit,
    /// Gone when another person's file comes on screen.
    first: BTreeMap<Arc<DeviceSignature>, First>,
    /// The keyboard was in a field of another key. Its letters go nowhere until the next click or Esc.
    held: bool,
    pass: u64,
}

impl Editor {
    fn file_shown<'a>(&mut self, devices: impl Iterator<Item = &'a Arc<DeviceSignature>>, who: &Who) {
        for device in devices {
            if self.first.get(device).is_some_and(|first| first.who != *who) { self.first.remove(device); }
        }
    }

    fn is_first(&self, bindings: &Bindings, device: &Arc<DeviceSignature>, who: &Who) -> bool {
        let rows = bindings.get(device, None);
        bindings.people(device).next().is_none()
            && (rows.is_empty() || self.first.get(device).is_some_and(|first| first.who == *who && first.saved.contains(&rows)))
    }

    /// Worked out for every picture from the file on screen and the tables as they are now. Only a press widens it.
    /// Without a press it is everyone's while the first table is being filled in, later the person's, and nobody's
    /// for a file without a person code.
    fn owner(&mut self, bindings: &Bindings, device: &Arc<DeviceSignature>, who: &Who) -> Option<Owner> {
        if self.visit.chosen.is_some() { return self.visit.chosen; }
        self.visit.narrowed |= !self.is_first(bindings, device, who);
        if !self.visit.narrowed { return Some(Owner::Everyone); }
        matches!(who, Who::Code(_)).then_some(Owner::Person)
    }

    /// Another key: nothing begun under the old one goes on.
    fn leave(&mut self, ctx: &egui::Context) {
        self.typing = None;
        self.after_press = None;
        self.drafts.clear();
        close_list(ctx);
        let Some((key, rows)) = self.at.take() else { return };
        let (id, focus) = (key.id(), ctx.memory(|m| m.focused()));
        let Some(focus) = focus.filter(|f| (0..rows).any(|ch| *f == muscle_id(id, ch) || *f == name_id(id, ch))) else { return };
        ctx.memory_mut(|m| m.surrender_focus(focus));
        self.held = true;
    }

    /// Letters still coming for the old field would be hotkeys for the new file. A field without a use takes them.
    fn hold(&mut self, ui: &mut Ui) {
        let id = table_id().with("held");
        let done = ui.input(|i| i.pointer.any_pressed() || i.key_pressed(Key::Escape));
        if !self.held || done || ui.memory(|m| m.focused().is_some_and(|f| f != id)) {
            self.held = false;
            ui.memory_mut(|m| if m.has_focus(id) { m.surrender_focus(id) });
            return;
        }
        ui.memory_mut(|m| m.request_focus(id));
        let mut text = "Another table came on screen. Click a row to go on.";
        ui.add(TextEdit::singleline(&mut text).id(id).frame(false).text_color(theme::WARN).desired_width(f32::INFINITY));
        ui.memory_mut(|m| m.request_focus(id));
    }
}

fn editor_id() -> Id { table_id().with("editor") }

/// Another file came on screen, also while Settings is closed.
pub fn file_shown(ctx: &egui::Context, devices: &[(String, Arc<DeviceSignature>)], file: usize, person: Option<&str>) {
    ctx.data_mut(|d| {
        if let Some(mut editor) = d.get_temp::<Editor>(editor_id()) {
            editor.file_shown(devices.iter().map(|(_, s)| s), &Who::of(file, person));
            d.insert_temp(editor_id(), editor);
        }
    });
}

/// The open list of a muscle field goes with its field, whatever took the field away.
pub fn close_list(ctx: &egui::Context) {
    if let Some(list) = ctx.data_mut(|d| d.remove_temp::<Option<Id>>(table_id().with("list"))).flatten() {
        ctx.memory_mut(|m| if m.is_popup_open(list) { m.close_popup(); });
    }
}

/// One line of the list under a muscle field. No muscle = the line that empties the row.
struct Hit {
    muscle: Option<&'static Muscle>,
    taken: Option<String>,
}

fn table_id() -> Id { Id::new("channel_table") }
/// `key` is `TableKey::id`.
fn name_id(key: Id, ch: usize) -> Id { key.with(("name", ch)) }
fn muscle_id(key: Id, ch: usize) -> Id { key.with(("muscle", ch)) }

/// Fields of the table as it was drawn last.
#[cfg(test)]
fn drawn(ctx: &egui::Context) -> Id { ctx.data(|d| d.get_temp::<Editor>(editor_id())).unwrap().at.unwrap().0.id() }
#[cfg(test)]
pub(crate) fn name_field(ctx: &egui::Context, ch: usize) -> Id { name_id(drawn(ctx), ch) }
#[cfg(test)]
pub(crate) fn muscle_field(ctx: &egui::Context, ch: usize) -> Id { muscle_id(drawn(ctx), ch) }

/// Enter ends a field and starts the next one in the same frame. Take it out with everything typed after it,
/// or the next field would read the keys of this one again and a fast typist would lose letters.
fn split_enter(ui: &Ui, focused: bool) -> Option<Vec<Event>> {
    if !focused || !ui.is_enabled() { return None; }
    ui.input_mut(|i| {
        let at = i.events.iter().position(|e| matches!(e,
            Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none()))?;
        Some(i.events.split_off(at).split_off(1))
    })
}

fn hand_over(ui: &Ui, next: Id, text: &str, later: Vec<Event>) {
    ui.input_mut(|i| {
        i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Paste(_) | Event::Ime(_)));
        i.events.extend(later);
    });
    select_all(ui.ctx(), next, text);
    ui.memory_mut(|m| m.request_focus(next));
}

fn side_button(ui: &mut Ui, id: Id, rect: Rect, side: usize, on: bool, wanted: bool, enabled: bool) -> egui::Response {
    let (fill, color) = if on { (theme::SIDE_COLORS[side], Color32::BLACK) }
        else { (Color32::from_gray(54), if enabled { theme::TEXT } else { theme::TEXT_DIM }) };
    let mut button = egui::Button::new(RichText::new(SIDES[side]).color(color)).fill(fill);
    if wanted { button = button.stroke(Stroke::new(1.0_f32, theme::WARN)); }
    // A child of its own rectangle leaves the place of the next line alone.
    let mut cell = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect)
        .layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)));
    if !enabled { cell.disable(); }
    let response = cell.add(button);
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(1.0), 3.0, Stroke::new(1.5_f32, Color32::WHITE));
    }
    response
}

/// `Everyone` or `This person`, side by side, the lit one is the table on screen.
fn owner_button(ui: &mut Ui, id: Id, rect: Rect, text: &str, on: bool, enabled: bool) -> egui::Response {
    let fill = if on { theme::STATUS_BG } else { Color32::from_gray(54) };
    let color = if on { Color32::WHITE } else if enabled { theme::TEXT } else { theme::TEXT_DIM };
    let mut cell = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect)
        .layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)));
    if !enabled { cell.disable(); }
    cell.add(egui::Button::new(RichText::new(text).color(color)).fill(fill))
}

fn plural(n: usize, one: &str, many: &str) -> String { format!("{n} {}", if n == 1 { one } else { many }) }

/// Why some muscles have no color, and what to do.
fn two_devices(here: &BTreeSet<String>, person: &BTreeSet<String>, who: Option<&str>, identical: bool) -> Option<String> {
    let ids = if here.is_empty() { person } else { here };
    let first = Row::of(ids.first()?);
    if identical {
        return Some("Identical devices share one table. Give them different names before recording again.".into());
    }
    let what = if ids.len() > 1 { format!("{} muscles are", ids.len()) }
        else { format!("{} {} is", first.text(), first.side.map_or("", |s| SIDES[s])) };
    let whose = who.filter(|_| here.is_empty()).map(|who| format!("For {who}, ")).unwrap_or_default();
    Some(format!("{whose}{what} on two devices and has no color. Clear one of the two."))
}

/// "BB, CC", the rest counted.
fn listed(people: &[&str]) -> String {
    let more = people.len().saturating_sub(3);
    let names = people[..people.len() - more].join(", ");
    if more == 0 { names } else { format!("{names} and {more} more") }
}

/// The rectangles of one table line.
fn line(ui: &mut Ui) -> [Rect; 5] {
    let width = WIDTHS.iter().sum::<f32>() + GAP * 3.0 + 4.0;
    let (row, _) = ui.allocate_exact_size(vec2(width, ROW_H), egui::Sense::hover());
    let mut x = row.left();
    std::array::from_fn(|i| {
        let rect = Rect::from_min_size(egui::pos2(x, row.top()), vec2(WIDTHS[i], ROW_H));
        x = rect.right() + if i == 3 { 4.0 } else { GAP };
        rect
    })
}

fn put_text(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, text, FontId::proportional(13.0), color);
}

/// The list under (or over) the field. Returns the clicked line.
fn suggestions(ui: &Ui, id: Id, field: &egui::Response, hits: &[Hit], typing: &mut Typing, moved: bool) -> Option<usize> {
    let hint = if hits.is_empty() { Some("Not found. Type a name like tibialis.") }
        else if typing.changed && typing.marked.is_none() && hits.iter().any(|h| h.taken.is_none() && h.muscle.is_some()) {
            Some("Press the Down key to choose.")
        } else { None };
    let height = 20.0 * (hits.len().min(LIST_ROWS) + usize::from(hint.is_some())) as f32 + 12.0;
    let place = if field.rect.bottom() + height > ui.ctx().screen_rect().bottom() { egui::AboveOrBelow::Above }
        else { egui::AboveOrBelow::Below };
    let mut clicked = None;
    egui::popup::popup_above_or_below_widget(ui, id, field, place, egui::popup::PopupCloseBehavior::IgnoreClicks, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let pointing = ui.input(|i| i.pointer.is_moving());
        egui::ScrollArea::vertical().max_height(20.0 * LIST_ROWS as f32).show(ui, |ui| {
            for (n, hit) in hits.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0),
                    // Tab goes to the L button of the row, not into the list.
                    egui::Sense { click: true, drag: false, focusable: false });
                let free = hit.taken.is_none();
                if free && response.hovered() && pointing { typing.marked = Some(n); }
                if typing.marked == Some(n) {
                    ui.painter().rect_filled(rect, 0.0, theme::PICKED_ROW);
                    if moved { ui.scroll_to_rect(rect, None); }
                }
                let inside = rect.shrink2(vec2(6.0, 0.0));
                let right = hit.taken.as_deref().or(hit.muscle.map(|m| m.group)).unwrap_or_default();
                let font = FontId::proportional(12.0);
                let end = ui.painter().text(inside.right_center(), Align2::RIGHT_CENTER, right, font, theme::TEXT_DIM);
                let color = if free && hit.muscle.is_some() { theme::TEXT } else { theme::TEXT_DIM };
                let mut name = inside;
                name.max.x = end.left() - 6.0;
                ui.painter().with_clip_rect(name).text(name.left_center(), Align2::LEFT_CENTER,
                    hit.muscle.map_or("Clear this row", |m| m.name), FontId::proportional(13.0), color);
                // On the press: egui takes the keyboard from the field right then, and the list goes with it.
                if free && response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) { clicked = Some(n); }
            }
        });
        if let Some(hint) = hint {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), egui::Sense::hover());
            put_text(ui, rect.shrink2(vec2(6.0, 0.0)), hint, theme::TEXT_DIM);
        }
    });
    clicked
}

struct Fields<'a> {
    key: Id,
    names: &'a BTreeMap<usize, String>,
    all: Option<usize>,
}

/// The muscle field of one row and its list.
#[allow(clippy::too_many_arguments)]
fn muscle_cell(ui: &mut Ui, rect: Rect, f: &Fields<'_>, ch: usize, sheet: &mut Sheet, typing: &mut Option<Typing>,
    source: &mut Option<ActionSource>, after_press: &mut Option<usize>) {
    let id = muscle_id(f.key, ch);
    let list = id.with("list");
    let shown = sheet.rows[ch].text().to_owned();
    let focused = ui.is_enabled() && ui.memory(|m| m.has_focus(id));
    let known = typing.take_if(|t| t.channel == ch);
    // Typing replaces the whole name.
    if focused && known.is_none() { select_all(ui.ctx(), id, &shown); }
    let mut mine = known.unwrap_or(Typing { channel: ch, text: shown.clone(), changed: false, open: false, marked: None });
    let later = split_enter(ui, focused);
    let (mut down, mut up, mut tab) = (false, false, false);
    if focused {
        ui.input_mut(|i| {
            down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
            up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
            tab = i.key_pressed(Key::Tab);
        });
    }
    let hint = if focused { "Type a muscle name" } else { "No muscle" };
    let field = ui.put(rect, TextEdit::singleline(&mut mine.text).id(id).char_limit(64)
        .hint_text(RichText::new(hint).color(theme::TEXT_DIM)));
    if field.gained_focus() {
        field.scroll_to_me(None);
        if !focused { select_all(ui.ctx(), id, &shown); }
    }
    if field.changed() { (mine.changed, mine.open) = (true, true); }
    if field.clicked() && !mine.changed {
        select_all(ui.ctx(), id, &shown);
        mine.open = true;
    }
    mine.open |= down || up;

    let side = sheet.side_for(ch, f.all);
    let mut hits: Vec<Hit> = Vec::new();
    if mine.open {
        hits.extend(search::find(if mine.changed { &mine.text } else { "" }).into_iter()
            .map(|m| Hit { muscle: Some(m), taken: sheet.taken(ch, m.id, side) }));
        if sheet.rows[ch].muscle.is_some() && !hits.is_empty() { hits.push(Hit { muscle: None, taken: None }); }
        if field.changed() {
            let short = f.names.get(&ch).map_or("", String::as_str);
            mine.marked = hits.iter().position(|h| h.taken.is_none() && h.muscle.is_some())
                .filter(|_| search::clear_enough(&mine.text, short));
        }
        let free = |n: &usize| hits[*n].taken.is_none();
        if down { mine.marked = (mine.marked.map_or(0, |n| n + 1)..hits.len()).find(free).or(mine.marked); }
        if up { mine.marked = (0..mine.marked.unwrap_or(0)).rev().find(free).or(mine.marked); }
        if !ui.memory(|m| m.is_popup_open(list)) { ui.memory_mut(|m| m.open_popup(list)); }
        ui.data_mut(|d| d.insert_temp(table_id().with("list"), Some(list)));
    }
    let clicked = if mine.open { suggestions(ui, list, &field, &hits, &mut mine, down || up) } else { None };

    // A half-typed name decides nothing: only Enter, Tab or a click on a marked line does, or the whole name.
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let mut left = field.lost_focus() && clicked.is_none();
    if left && mine.open && ui.input(|i| i.pointer.any_pressed()) {
        // The scroll bar of the list keeps the field.
        let inside = ui.memory(|m| m.area_rect(list)).zip(ui.input(|i| i.pointer.interact_pos())).is_some_and(|(r, p)| r.contains(p));
        if inside {
            ui.memory_mut(|m| m.request_focus(id));
            left = false;
        }
    }
    let emptied = mine.changed && mine.text.trim().is_empty();
    let marked = mine.marked.filter(|_| mine.open);
    let choice: Option<Option<&'static Muscle>> = if escape { None }
        else if let Some(n) = clicked.or(marked.filter(|_| later.is_some() || (left && tab))) { Some(hits[n].muscle) }
        else if emptied && (later.is_some() || left) { Some(None) }
        else if left && mine.changed {
            hits.iter().find(|h| h.taken.is_none() && h.muscle.is_some_and(|m| m.name.eq_ignore_ascii_case(mine.text.trim())))
                .map(|h| h.muscle)
        } else { None };
    if let Some(muscle) = choice {
        let row = Row { muscle: muscle.map(|m| m.id.to_owned()), side: muscle.and(side) };
        if row != sheet.rows[ch] {
            sheet.rows[ch] = row;
            *source = Some(if later.is_some() { ActionSource::user(By::Keyboard, Some(Via::TextField)) }
                else if clicked.is_some() { ActionSource::user(By::Mouse, Some(Via::TextField)) }
                else { text_source(&field) });
        }
    }
    // Enter on a name that found nothing stays, so that the list can say why.
    let done = choice.is_some() || (later.is_some() && !mine.changed);
    if done || left {
        if ui.memory(|m| m.is_popup_open(list)) { close_list(ui.ctx()); }
        if done && (later.is_some() || clicked.is_some()) {
            ui.memory_mut(|m| m.surrender_focus(id));
            if ch + 1 < sheet.rows.len() {
                match later {
                    Some(later) => hand_over(ui, muscle_id(f.key, ch + 1), sheet.rows[ch + 1].text(), later),
                    // egui would take the keyboard again from a field drawn during this press.
                    None => *after_press = Some(ch + 1),
                }
            }
        }
    } else if ui.memory(|m| m.has_focus(id)) {
        *typing = Some(mine);
    }
}

/// What was done, and whether names or muscles were saved.
pub fn show(ui: &mut Ui, table: Table<'_>) -> (Option<ActionSource>, bool) {
    let _timing = crate::platform::bench_timing::enabled().then(|| crate::platform::bench_timing::span("settings.channel_table"));
    let Table { mut devices, file, person, names, bindings } = table;
    let (mut source, mut saved) = (None, false);
    for (title, channels) in names.iter() {
        let count = channels.keys().max().map_or(0, |n| n + 1);
        match devices.iter_mut().find(|d| &d.title == title) {
            // The device of the file knows how many channels it has.
            Some(device) => if device.signature.is_none() { device.channels = device.channels.max(count); },
            None => devices.push(Device { title: title.clone(), caption: title.clone(), channels: count, signature: None }),
        }
    }
    // Two devices alike in everything have one table.
    let all_devices: Vec<_> = devices.iter().filter_map(|d| d.signature.clone()).collect();
    let mut picks: Vec<Pick> = Vec::new();
    devices.retain(|d| { let new = !picks.contains(&d.pick()); picks.push(d.pick()); new });
    ui.separator();
    // The link in the Anatomy panel brings the table into view. The window needs a few frames to know its size.
    let asked = Id::new(crate::anatomy::panel::OPEN_CHANNELS);
    let arriving = ui.data(|d| d.get_temp::<u8>(asked)).filter(|_| ui.is_visible());
    if arriving.is_some() {
        ui.scroll_to_cursor_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
    }
    ui.strong("Channels");
    let mut editor = ui.data_mut(|d| d.get_temp::<Editor>(editor_id()).unwrap_or_default());
    if devices.is_empty() {
        ui.data_mut(|d| d.remove::<u8>(asked));
        ui.label("Open a file with analog devices");
        editor.leave(ui.ctx());
        editor.hold(ui);
        ui.data_mut(|d| d.insert_temp(editor_id(), editor));
        return (None, false);
    }
    let whose = Who::of(file, person.as_deref());
    editor.file_shown(devices.iter().filter_map(|d| d.signature.as_ref()), &whose);
    let known = devices.iter().position(|d| editor.selected.get(&file) == Some(&d.pick()));
    let other_file = editor.at.as_ref().is_some_and(|(key, _)| key.file != file);
    // Fall back to the largest device. Loading an incomplete list must not replace a deliberate choice.
    let mut selected = known.filter(|&i| devices[i].signature.is_some() || !(other_file || arriving == Some(3))).unwrap_or_else(||
        (0..devices.len()).rev().max_by_key(|&i| (devices[i].signature.is_some(), devices[i].channels)).unwrap());
    ui.label(RichText::new("The file has only channel numbers. Set the name, muscle and side of each one.").color(theme::TEXT_DIM));
    ui.label(RichText::new("Do this once. The viewer remembers it for this device.").color(theme::TEXT_DIM));
    ui.add_space(4.0);

    let top = line(ui);
    let combo = Rect::from_min_max(top[0].min, egui::pos2(top[1].right() + 84.0, top[0].bottom()));
    let captions = captions(&devices);
    let initial = selected;
    let mut place = ui.new_child(egui::UiBuilder::new().id_salt("channel_device").max_rect(combo));
    egui::ComboBox::from_id_salt("channel_device").width(combo.width()).selected_text(&captions[selected]).truncate().show_ui(&mut place, |ui| {
        // A press on a device of the last file picks none of this one.
        ui.push_id((file, &whose), |ui| for (i, caption) in captions.iter().enumerate() { ui.selectable_value(&mut selected, i, caption); });
    });
    let pick = devices[selected].pick();
    if initial != selected || known.is_some_and(|i| i != selected) {
        editor.selected.insert(file, pick.clone());
    }
    let Device { title: device, channels: count, signature, .. } = devices.swap_remove(selected);
    let who = person.as_deref();

    // Another file, device or person, or Settings opened again: a new visit.
    let pass = ui.ctx().cumulative_pass_nr();
    let mut key = TableKey { file, device: pick.clone(), who: whose.clone(), owner: None };
    let same = editor.at.as_ref().is_some_and(|(k, _)| (k.file, &k.device, &k.who) == (key.file, &key.device, &key.who));
    if !same || pass > editor.pass + 1 { editor.visit = Visit::default(); }
    key.owner = signature.as_ref().and_then(|s| editor.owner(bindings, s, &whose));
    if pass > editor.pass + 1 || editor.at.as_ref().is_none_or(|(k, _)| *k != key) { editor.leave(ui.ctx()); }
    editor.pass = pass;

    if let Some(signature) = &signature {
        let person_at = Rect::from_min_max(egui::pos2(top[4].right() - 86.0, top[0].top()), top[4].max);
        let everyone_at = person_at.translate(vec2(-78.0, 0.0)).with_max_x(person_at.left() - 2.0);
        ui.painter().text(egui::pos2(everyone_at.left() - GAP, top[0].center().y), Align2::RIGHT_CENTER, "Table for",
            FontId::proportional(13.0), theme::TEXT);
        let mut pressed = None;
        for (owner, rect, text) in [(Owner::Everyone, everyone_at, "Everyone"), (Owner::Person, person_at, "This person")] {
            let id = key.id().with(("owner", owner));
            let button = owner_button(ui, id, rect, text, key.owner == Some(owner), owner == Owner::Everyone || who.is_some())
                .on_hover_text(match (owner, who) {
                    (Owner::Person, Some(who)) => format!("{who}, from the name of the file"),
                    _ => "Every person measured with this device".into(),
                }).on_disabled_hover_text("The name of the file has no person code");
            if button.clicked() { pressed = Some(owner); }
        }
        if let Some(owner) = pressed {
            editor.visit.chosen = pressed;
            if key.owner != pressed { editor.leave(ui.ctx()); }
            key.owner = Some(owner);
        }
        // What a change will reach, before it is made.
        let people: Vec<&str> = bindings.people(signature).collect();
        let text = match (key.owner, who) {
            (Some(Owner::Person), Some(who)) => format!("A change is only for {who}. Short names are for everyone."),
            (Some(_), _) if people.is_empty() => "A change is for everyone, in every file from this device.".to_owned(),
            (Some(_), _) => format!("A change is for everyone. {} rows of their own: {}.",
                plural(people.len(), "person keeps", "people keep"), listed(&people)),
            (None, _) => "The name of this file has no person code. Press Everyone to change the table.".to_owned(),
        };
        ui.label(RichText::new(text).color(if key.owner.is_some() { theme::TEXT } else { theme::WARN }));
    }

    // Rows as saved, and over them what is still incomplete.
    let (owner, base) = (key.owner, key.id());
    editor.at = Some((key, count));
    let reader = who.filter(|_| owner == Some(Owner::Person));
    let before = signature.as_ref().map(|s| bindings.get(s, reader)).unwrap_or_default();
    let mut sheet = Sheet {
        rows: vec![Row::default(); count],
        elsewhere: devices.iter().filter_map(|d| d.signature.as_ref()).filter(|s| Some(*s) != signature.as_ref())
            .flat_map(|s| bindings.get(s, reader)).map(|a| a.structure_id).collect(),
    };
    for a in &before { if let Some(row) = sheet.rows.get_mut(a.channel) { *row = Row::of(&a.structure_id); } }
    let here: Option<Place> = signature.clone().zip(owner).map(|(s, owner)| (s, whose.clone(), owner));
    for (ch, half) in here.as_ref().and_then(|p| editor.half.get(p)).into_iter().flatten() {
        if let Some(row) = sheet.rows.get_mut(*ch).filter(|row| row.muscle.is_none()) { *row = half.clone(); }
    }
    // Only an empty table can have an explicit header choice independent of its rows.
    if let Some(place) = &here {
        if sheet.rows.iter().any(|r| r.muscle.is_some()) { editor.all.remove(place); }
    }
    let all = here.as_ref().and_then(|p| editor.all.get(p)).copied();
    // A muscle on two devices of this file, in the table on screen or in the one this person's colors use.
    let file_devices = || all_devices.iter().map(Arc::as_ref);
    let (twice_here, twice) = (bindings.twice(file_devices(), reader), bindings.twice(file_devices(), who));

    let head = line(ui);
    for (rect, text) in head.into_iter().zip(["Channel", "Short name", "Muscle"]) {
        if signature.is_some() || rect.left() < head[2].left() { put_text(ui, rect, text, theme::TEXT_DIM); }
    }
    if signature.is_some() {
        let missing = sheet.sideless() > 0;
        ui.painter().text(egui::pos2(head[3].left() - GAP, head[3].center().y), Align2::RIGHT_CENTER, "Side for all",
            FontId::proportional(13.0), theme::TEXT);
        let any = sheet.rows.iter().any(|r| r.muscle.is_some());
        let shown = if any { sheet.common_side() } else { all };
        for side in 0..2 {
            let fits = sheet.fits_side(side);
            let button = side_button(ui, base.with(("all", side)), head[3 + side], side, shown == Some(side), missing, fits && here.is_some())
                .on_hover_text(["All muscles are on the left side", "All muscles are on the right side"][side])
                .on_disabled_hover_text(if here.is_some() { "The same muscle is on both sides. Set each row." } else { "Press Everyone first" });
            if let Some(here) = here.as_ref().filter(|_| button.clicked()) {
                source = Some(widget_source(&button, Via::Button));
                sheet.set_all(side);
                if !any { editor.all.insert(here.clone(), side); }
            }
        }
    }

    let texts_before = names.get(&device).cloned().unwrap_or_default();
    let mut texts = texts_before.clone();
    if arriving == Some(1) && before.is_empty() && here.is_some() {
        ui.memory_mut(|m| m.request_focus(muscle_id(base, 0)));
    }
    if let Some(ch) = editor.after_press.take() { ui.memory_mut(|m| m.request_focus(muscle_id(base, ch))); }
    for ch in 0..count {
        let cells = line(ui);
        let own = signature.as_ref().zip(reader).and_then(|(s, who)| bindings.own(s, who)).is_some_and(|own| own.contains_key(&ch));
        let double = sheet.rows[ch].id().is_some_and(|id| twice.contains(&id) || twice_here.contains(&id));
        put_text(ui, cells[0].translate(vec2(4.0, 0.0)), &ch.to_string(), if double { theme::WARN } else if own { theme::ACCENT } else { theme::TEXT });
        if let Some(signature) = &signature {
            let number = ui.interact(cells[0], base.with(("channel", ch)), egui::Sense::hover());
            if number.hovered() {
                let mut about = format!("{} in the file", signature.channels[ch].name);
                if let Some(who) = who.filter(|_| own) {
                    let everyone = bindings.get(signature, None).into_iter().find(|a| a.channel == ch).map(|a| Row::of(&a.structure_id));
                    let everyone = everyone.map_or("no muscle".into(), |r| format!("{}, {}", r.text(), r.side.map_or("", |s| SIDES[s])));
                    about = format!("{about}\nOnly for {who}. Everyone's table: {everyone}");
                }
                if double { about.push_str("\nThis muscle is on another device too, so it has no color"); }
                number.on_hover_text(about);
            }
        }
        // The short name: Enter or leaving the field keeps it, Esc puts the old one back.
        let id = name_id(base, ch);
        let current = texts.get(&ch).cloned().unwrap_or_default();
        let draft = editor.drafts.entry(ch).or_insert_with(|| current.clone());
        let later = split_enter(ui, ui.memory(|m| m.has_focus(id)));
        let field = ui.put(cells[1], TextEdit::singleline(draft).id(id).char_limit(64));
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            *draft = current;
        } else if later.is_some() || field.lost_focus() {
            let value = draft.trim().to_owned();
            if current != value {
                source = Some(if later.is_some() { ActionSource::user(By::Keyboard, Some(Via::TextField)) } else { text_source(&field) });
            }
            if value.is_empty() { texts.remove(&ch); } else { texts.insert(ch, value.clone()); }
            *draft = value;
            if let Some(later) = later {
                ui.memory_mut(|m| m.surrender_focus(id));
                if ch + 1 < count {
                    let next = texts.get(&(ch + 1)).cloned().unwrap_or_default();
                    hand_over(ui, name_id(base, ch + 1), &next, later);
                }
            }
        } else if !field.has_focus() {
            *draft = current;
        }
        if signature.is_none() { continue; }
        let fields = Fields { key: base, names: &texts, all };
        if here.is_some() {
            muscle_cell(ui, cells[2], &fields, ch, &mut sheet, &mut editor.typing, &mut source, &mut editor.after_press);
        } else {
            put_text(ui, cells[2].translate(vec2(4.0, 0.0)), if before.is_empty() { "No muscle" } else { sheet.rows[ch].text() }, theme::TEXT_DIM);
        }
        if double && ui.memory(|m| !m.has_focus(muscle_id(base, ch))) {
            let font = FontId::proportional(12.0);
            let words = ui.fonts(|f| f.layout_no_wrap("on two devices".into(), font, theme::WARN));
            let name = ui.fonts(|f| f.layout_no_wrap(sheet.rows[ch].text().into(), FontId::proportional(13.0), theme::WARN)).size().x;
            if name + words.size().x + 16.0 < cells[2].width() {
                ui.painter().galley(cells[2].right_center() - vec2(words.size().x + 6.0, words.size().y / 2.0), words, theme::WARN);
            }
        }
        for side in 0..2 {
            let row = &sheet.rows[ch];
            let used = row.muscle.as_deref().and_then(|m| sheet.taken(ch, m, Some(side)));
            let wanted = row.muscle.is_some() && row.side.is_none();
            let id = base.with(("side", ch, side));
            let button = side_button(ui, id, cells[3 + side], side, row.side == Some(side), wanted, used.is_none() && here.is_some())
                .on_disabled_hover_text(used.map_or("Press Everyone first".into(), |used| format!("This side is {used}")));
            if button.clicked() {
                source = Some(widget_source(&button, Via::Button));
                sheet.rows[ch].side = Some(side);
            }
        }
    }
    if texts != texts_before {
        saved = true;
        if texts.is_empty() { names.remove(&device); } else { names.insert(device.clone(), texts); }
    }

    ui.add_space(4.0);
    if let (Some(signature), Some(here)) = (&signature, &here) {
        let rows = sheet.assignments();
        if !rows.is_empty() { editor.all.remove(here); }
        if rows != before {
            let first = reader.is_none() && editor.is_first(bindings, signature, &whose);
            match bindings.save(signature.as_ref().clone(), reader, rows) {
                Ok(()) => {
                    saved = true;
                    if first {
                        editor.first.entry(signature.clone()).or_insert_with(|| First { who: whose.clone(), saved: Vec::new() })
                            .saved.push(bindings.get(signature, None));
                    }
                }
                Err(reason) => { ui.label(RichText::new(reason).color(theme::WARN)); }
            }
        }
        let half: BTreeMap<_, _> = sheet.rows.iter().enumerate().filter(|(_, r)| r.muscle.is_some() != r.side.is_some())
            .map(|(ch, r)| (ch, r.clone())).collect();
        if half.is_empty() { editor.half.remove(here); } else { editor.half.insert(here.clone(), half); }

        let sideless = sheet.sideless();
        let own = reader.and_then(|who| bindings.own(signature, who)).map_or(0, |own| own.len());
        let (text, color) = if sideless > 0 {
            (format!("{} a side. Press L or R.", plural(sideless, "channel needs", "channels need")), theme::WARN)
        } else {
            (match (reader, bindings.get(signature, reader).is_empty()) {
                (Some(who), _) if own > 0 => format!("{} only for {who}, with a blue number. The others follow everyone's table.", plural(own, "row is", "rows are")),
                (_, true) => "Type a muscle name, then press Enter.".to_owned(),
                (Some(_), _) => "All rows follow everyone's table.".to_owned(),
                (None, _) => "Saved for every file from this device.".to_owned(),
            }, theme::TEXT_DIM)
        };
        ui.label(RichText::new(text).color(color));
        let identical = all_devices.iter().enumerate().any(|(i, sig)| all_devices[..i].contains(sig)
            && [reader, who].into_iter().any(|p| !bindings.get(sig, p).is_empty()));
        if let Some(text) = two_devices(&twice_here, &twice, who, identical) { ui.label(RichText::new(text).color(theme::WARN)); }
    } else if signature.is_none() {
        ui.label(RichText::new("Open a file from this device to set its muscles.").color(theme::TEXT_DIM));
    }
    editor.hold(ui);
    ui.push_id(base, |ui| ui.horizontal(|ui| {
        if let Some((signature, who)) = signature.as_ref().zip(reader) {
            let own = bindings.own(signature, who).is_some();
            let back = ui.add_enabled(own, egui::Button::new("Back to everyone's table"))
                .on_hover_text(format!("Drop the rows that are only for {who}"));
            if back.clicked() {
                source = Some(widget_source(&back, Via::Button));
                bindings.follow(signature, who);
                if let Some(place) = &here {
                    editor.all.remove(place);
                    editor.half.remove(place);
                }
                saved = true;
            }
        } else if signature.is_none() || here.is_some() {
            let reset = ui.button(if signature.is_some() { "Reset for everyone" } else { "Reset" })
                .on_hover_text(if signature.is_some() { "Clear the short names and everyone's muscles of this device" } else { "Clear the short names of this device" });
            if reset.clicked() {
                source = Some(widget_source(&reset, Via::Button));
                saved |= names.contains_key(&device) || !before.is_empty();
                if let Some(names) = names.get_mut(&device) { names.retain(|ch, _| *ch >= count); }
                names.retain(|_, names| !names.is_empty());
                editor.drafts.clear();
                if let Some((signature, here)) = signature.as_ref().zip(here.as_ref()) {
                    editor.half.remove(here);
                    editor.all.remove(here);
                    let _ = bindings.save(signature.as_ref().clone(), None, Vec::new());
                }
            }
        }
    }));
    if let Some(left) = arriving {
        ui.data_mut(|d| if left > 1 { d.insert_temp(asked, left - 1); } else { d.remove::<u8>(asked); });
        ui.ctx().request_repaint();
    }
    if editor.after_press.is_some() { ui.ctx().request_repaint(); }
    ui.data_mut(|d| d.insert_temp(editor_id(), editor));
    (source, saved)
}
