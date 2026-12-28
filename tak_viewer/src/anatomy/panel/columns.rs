//! Where the boxes, numbers and names of a row stand, and how a box looks, here and in the `Channels` table.
use super::{checks::{Check, BLUE}, emg::WRONG};
use eframe::egui::{self, pos2, vec2, Color32, Rect, Stroke};

/// Below this width of a row the boxes move together and only a measured side has room for its number.
pub const NARROW: f32 = 240.;
/// Between the parts of the head line.
pub const GAP: f32 = 12.;
const BOX: f32 = 14.;
/// Used of the strip beside the row, which is there for the scrollbar.
const FREE: f32 = 8.;

/// Distances from the right edge of a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    /// Left edges of the two boxes.
    boxes: [f32; 2],
    /// Left edges of the numbers.
    numbers: [Option<f32>; 2],
    /// End of the names.
    name: f32,
}

impl Columns {
    /// `measured`: which sides have an electrode while EMG Colors shows numbers. `hundred`: width of the widest one.
    pub fn new(width: f32, measured: Option<[bool; 2]>, hundred: f32) -> Self {
        let (mut boxes, mut numbers, mut name) = if width >= NARROW {
            ([92., 46.], if measured.is_some() { [Some(74.), Some(28.)] } else { [None; 2] }, 92.)
        } else {
            match measured.unwrap_or_default() {
                [false, false] => ([37., 15.], [None, None], 40.),
                [false, true] => ([55., 38.], [None, Some(20.)], 57.),
                [true, false] => ([56., 15.], [Some(38.), None], 58.),
                [true, true] => ([78., 38.], [Some(60.), Some(20.)], 80.),
            }
        };
        // Letters of another computer or scale can be wider than in the drawing: all to the left of them moves.
        for side in [1, 0] {
            let Some(number) = numbers[side] else { continue };
            let more = (hundred - (number - if side == 0 { boxes[1] + 1. } else { -FREE })).max(0.);
            for side in 0..=side {
                boxes[side] += more;
                numbers[side] = numbers[side].map(|x| x + more);
            }
            name += more;
        }
        Self { boxes, numbers, name }
    }

    fn at(row: Rect, distance: f32) -> f32 { (row.right() - distance).max(row.left()) }

    fn square(row: Rect, x: f32) -> Rect { Rect::from_min_size(pos2(x, row.center().y - BOX / 2.), vec2(BOX, BOX)) }

    pub fn check_box(&self, row: Rect, side: usize) -> Rect { Self::square(row, Self::at(row, self.boxes[side])) }

    /// The one box of a part that is neither left nor right.
    pub fn middle_box(&self, row: Rect) -> Rect { Self::square(row, Self::at(row, (self.boxes[0] + self.boxes[1]) / 2.)) }

    /// The box and its number, up to the next box. A press anywhere here counts.
    pub fn press(&self, row: Rect, side: usize) -> Rect {
        let end = if side == 0 { self.boxes[1] + 1. } else { 0. };
        let left = Self::at(row, self.boxes[side] + 1.);
        Rect::from_min_max(pos2(left, row.top()), pos2(Self::at(row, end).max(left), row.bottom()))
    }

    /// From the left edge of a number to the next box. The last one may use the free strip beside the row.
    pub fn number(&self, row: Rect, side: usize) -> Option<Rect> {
        let left = Self::at(row, self.numbers[side]?);
        let right = if side == 0 { Self::at(row, self.boxes[1] + 1.) } else { row.right() + FREE };
        Some(Rect::from_min_max(pos2(left, row.top()), pos2(right.max(left), row.bottom())))
    }

    /// `L`, or `L %` over a side with numbers.
    pub fn head(&self, row: Rect, side: usize) -> (Rect, &'static str) {
        let percent = self.numbers[side].is_some();
        let left = Self::at(row, self.boxes[side] - if percent { 0. } else { 3. });
        let right = if side == 0 { Self::at(row, self.boxes[1] + 1.) } else { row.right() + FREE };
        (Rect::from_min_max(pos2(left, row.top()), pos2(right.max(left), row.bottom())),
            if percent { ["L %", "R %"][side] } else { ["L", "R"][side] })
    }

    /// Eye, arrow and name.
    pub fn names(&self, row: Rect, depth: usize) -> [Rect; 3] {
        let right = Self::at(row, self.name);
        let eye = (row.left() + 20.).min(right);
        let left = (eye + depth as f32 * 12.).min(right);
        let arrow = (left + 18.).min(right);
        [(row.left(), eye), (left, arrow), (arrow, right)]
            .map(|(a, b)| Rect::from_min_max(pos2(a, row.top()), pos2(b, row.bottom())))
    }

    /// The room for `Name` and the links in the head line.
    pub fn title(&self, row: Rect) -> Rect {
        let right = Self::at(row, self.boxes[0]);
        Rect::from_min_max(pos2((row.left() + 26.).min(right), row.top()), pos2(right, row.bottom()))
    }
}

pub fn blue() -> Color32 {
    let [r, g, b] = BLUE.map(|c| (c * 255.).round() as u8);
    Color32::from_rgb(r, g, b)
}

const PART: Color32 = Color32::from_rgb(0x5a, 0xa9, 0xff);

/// What the frame of a box says beside its check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Usual,
    /// The muscle is hidden, or the side cannot be taken.
    Off,
    /// The muscle has no side yet.
    Missing,
}

/// A box in the middle of its cell, on whole pixels.
pub fn box_in(painter: &egui::Painter, cell: Rect) -> Rect {
    Rect::from_min_size(painter.round_pos_to_pixels(cell.center() - vec2(BOX, BOX) / 2.), vec2(BOX, BOX))
}

pub fn paint_box(painter: &egui::Painter, rect: Rect, check: Check, look: Look) {
    let dark = Color32::from_gray(0x1e);
    let (fill, line) = match check {
        _ if look == Look::Off => (dark, Color32::from_gray(0x4a)),
        _ if look == Look::Missing => (dark, WRONG),
        Check::All => (blue(), Color32::from_rgb(0xa9, 0xd4, 0xff)),
        Check::Part => (dark, PART),
        Check::None => (dark, Color32::from_gray(0x8a)),
    };
    painter.rect(rect.shrink(0.5), 2., fill, Stroke::new(1., line));
    let at = |x, y| rect.min + vec2(x, y);
    match check {
        Check::All => {
            let tick = Stroke::new(2., if look == Look::Usual { Color32::WHITE } else { line });
            painter.add(egui::Shape::line(vec![at(3., 7.5), at(6., 10.5), at(11., 3.5)], tick));
        }
        Check::Part => { painter.line_segment([at(3., 7.), at(11., 7.)], Stroke::new(2., line)); }
        Check::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_in_a_row_covers_another_part_of_it() {
        for width in [24., 60., 153., 228., 240., 364., 500.] {
            for (measured, hundred) in [None, Some([false, true]), Some([true, false]), Some([true, true])]
                .into_iter().flat_map(|m| [20., 22., 23.].map(|w| (m, w))) {
                let row = Rect::from_min_size(pos2(1200., 200.), vec2(width, 20.));
                let columns = Columns::new(width, measured, hundred);
                if hundred == 20. { assert_eq!(columns, Columns::new(width, measured, 0.), "as drawn"); }
                let boxes = [0, 1].map(|side| columns.check_box(row, side));
                for depth in 0..3 {
                    let [eye, arrow, name] = columns.names(row, depth);
                    assert_eq!(eye.left(), row.left());
                    assert!(eye.right() <= arrow.left() && arrow.right() <= name.left() && name.right() <= boxes[0].left().max(row.left()));
                }
                if width < 100. { continue; }
                assert!(columns.names(row, 2)[2].width() > 8.);
                assert!(boxes[0].right() < boxes[1].left() && boxes[1].right() <= row.right());
                assert!(boxes.iter().all(|b| b.width() == 14. && b.center().y == row.center().y));
                assert!((columns.middle_box(row).left() * 2. - boxes[0].left() - boxes[1].left()).abs() < 0.01);
                assert!(columns.press(row, 0).right() <= columns.press(row, 1).left());
                for side in 0..2 {
                    assert!(columns.press(row, side).contains_rect(boxes[side]));
                    let Some(number) = columns.number(row, side) else { continue };
                    assert!(number.left() >= boxes[side].right() && number.width() >= hundred);
                    assert!(side == 1 || number.right() <= boxes[1].left());
                }
            }
        }
    }
}
