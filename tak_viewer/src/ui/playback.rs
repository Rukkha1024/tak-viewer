//! Playback bar, one under each 3D view: timeline with the Comment band, buttons, frame and speed
//! boxes, and the strip of Comment types over it. After the control deck of Motive 3's Edit mode.
use super::theme;
use super::action_queue::{seek_from, view_source, widget_source, text_source};
use crate::model::action_source::{ActionSource, Via};
use eframe::egui::{self, pos2, vec2, Align2, FontId, Id, Rect, RichText, Sense, Stroke, Ui};
use tak_core::comments::Comments;
use tak_core::frame_ranges::ordered_range;
use tak_core::playback::Playback;
use tak_core::view_data::ViewData;

/// Height of the seek zone of a timeline (top part): ticks, played part, red marks, the
/// selected marker's gaps, the current-frame line. A press or a drag here moves the frame.
pub const SEEK_H: f32 = 28.0;
/// Height of the band strip right under the seek zone, in the same row: a drag here picks a
/// frame range, a plain click clears it (later the Comment blocks go here). One constant so it
/// is easy to tune after the user's try (v0.13.0, agent's choice).
pub const BAND_H: f32 = 12.0;
/// Height of the timeline of a playback bar: seek zone + band strip.
pub const TIMELINE_H: f32 = SEEK_H + BAND_H;
/// Frames of a timeline run from this far right of its left edge to this far left of its
/// right edge (both zones, so a range lines up with the ticks).
const TIMELINE_PAD: f32 = 6.0;
/// Hover text of the band strip.
const BAND_TIP: &str = concat!("Drag to pick a range. Click or press Esc to clear.\nV / B sets the yellow start / end to this frame. [ / ] sets the green range.\nF sets the green range to the yellow one. Shift+F sets it to the whole file.\nTap M to add a Comment for the range and picked markers.\nHold M during play to mark those frames.\nRight-click a Comment to delete it. ", command_key!(), "+Z / ", command_key!(), "+Y undo / redo.");
/// A comment block is at least this wide (a one-frame comment stays visible and clickable).
pub const BLOCK_MIN_W: f32 = 4.0;
/// Text on a comment block (dark on orange).
const BLOCK_FONT: f32 = 9.0;
pub const TRANSPORT_TOP: f32 = 4.0 + TIMELINE_H + super::working_range::STRIP_H + 3.0;
/// Height of a view's playback bar, including the working-range strip and controls.
const INLINE_DECK_H: f32 = TRANSPORT_TOP + 24.0 + 4.0;
pub const DECK_H: f32 = INLINE_DECK_H + 3.0 + super::working_range::FIELDS_H;
const INLINE_WORKING_FIELDS_MIN: f32 = 900.0;

fn inline_working_fields(width: f32, pb: &Playback) -> bool {
    let digits = pb.first.unsigned_abs().max(pb.last.unsigned_abs()).max(1).ilog10()
        + 1 + u32::from(pb.first < 0);
    width >= INLINE_WORKING_FIELDS_MIN + 32.0 * digits.saturating_sub(6) as f32
}

pub fn deck_height(width: f32, pb: &Playback) -> f32 {
    if inline_working_fields(width, pb) { INLINE_DECK_H } else { DECK_H }
}
/// Key of a view's playback bar rectangle in the last drawn frame (`egui` temp data).
pub fn deck_rect_id(slot: usize) -> Id { Id::new(("view_deck_rect", slot)) }
/// From this bar width on every button is in the row (wide bar). Narrower bars keep
/// −1 · play · +1 · frame · speed and put the rest in the ⋯ menu. The `Comment` button at the
/// right end of the wide row needs about 90 pt, and 5-digit frame numbers widen the frame and
/// time fields.
pub const WIDE_DECK_MIN: f32 = 700.0;

pub fn deck_is_wide(width: f32) -> bool {
    width >= WIDE_DECK_MIN
}

/// Red occlusion marks of a timeline, one value per pixel column. Made again only when the
/// file or the width changes, so the work of one frame does not grow with the file length.
#[derive(Default)]
pub struct HeatCache {
    key: (usize, usize),
    cols: Vec<f32>,
}

impl HeatCache {
    pub fn get(&mut self, occlusion: &[f32], file_id: usize, cols: usize) -> &[f32] {
        if self.key != (file_id, cols) || self.cols.len() != cols {
            self.key = (file_id, cols);
            self.cols = heat_columns(occlusion, cols);
        }
        &self.cols
    }
}

/// One comment's block in the band strip: its x span and its texts (long: `<number> <first marker>`
/// and ` +N` for more markers; short: the number). The number is the shown one, not the ID.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: u64,
    pub x0: f32,
    pub x1: f32,
    pub label: String,
    pub short: String,
    /// Its row in the band and the number of rows of its group of overlapping blocks
    /// (`band_rows`): 0 of 1 = the full height as before; otherwise the band's height is shared.
    pub row: u8,
    pub rows: u8,
}

/// At most this many rows in the band where blocks overlap; further ones share the
/// last row (the one drawn later on top there).
pub const BAND_ROWS: u8 = 3;

/// Rows of overlapping blocks in the band, one (row, rows) per item of
/// `items` = (start frame, id, x0, x1). Blocks overlap when their drawn spans do (so a one-frame
/// block widened to `BLOCK_MIN_W` counts by its drawn width). Going by start frame, then id, each
/// block takes the first row free at its x (row 0 = top), else the last of `BAND_ROWS`; a group
/// of blocks that overlap one another in a chain shares the band's height by the rows it uses,
/// and a block keeps one height for its whole length. A block that overlaps no other: (0, 1).
/// A new Comment that overlaps none of a group leaves that group's rows as they were.
fn band_rows(items: &[(i64, u64, f32, f32)]) -> Vec<(u8, u8)> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| (items[i].0, items[i].1));
    let mut out = vec![(0u8, 1u8); items.len()];
    let mut group: Vec<usize> = Vec::new();
    let mut reach = f32::NEG_INFINITY;
    let mut ends = [f32::NEG_INFINITY; BAND_ROWS as usize];
    let close = |group: &mut Vec<usize>, out: &mut Vec<(u8, u8)>| {
        let rows = group.iter().map(|&i| out[i].0 + 1).max().unwrap_or(1);
        for i in group.drain(..) {
            out[i].1 = rows;
        }
    };
    for i in order {
        let (_, _, x0, x1) = items[i];
        if x0 >= reach {
            close(&mut group, &mut out);
            ends = [f32::NEG_INFINITY; BAND_ROWS as usize];
            reach = f32::NEG_INFINITY;
        }
        let row = (0..BAND_ROWS as usize).find(|&r| ends[r] <= x0).unwrap_or(BAND_ROWS as usize - 1);
        ends[row] = ends[row].max(x1);
        reach = reach.max(x1);
        out[i].0 = row as u8;
        group.push(i);
    }
    close(&mut group, &mut out);
    out
}

/// A block's rect in the band strip `band`, x from `x0` to `x1`, at its row (`Block::row` of
/// `Block::rows`); the full height 1 pt in from the band's edges when it overlaps nothing.
pub fn block_row_rect(band: Rect, x0: f32, x1: f32, row: u8, rows: u8) -> Rect {
    let h = (band.height() - 2.0) / rows.max(1) as f32;
    let top = band.top() + 1.0 + row as f32 * h;
    Rect::from_min_max(pos2(x0, top), pos2(x1, top + h))
}

/// Comment blocks of a band strip. Made again only when the file, the comment list
/// (`Comments::revision`), the bar's place or width or the frames change, so the work of one
/// frame does not grow with the file length (as `HeatCache`).
#[derive(Default)]
pub struct BlockCache {
    key: Option<(usize, u64, u32, u32, i64, i64)>,
    blocks: Vec<Block>,
    /// How many times the blocks were laid out (tests).
    #[cfg(test)]
    pub builds: usize,
}

impl BlockCache {
    /// Blocks of `list` on a timeline whose frames `first..=last` run from `left` over `width`.
    /// In the order the comments were added (a later one is drawn on top).
    pub fn get(&mut self, list: &Comments, file_id: usize, first: i64, last: i64, left: f32, width: f32) -> &[Block] {
        let key = (file_id, list.revision(), left.to_bits(), width.to_bits(), first, last);
        if self.key != Some(key) {
            self.key = Some(key);
            self.blocks = blocks(list, first, last, left, width);
            #[cfg(test)]
            {
                self.builds += 1;
            }
        }
        &self.blocks
    }
}

/// Lay out the blocks (see `BlockCache`): x of the first frame to x of the last, at least
/// `BLOCK_MIN_W` wide around the middle; overlapping ones get rows (`band_rows`).
pub(super) fn blocks(list: &Comments, first: i64, last: i64, left: f32, width: f32) -> Vec<Block> {
    let mut out = blocks_flat(list, first, last, left, width);
    let items: Vec<(i64, u64, f32, f32)> = list.list().iter().zip(&out).map(|(c, b)| (c.start, c.id, b.x0, b.x1)).collect();
    for (b, (row, rows)) in out.iter_mut().zip(band_rows(&items)) {
        (b.row, b.rows) = (row, rows);
    }
    out
}

/// The blocks of `blocks`, all at the full height (before rows).
pub(super) fn blocks_flat(list: &Comments, first: i64, last: i64, left: f32, width: f32) -> Vec<Block> {
    list.list()
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let short = list.number_at(index).to_string();
            let (x0, x1) = block_span(c.start, c.end, first, last, left, width);
            let more = match c.markers.len() {
                0 | 1 => String::new(),
                n => format!(" +{}", n - 1),
            };
            let label = match c.markers.first() {
                Some(m) => format!("{short} {m}{more}"),
                None => short.clone(),
            };
            Block { id: c.id, x0, x1, label, short, row: 0, rows: 1 }
        })
        .collect()
}

/// x span of a block of frames `start..=end`: at least `BLOCK_MIN_W` wide around the middle.
fn block_span(start: i64, end: i64, first: i64, last: i64, left: f32, width: f32) -> (f32, f32) {
    let (x0, x1) = (x_of_frame(start, first, last, left, width), x_of_frame(end, first, last, left, width));
    if x1 - x0 < BLOCK_MIN_W {
        let m = (x0 + x1) / 2.0;
        (m - BLOCK_MIN_W / 2.0, m + BLOCK_MIN_W / 2.0)
    } else {
        (x0, x1)
    }
}

/// Largest occlusion value under each of `cols` pixel columns.
pub(super) fn heat_columns(occlusion: &[f32], cols: usize) -> Vec<f32> {
    let n = occlusion.len();
    if n == 0 {
        return vec![0.0; cols];
    }
    (0..cols)
        .map(|cx| {
            let a = ((cx as f32 / cols as f32 * n as f32) as usize).min(n - 1);
            let b = (((cx + 1) as f32 / cols as f32 * n as f32).ceil() as usize).clamp(a + 1, n);
            occlusion[a..b].iter().cloned().fold(0.0f32, f32::max)
        })
        .collect()
}

/// x of frame `f` on a timeline whose frames run from `left` (first frame) to `left + width`
/// (last frame).
pub fn x_of_frame(f: i64, first: i64, last: i64, left: f32, width: f32) -> f32 {
    let span = (last - first).max(1) as f32;
    left + (f - first) as f32 / span * width
}

/// The frame nearest to `x` on that timeline; left of it = first frame, right of it = last.
pub fn frame_at_x(x: f32, first: i64, last: i64, left: f32, width: f32) -> i64 {
    let span = (last - first).max(1) as f32;
    let t = ((x - left) / width.max(1.0)).clamp(0.0, 1.0);
    (first + (t * span).round() as i64).clamp(first, last.max(first))
}

const STRIP_FONT: f32 = 13.0;
const STRIP_BUTTON_H: f32 = 20.0;
const STRIP_PAD: f32 = 3.0;
const STRIP_GAP: f32 = 4.0;

/// Wrap full-name buttons left to right, then anchor the group above the playback bar.
pub fn type_strip_rects(ctx: &egui::Context, deck: Rect, types: &tak_core::comment_types::TypeList) -> Vec<Rect> {
    let right = deck.right() - 6.0 - STRIP_PAD;
    let available = (right - deck.left() - 6.0 - STRIP_PAD).max(1.0);
    let mut buttons = Vec::with_capacity(types.rows().len());
    let (mut x, mut y, mut width) = (0.0_f32, 0.0, 0.0_f32);
    for kind in types.names() {
        let text_width = ctx.fonts(|f| f.layout_no_wrap(kind.to_owned(), FontId::proportional(STRIP_FONT), egui::Color32::WHITE).size().x);
        let button_width = (text_width + 14.0).min(available);
        if x > 0.0 && x + button_width > available {
            x = 0.0;
            y += STRIP_BUTTON_H + STRIP_GAP;
        }
        buttons.push(Rect::from_min_size(pos2(x, y), vec2(button_width, STRIP_BUTTON_H)));
        width = width.max(x + button_width);
        x += button_width + STRIP_GAP;
    }
    let offset = vec2(right - width, deck.top() - 4.0 - STRIP_PAD - y - STRIP_BUTTON_H);
    buttons.iter_mut().for_each(|button| *button = button.translate(offset));
    buttons
}

/// The whole strip (its buttons and a small margin): clicks inside it do not close it.
pub fn type_strip_rect(buttons: &[Rect]) -> Rect {
    buttons.iter().copied().fold(Rect::NOTHING, Rect::union).expand(STRIP_PAD)
}

const NOTE_HINT: &str = "Enter = write";

/// The row over the type buttons: a short hint, or the text field.
pub fn strip_note_rect(ctx: &egui::Context, deck: Rect, buttons: &[Rect], writing: bool) -> Rect {
    let right = deck.right() - 6.0 - STRIP_PAD;
    let available = (right - deck.left() - 6.0 - STRIP_PAD).max(1.0);
    let hint = ctx.fonts(|f| f.layout_no_wrap(NOTE_HINT.to_owned(), FontId::proportional(STRIP_FONT), egui::Color32::WHITE).size().x) + 14.0;
    let width = if writing { 360.0 } else { hint }.min(available);
    let bottom = buttons.first().map_or(deck.top() - 4.0 - STRIP_PAD, |b| b.top() - STRIP_GAP);
    Rect::from_min_max(pos2(right - width, bottom - STRIP_BUTTON_H), pos2(right, bottom))
}

/// Draw that row. `typing`: the text and whether it keeps the keyboard. True = hint clicked.
pub fn strip_note(ui: &mut Ui, rect: Rect, comment: (usize, u64), typing: Option<(&mut String, bool)>) -> bool {
    let Some((text, keep)) = typing else {
        let hint = egui::Button::new(RichText::new(NOTE_HINT).size(STRIP_FONT).color(theme::TEXT_DIM))
            .frame(false).wrap_mode(egui::TextWrapMode::Truncate).min_size(rect.size());
        return ui.put(rect, hint).clicked();
    };
    let id = egui::Id::new(("strip_note", comment));
    if keep { ui.memory_mut(|m| if !m.has_focus(id) { m.request_focus(id) }); }
    let field = egui::TextEdit::singleline(text).id(id).font(FontId::proportional(STRIP_FONT))
        .margin(vec2(4.0, 1.0)).vertical_align(egui::Align::Center).hint_text("Enter = save, Esc = no text");
    ui.put(rect, field);
    false
}

pub fn type_button(kind: &str, selected: bool) -> egui::Button<'_> {
    let color = if selected { theme::TAB_TEXT_ACTIVE } else { theme::TEXT };
    egui::Button::new(RichText::new(kind).size(STRIP_FONT).color(color))
        .wrap_mode(egui::TextWrapMode::Extend)
        .selected(selected)
}

/// Draw the strip and return the clicked type.
pub fn type_strip<'a>(ui: &mut Ui, whole: Rect, buttons: &[Rect], now: &str, types: &'a tak_core::comment_types::TypeList) -> Option<(&'a str, ActionSource)> {
    ui.painter().rect_filled(whole, 4.0, theme::PANEL_BG);
    ui.painter().rect_stroke(whole, 4.0, Stroke::new(1.0_f32, theme::COMMENT));
    let mut picked = None;
    for (t, r) in types.names().zip(buttons) {
        let b = type_button(t, now == t).wrap_mode(egui::TextWrapMode::Truncate).min_size(r.size());
        let response = ui.put(*r, b);
        if response.clicked() {
            picked = Some((t, widget_source(&response, Via::Button)));
        }
    }
    picked
}

/// What a playback bar asks the app to do with comments (the app owns the file writer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckAction {
    /// `Comment` button (or its ⋯ menu item): a comment of the range and the selected markers
    /// (none is fine).
    MakeComment,
    /// Plain click on a block: go to that comment (first frame, its markers).
    GotoComment(u64),
    /// Right click on a block: delete it at once (v0.15.0; a menu with `Delete` before).
    DeleteComment(u64),
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(DeckAction) = |action| match action {
    DeckAction::MakeComment { .. } | DeckAction::GotoComment { .. } | DeckAction::DeleteComment { .. } => (),
};

/// The comment part of a view's playback bar.
pub struct CommentBar<'a> {
    pub list: &'a Comments,
    pub blocks: &'a mut BlockCache,
    /// Ok(hover text) = the `Comment` button works; Err(why not, plain Korean) = greyed out.
    pub make: Result<String, String>,
    /// Comments of this file may be deleted (its comment file can be written).
    pub can_delete: bool,
    /// `M` is held in this view since this frame: the band shows that frame to the current one
    /// as the range (instead of the picked range) until `M` goes up.
    pub held: Option<i64>,
    /// The selected comment (v0.17.1): its block gets a white edge.
    pub picked: Option<u64>,
    /// A Frames edit of the COMMENTS pane going on (v0.17.3): (comment id, start, end) as in its
    /// boxes now; that comment's block is drawn there (typed or dragged), not where it is saved.
    pub draft: Option<(u64, i64, i64)>,
}

/// What a playback bar gives back after a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeckOut {
    /// Something for the app to do with comments.
    pub action: Option<DeckAction>,
    pub action_source: Option<ActionSource>,
    pub working_range_error: Option<&'static str>,
}

/// A 3D view's playback bar, drawn in `rect` under the view: timeline (seek zone + band strip
/// with the view's comment blocks and frame `range`), then the buttons (`Comment` at the right
/// end of a wide bar, in the ⋯ menu of a narrow one). `slot` keeps the widget ids of the bars
/// apart.
#[allow(clippy::too_many_arguments)]
pub fn deck(
    ui: &mut Ui,
    rect: Rect,
    slot: usize,
    data: Option<&ViewData>,
    pb: &mut Playback,
    range: &mut Option<(i64, i64)>,
    primary: Option<usize>,
    heat: &mut HeatCache,
    file_id: usize,
    now: f64,
    mut comments: CommentBar,
    working_enabled: bool,
) -> DeckOut {
    ui.painter().rect_filled(rect, 0.0, theme::PANEL_BG_DARK);
    let inner = rect.shrink2(vec2(6.0, 4.0));
    let inline_fields = inline_working_fields(rect.width(), pb);
    let fields_id = super::working_range::fields_id(slot, file_id);
    let mut out = DeckOut::default();
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        match data {
            Some(d) => out = timeline(ui, slot, d, pb, range, primary, heat, file_id, now, &mut comments, working_enabled),
            None => {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TIMELINE_H + super::working_range::STRIP_H), Sense::hover());
                ui.painter().rect_filled(r, 2.0, theme::NAV_BG);
            }
        }
        ui.add_enabled_ui(data.is_some(), |ui| {
            ui.horizontal(|ui| {
                if inline_fields {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    ui.spacing_mut().button_padding.x = 4.0;
                }
                let make = if deck_is_wide(rect.width()) {
                    transport(ui, pb, slot, now, working_enabled, inline_fields);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let make = comment_button(ui, &comments.make);
                        if inline_fields && data.is_some() {
                            out.working_range_error = ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.add_enabled_ui(working_enabled, |ui| {
                                        super::working_range::fields(ui, fields_id, pb, now, slot)
                                    }).inner
                                },
                            ).inner;
                        }
                        make
                    }).inner
                } else {
                    transport_narrow(ui, pb, slot, now, &comments.make, working_enabled)
                };
                if let Some(source) = make {
                    out.action_source = Some(source);
                    out.action = Some(DeckAction::MakeComment);
                }
            });
        });
        if !inline_fields && data.is_some() {
            out.working_range_error = ui.add_enabled_ui(working_enabled, |ui| {
                super::working_range::fields(ui, fields_id, pb, now, slot)
            }).inner;
        }
    });
    out
}

/// Edit-mode timeline. Seek zone on top: white scrubber, red
/// occlusion marks (brighter = more labeled markers missing), selected marker's gaps as a bright
/// strip; a press or drag moves the frame. Band strip under it: the comment blocks (v0.14.0),
/// then the frame `range` above them. A drag picks the range (the frame stays; also when it
/// starts on a block), a plain click on empty band clears it, a plain click on a block goes to
/// that comment, a right click on a block deletes it (overlapping blocks have their own rows;
/// past three, the top one in the last row). While
/// `M` is held the range shown is the held one (`CommentBar::held` to the current frame).
#[allow(clippy::too_many_arguments)]
fn timeline(
    ui: &mut Ui,
    slot: usize,
    data: &ViewData,
    pb: &mut Playback,
    range: &mut Option<(i64, i64)>,
    primary: Option<usize>,
    heat: &mut HeatCache,
    file_id: usize,
    now: f64,
    comments: &mut CommentBar,
    working_enabled: bool,
) -> DeckOut {
    let (tracks, _) = ui.allocate_exact_size(vec2(ui.available_width(), TIMELINE_H + super::working_range::STRIP_H), Sense::hover());
    let mut whole = tracks;
    whole.max.y = whole.min.y + TIMELINE_H;
    let rect = Rect::from_min_size(whole.min, vec2(whole.width(), SEEK_H));
    let band = Rect::from_min_max(pos2(whole.left(), rect.bottom()), whole.max);
    super::key_focus::region(ui, band, super::key_focus::Target::PlaybackBand(slot));
    let resp = ui.interact(rect, ui.id().with(("timeline_seek", slot)), Sense::click_and_drag());
    let band_resp = ui.interact(band, ui.id().with(("timeline_band", slot)), Sense::click_and_drag()).on_hover_text(BAND_TIP);
    ui.painter().rect_filled(whole, 2.0, theme::NAV_BG);
    let bar = rect.shrink2(vec2(TIMELINE_PAD, 0.0));
    let (first, last) = (pb.first, pb.last);
    let x_of = |f: i64| x_of_frame(f, first, last, bar.left(), bar.width());
    let frame_at = |x: f32| frame_at_x(x, first, last, bar.left(), bar.width());
    // A press or drag in the seek zone moves the frame first, so everything below (a held
    // range too) is drawn at the new frame.
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let before = pb.frame;
            pb.set_frame(frame_at(pos.x), now);
            seek_from(ui.ctx(), widget_source(&resp, Via::Timeline), slot, before, pb.frame, "Timeline", resp.dragged());
        }
    }
    // Band strip: its own shade, the comment blocks, the range as a yellow dashed box with a
    // faint fill above them.
    let bp = ui.painter_at(band);
    let corner = egui::Rounding { nw: 0.0, ne: 0.0, sw: 2.0, se: 2.0 };
    bp.rect_filled(band, corner, theme::BAND_BG);
    let blocks = comments.blocks.get(comments.list, file_id, first, last, bar.left(), bar.width());
    // The comment of a Frames edit is drawn at the frames in its boxes (v0.17.3).
    let draft = comments.draft;
    let block_rect = |b: &Block| {
        let (x0, x1) = match draft {
            Some((id, s, e)) if id == b.id => block_span(s, e, first, last, bar.left(), bar.width()),
            _ => (b.x0, b.x1),
        };
        // Its row where blocks overlap; the full height otherwise, as before.
        block_row_rect(band, x0, x1, b.row, b.rows)
    };
    let font = FontId::proportional(BLOCK_FONT);
    for b in blocks {
        let r = block_rect(b);
        bp.rect_filled(r, 1.0, theme::COMMENT);
        // A thin dark edge, so neighbouring comments read apart.
        bp.rect_stroke(r, 1.0, Stroke::new(1.0_f32, theme::COMMENT_EDGE));
        // `<number> <first marker> +N` when it fits, else the number, else no text. A block sharing the
        // band's height is too low for the text: none.
        let fit = |s: &str| Some(bp.layout_no_wrap(s.to_owned(), font.clone(), theme::COMMENT_TEXT)).filter(|g| g.size().x + 4.0 <= r.width());
        if let Some(g) = fit(&b.label).or_else(|| fit(&b.short)).filter(|_| b.rows <= 1) {
            bp.galley(pos2(r.left() + 2.0, r.center().y - g.size().y / 2.0), g, theme::COMMENT_TEXT);
        }
    }
    // The selected comment's block: a white edge over the blocks (v0.17.1); 1 pt in a shared
    // row, so the low block still shows its orange.
    for b in blocks.iter().filter(|b| Some(b.id) == comments.picked) {
        let w = if b.rows <= 1 { 2.0_f32 } else { 1.0 };
        bp.rect_stroke(block_rect(b).shrink(w / 4.0), 1.0, Stroke::new(w, theme::COMMENT_PICKED));
    }
    let shown = comments.held.map(|s| ordered_range(s, pb.frame, first, last)).or(*range);
    if let Some((a, b)) = shown {
        let (mut x0, mut x1) = (x_of(a), x_of(b));
        if x1 - x0 < 3.0 {
            // A single frame (or frames closer than a few pixels) stays visible.
            let c = (x0 + x1) / 2.0;
            (x0, x1) = (c - 1.5, c + 1.5);
        }
        let r = Rect::from_min_max(pos2(x0, band.top() + 1.5), pos2(x1, band.bottom() - 1.5));
        bp.rect_filled(r, 0.0, theme::RANGE.gamma_multiply(0.18));
        let outline = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        // A dark line under the dashes, so the box also shows on top of an orange block.
        bp.rect_stroke(r, 0.0, Stroke::new(2.0_f32, theme::NAV_BG));
        bp.extend(egui::Shape::dashed_line(&outline, Stroke::new(1.0_f32, theme::RANGE), 4.0, 2.0));
    }
    // Blocks take plain clicks and right clicks (added after the band, so they are on top for
    // clicks); a drag still goes to the band below them, which only they do not sense.
    let mut action = None;
    let mut action_source = None;
    for (index, b) in blocks.iter().enumerate() {
        let r = block_rect(b);
        let block_resp = ui.interact(r, ui.id().with(("comment_block", slot, b.id)), Sense::click());
        let block_resp = block_resp.on_hover_ui(|ui| {
            // Blocks are in list order: twins with one old ID each show their own row.
            if let Some(c) = comments.list.list().get(index) {
                let frames = if c.start == c.end { format!("Frame {}", c.start) } else { format!("Frames {}–{}", c.start, c.end) };
                ui.label(RichText::new(format!("Comment {} · {}", comments.list.number_at(index), frames)).strong());
                // Its type; the band label stays the number (user decision).
                if !c.comment_type.is_empty() {
                    ui.label(format!("Type: {}", c.comment_type));
                }
                let press = if c.markers.is_empty() {
                    ui.label("This Comment has no markers.");
                    "Click to jump to the first frame"
                } else {
                    ui.label(c.markers.join(", "));
                    "Click to jump and pick this marker"
                };
                // Its note (written in the COMMENTS pane, v0.17.0); the band label stays the number.
                if !c.text.is_empty() {
                    ui.label(RichText::new(&c.text).italics());
                }
                let right = if comments.can_delete {
                    concat!("Right-click to delete. ", command_key!(), "+Z to undo.")
                } else {
                    "이 파일의 Comment는 쓸 수 없어서 지울 수도 없어요 (상태 줄에 마우스를 올려 이유를 보세요)"
                };
                ui.label(RichText::new(format!("{press} · Drag to pick a range\n{right}")).small().color(theme::TEXT_DIM));
            }
        });
        if block_resp.clicked() {
            action_source = Some(widget_source(&block_resp, Via::Timeline));
            action = Some(DeckAction::GotoComment(b.id));
        }
        // No menu: a right click deletes at once. egui gives the click to the block added last where
        // blocks overlap (only in the last row), the one drawn on top.
        if block_resp.secondary_clicked() && comments.can_delete {
            action_source = Some(widget_source(&block_resp, Via::Timeline));
            action = Some(DeckAction::DeleteComment(b.id));
        }
    }
    if band_resp.dragged() || band_resp.clicked() {
        view_source(ui.ctx(), slot, "range", None, widget_source(&band_resp, Via::Timeline));
    }
    if band_resp.dragged() {
        // From the frame under the press to the frame under the pointer; the frame stays.
        if let (Some(from), Some(to)) = (ui.input(|i| i.pointer.press_origin()), band_resp.interact_pointer_pos()) {
            *range = Some(ordered_range(frame_at(from.x), frame_at(to.x), first, last));
        }
    } else if band_resp.clicked() {
        *range = None;
    }
    // Seek zone.
    let p = ui.painter_at(rect);
    // Occlusion heat, one column per pixel.
    let cols = bar.width().max(1.0) as usize;
    for (cx, &v) in heat.get(&data.occlusion, file_id, cols).iter().enumerate() {
        if v > 0.0 {
            let c = theme::lerp(theme::NAV_GAP, theme::NAV_GAP_BRIGHT, v.sqrt());
            let x = bar.left() + cx as f32;
            p.line_segment([pos2(x, rect.top() + 12.0), pos2(x, rect.bottom() - 9.0)], Stroke::new(1.0_f32, c.gamma_multiply(0.35 + 0.65 * v.sqrt())));
        }
    }
    if let Some(m) = primary.and_then(|m| data.markers.get(m)) {
        for &(a, b) in &m.gaps {
            let r = Rect::from_min_max(pos2(x_of(a) - 0.5, rect.bottom() - 7.0), pos2(x_of(b) + 0.5, rect.bottom() - 2.0));
            p.rect_filled(r, 0.0, theme::NAV_GAP_BRIGHT);
        }
    }
    // Ticks.
    let total = pb.last - pb.first;
    // The graph's full extent runs half a frame beyond each end.
    let step = super::graph::frame_step(total as f64 + 1.0, bar.width()) as i64;
    let mut f = (pb.first + step - 1).div_euclid(step) * step;
    while f <= pb.last {
        let x = x_of(f);
        p.line_segment([pos2(x, rect.top() + 4.0), pos2(x, rect.top() + 8.0)], Stroke::new(1.0_f32, theme::TEXT_DIM));
        p.text(pos2(x + 2.0, rect.top() + 5.0), Align2::LEFT_TOP, f.to_string(), FontId::monospace(10.0), theme::TEXT_DIM);
        f += step;
    }
    // The current-frame line covers the seek zone only.
    let cx = x_of(pb.frame);
    p.line_segment([pos2(cx, rect.top()), pos2(cx, rect.bottom())], Stroke::new(2.0_f32, theme::TEXT));
    let strip = Rect::from_min_max(whole.left_bottom(), tracks.max);
    super::working_range::strip(ui, strip, Id::new(("working_range_strip", slot, file_id)), pb, now, x_of, frame_at, working_enabled, slot);
    DeckOut { action, action_source, ..DeckOut::default() }
}

/// `Comment` button at the right end of a wide bar. True when pressed.
fn comment_button(ui: &mut Ui, make: &Result<String, String>) -> Option<ActionSource> {
    let button = egui::Button::new(RichText::new("Comment").size(13.0)).shortcut_text("M").min_size(vec2(30.0, 24.0));
    let resp = ui.add_enabled(make.is_ok(), button);
    let resp = match make {
        Ok(tip) => resp.on_hover_text(tip),
        Err(why) => resp.on_disabled_hover_text(why),
    };
    pressed_even_dim(ui, &resp).then(|| widget_source(&resp, Via::Button))
}

#[cfg(test)]
#[test]
fn shown_08_frame_numbers_use_graph_spacing_at_750_points() {
    let mut take = crate::model::views::sample_take("frames.takm", &["M"]);
    take.end_frame = 1696;
    let data = ViewData::build(take);
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(750.0 + 2.0 * TIMELINE_PAD, 90.0));
    let out = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
            let mut comments = CommentBar {
                list: &Comments::default(), blocks: &mut BlockCache::default(), make: Ok(String::new()),
                can_delete: false, held: None, picked: None, draft: None,
            };
            timeline(ui, 0, &data, &mut Playback::new(0, 1696, 100.0), &mut None, None,
                &mut HeatCache::default(), 1, 0.0, &mut comments, true);
        });
    });
    let ticks: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) => t.galley.text().parse::<i64>().ok(),
        _ => None,
    }).collect();
    assert_eq!(ticks, [0, 200, 400, 600, 800, 1000, 1200, 1400, 1600]);
}

/// A click on the `Comment` button, also when it is dim: the app then says why nothing happens
/// (a TAK takes no Comment) and does nothing else.
fn pressed_even_dim(ui: &Ui, resp: &egui::Response) -> bool {
    ui.is_enabled() && (resp.clicked() || (!resp.enabled() && resp.contains_pointer() && ui.input(|i| i.pointer.primary_clicked())))
}

pub const SPEEDS: [f64; 7] = [0.1, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

fn btn(ui: &mut Ui, slot: usize, text: &str, tip: &'static str, part: &'static str) -> bool {
    let response = ui.add(egui::Button::new(RichText::new(text).size(15.0)).min_size(vec2(30.0, 24.0))).on_hover_text(tip);
    if response.clicked() {
        view_source(ui.ctx(), slot, part, (part == "frame").then_some(tip), widget_source(&response, Via::Button));
    }
    response.clicked()
}

/// −1 · play / pause · +1 (both bar widths).
fn step_buttons(ui: &mut Ui, slot: usize, pb: &mut Playback, now: f64, working_enabled: bool) {
    if btn(ui, slot, "◀", "Back 1 Frame (←)", "frame") {
        pb.step(-1, now);
    }
    let play = if pb.playing { "⏸" } else { "▶" };
    if btn(ui, slot, play, "Play / Pause (Space)", "playback") {
        pb.toggle(now);
    }
    let reverse = egui::Button::new("Reverse").selected(pb.reverse()).min_size(vec2(30.0, 24.0));
    let reverse = ui.add_enabled(working_enabled, reverse).on_hover_text("Switch playback direction");
    if reverse.clicked() {
        view_source(ui.ctx(), slot, "playback_controls", None, widget_source(&reverse, Via::Button));
        pb.set_reverse(!pb.reverse(), now);
    }
    if btn(ui, slot, "▶|", "Next Frame (→)", "frame") {
        pb.step(1, now);
    }
}

/// Hover text of the playback bar's frame box (v0.17.3).
pub const FRAME_BOX_TIP: &str = "Drag up or right to go forward.\nShift moves 10 frames at a time. Click to type a frame (Enter).";

/// The widget id of view `slot`'s frame box (typing and dragging).
pub fn frame_box_id(slot: usize) -> Id {
    Id::new(("deck_frame_box", slot))
}

/// Frame number box and "/ last". A click types a number in it (Enter or leaving the box = go
/// there, Esc = never mind), a drag moves the frame ("hot text", v0.17.3, `scrub`: up or right =
/// later, 1 pt = 1 frame, Shift = 10; a playing view pauses when the drag starts). egui's
/// `DragValue` was here before: its Shift drags slower and it rounds to "nice" numbers.
fn frame_field(ui: &mut Ui, pb: &mut Playback, slot: usize, now: f64) {
    let id = frame_box_id(slot);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let pad = ui.spacing().button_padding;
    // As wide as the last frame's number, so the box does not change size while it moves.
    let digits = ui.fonts(|f| f.layout_no_wrap(pb.last.max(pb.first.abs()).to_string(), font.clone(), egui::Color32::WHITE).size().x);
    let size = vec2((digits + 2.0 * pad.x + 4.0).max(ui.spacing().interact_size.x), ui.spacing().interact_size.y);
    if ui.memory(|m| m.has_focus(id)) {
        let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| pb.frame.to_string());
        let resp = ui.add_sized(size, egui::TextEdit::singleline(&mut text).id(id).font(font).margin(pad).horizontal_align(egui::Align::Center));
        if resp.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if let Ok(f) = text.trim().parse::<i64>() {
                let before = pb.frame;
                pb.set_frame(f, now);
                seek_from(ui.ctx(), text_source(&resp), slot, before, pb.frame, "Frame field", false);
            }
        }
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let sense = Sense { click: true, drag: true, focusable: false };
        let resp = ui.interact(rect, id.with("hot"), sense).on_hover_cursor(super::scrub::CURSOR).on_hover_text(FRAME_BOX_TIP);
        let look = ui.style().interact(&resp);
        ui.painter().rect(rect.expand(look.expansion), look.rounding, look.weak_bg_fill, look.bg_stroke);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, pb.frame.to_string(), font, look.text_color());
        if resp.clicked() {
            // Typing: the number in the box, all of it selected (typing replaces it).
            let text = pb.frame.to_string();
            super::input::select_all(ui.ctx(), id, &text);
            ui.data_mut(|d| d.insert_temp(id, text));
            ui.memory_mut(|m| m.request_focus(id));
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            pb.playing = false;
        }
        if let Some(f) = super::scrub::drag(ui, &resp, pb.frame, pb.first, pb.last) {
            let before = pb.frame;
            pb.playing = false;
            pb.set_frame(f, now);
            seek_from(ui.ctx(), widget_source(&resp, Via::TextField), slot, before, pb.frame, "Frame field", true);
        }
    }
    ui.label(RichText::new(format!("/ {}", pb.last)).color(theme::TEXT_DIM));
}

fn speed_box(ui: &mut Ui, pb: &mut Playback, slot: usize, now: f64) {
    let mut speed = pb.speed;
    egui::ComboBox::from_id_salt(("speed", slot)).width(52.0).selected_text(format!("{speed}x")).show_ui(ui, |ui| {
        for s in SPEEDS {
            let choice = ui.selectable_value(&mut speed, s, format!("{s}x"));
            if choice.changed() {
                view_source(ui.ctx(), slot, "speed", None, widget_source(&choice, Via::List));
            }
        }
    });
    if speed != pb.speed {
        pb.set_speed(speed, now);
    }
}

/// Wide bar: every button in the row. Playback always loops (no loop option).
fn transport(ui: &mut Ui, pb: &mut Playback, slot: usize, now: f64, working_enabled: bool, inline_fields: bool) {
    if btn(ui, slot, "⏮", "First Frame (Home)", "frame") {
        pb.step(i64::MIN / 2, now);
    }
    if btn(ui, slot, "⏪", "Back 10 Frames (↓)", "frame") {
        pb.step(-10, now);
    }
    step_buttons(ui, slot, pb, now, working_enabled);
    if btn(ui, slot, "⏩", "Next 10 Frames (↑)", "frame") {
        pb.step(10, now);
    }
    if btn(ui, slot, "⏭", "Last Frame (End)", "frame") {
        pb.step(i64::MAX / 2, now);
    }
    ui.separator();
    ui.label(RichText::new("Frame").color(theme::TEXT_DIM));
    frame_field(ui, pb, slot, now);
    ui.separator();
    if !inline_fields {
        ui.label(RichText::new(format!("{:.3} s", pb.time_of(pb.frame))).monospace());
        ui.separator();
    }
    speed_box(ui, pb, slot, now);
}

/// Narrow bar: −1 · play · +1 · frame on the left, speed and ⋯ (처음 · −10 · +10 · 끝 · time ·
/// Comment) on the right. True when `Comment` was chosen in the ⋯ menu.
fn transport_narrow(ui: &mut Ui, pb: &mut Playback, slot: usize, now: f64, make: &Result<String, String>, working_enabled: bool) -> Option<ActionSource> {
    step_buttons(ui, slot, pb, now, working_enabled);
    frame_field(ui, pb, slot, now);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let made = more_menu(ui, slot, pb, now, make);
        speed_box(ui, pb, slot, now);
        made
    })
    .inner
}

/// ⋯ button (three painted dots: the font may not have "⋯") and its menu. True when its
/// `Comment` item was chosen.
fn more_menu(ui: &mut Ui, slot: usize, pb: &mut Playback, now: f64, make: &Result<String, String>) -> Option<ActionSource> {
    let button = egui::Button::new("").min_size(vec2(30.0, 24.0));
    let mut made = None;
    let r = egui::menu::menu_custom_button(ui, button, |ui| {
        let item = |ui: &mut Ui, text: &'static str, key: &str| {
            let response = ui.add(egui::Button::new(text).shortcut_text(key));
            if response.clicked() {
                view_source(ui.ctx(), slot, "frame", Some(text), widget_source(&response, Via::Menu));
            }
            response.clicked()
        };
        let mut step = None;
        if item(ui, "⏮  First Frame", "Home") {
            step = Some(i64::MIN / 2);
        }
        if item(ui, "⏪  Back 10", "↓") {
            step = Some(-10);
        }
        if item(ui, "⏩  Next 10", "↑") {
            step = Some(10);
        }
        if item(ui, "⏭  Last Frame", "End") {
            step = Some(i64::MAX / 2);
        }
        ui.separator();
        ui.label(RichText::new(format!("Time {:.3} s", pb.time_of(pb.frame))).color(theme::TEXT_DIM));
        ui.separator();
        let comment = ui.add_enabled(make.is_ok(), egui::Button::new("Comment").shortcut_text("M"));
        let comment = match make {
            Ok(tip) => comment.on_hover_text(tip),
            Err(why) => comment.on_disabled_hover_text(why),
        };
        if pressed_even_dim(ui, &comment) {
            made = Some(widget_source(&comment, Via::Menu));
            ui.close_menu();
        }
        if let Some(d) = step {
            pb.step(d, now);
            ui.close_menu();
        }
    });
    let c = r.response.rect.center();
    let color = if ui.is_enabled() { theme::TEXT } else { theme::TEXT_DIM };
    for dx in [-5.0, 0.0, 5.0] {
        ui.painter().circle_filled(c + vec2(dx, 0.0), 1.6, color);
    }
    r.response.on_hover_text("First / last frame · ±10 frames · Time · Comment");
    made
}
