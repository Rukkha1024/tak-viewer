//! The curve under the pointer: which one it is, its sample there and where its name goes.
use super::curves::{Drawn, DrawnLane, Map, COLUMN_W};
use super::Curve;
use eframe::egui::{pos2, vec2, Pos2, Rect, Vec2};

/// The hit rule (orchestrator's choice, user not asked yet): a curve is under the mouse when it
/// passes within this many points (vertically) of the pointer at the pointer's x, in the lane
/// under the pointer; the nearest wins, ties go to the earlier marker.
pub const HOVER_REACH: f32 = 5.0;
/// Half the width (points) around the pointer's x in which a curve's points count (a thinned
/// column is `COLUMN_W` wide, so a steep stroke is found over its whole height).
const HOVER_HALF_W: f32 = COLUMN_W / 2.0;
/// The hovered marker's name next to the pointer (Figma mockup ①, box removed by the user):
/// 11 pt, light (`theme::HUD_TEXT` = #e8e8e8), its top-left this far from the pointer tip; to the
/// left / above the pointer where it would leave the lanes.
pub const HOVER_FONT: f32 = 11.0;
pub const HOVER_TEXT_AT: Vec2 = vec2(14.0, 16.0);
const HOVER_TEXT_FLIP: Vec2 = vec2(6.0, 4.0);
/// `--hover` (agent pictures) and `--bench-hover`: the pointer put this far right of the
/// current-frame line, on the marker's own curve in the Y lane.
pub const FORCED_HOVER_DX: f32 = 12.0;

/// One lane as the hover hit test sees it: its rectangle, where its frames and values are, and
/// the curves drawn in it (as thinned for the screen: what is on screen, not the file's samples),
/// in the graph's marker order, each marker's own curve before its laid-over one.
pub(super) struct HitLane<'a> {
    pub(super) rect: Rect,
    pub(super) map: Map,
    pub(super) curves: Vec<(Curve, &'a DrawnLane)>,
}

/// Top and bottom (y, points) of the curve `d` between frames `fa ..= fb` (`fa` ≤ `fb`), as
/// drawn: its points there and the line where it crosses `fa` and `fb`. None where it is not
/// drawn (outside its runs, in a gap). Halving into the runs and the points: a few steps per
/// curve, whatever the file length.
fn span_at(d: &DrawnLane, fa: f64, fb: f64, map: &Map) -> Option<(f32, f32)> {
    let mut out: Option<(f32, f32)> = None;
    let mut add = |v: f64| {
        let y = map.y(v);
        out = Some(out.map_or((y, y), |(a, b)| (a.min(y), b.max(y))));
    };
    let first = d.runs.partition_point(|r| r.last().is_some_and(|p| p[0] < fa));
    for run in d.runs[first..].iter().take_while(|r| r.first().is_some_and(|p| p[0] <= fb)) {
        let a = run.partition_point(|p| p[0] < fa);
        let b = run.partition_point(|p| p[0] <= fb);
        for p in &run[a..b] {
            add(p[1]);
        }
        // Where the line between two points crosses the window's edges.
        let at = |f: f64, k: usize| {
            let (p, q) = (run[k - 1], run[k]);
            p[1] + (q[1] - p[1]) * (f - p[0]) / (q[0] - p[0])
        };
        if a > 0 && a < run.len() {
            add(at(fa, a));
        }
        if b > 0 && b < run.len() {
            add(at(fb, b));
        }
    }
    out
}

/// The curve under the pointer `p` (v0.29.0 hover): in the lane under it, the curve that passes
/// nearest to it vertically at its x, if within `HOVER_REACH`; of curves equally near, the one
/// first in `curves` (the earlier marker, its own curve before its laid-over one). None outside
/// every lane or when no curve is that near. Looks only at the pointer's x of each curve.
pub(super) fn hit(lanes: &[HitLane<'_>], p: Pos2) -> Option<Curve> {
    let lane = lanes.iter().find(|l| l.rect.contains(p))?;
    let (fa, fb) = (lane.map.frame(p.x - HOVER_HALF_W), lane.map.frame(p.x + HOVER_HALF_W));
    let mut best: Option<(f32, Curve)> = None;
    for &(curve, d) in &lane.curves {
        let Some((top, bottom)) = span_at(d, fa, fb, &lane.map) else { continue };
        let dist = if p.y < top {
            top - p.y
        } else if p.y > bottom {
            p.y - bottom
        } else {
            0.0
        };
        if dist <= HOVER_REACH && best.map_or(true, |(b, _)| dist < b) {
            best = Some((dist, curve));
        }
    }
    best.map(|(_, c)| c)
}

/// Top-left of the hovered marker's name (`size`) for the pointer `p`: `HOVER_TEXT_AT` right of
/// and below it, to the left of it / above it where the name would leave `inside` (the lanes),
/// and never outside `inside` (a name wider than the graph starts at its left).
pub(super) fn hover_text_at(p: Pos2, size: Vec2, inside: Rect) -> Pos2 {
    let mut at = p + HOVER_TEXT_AT;
    if at.x + size.x > inside.right() - 2.0 {
        at.x = p.x - HOVER_TEXT_FLIP.x - size.x;
    }
    if at.y + size.y > inside.bottom() - 2.0 {
        at.y = p.y - HOVER_TEXT_FLIP.y - size.y;
    }
    pos2(at.x.min(inside.right() - 2.0 - size.x).max(inside.left() + 2.0), at.y.min(inside.bottom() - 2.0 - size.y).max(inside.top() + 2.0))
}

/// The sample a pointer on the curve means: of those in its pixel column the one nearest in
/// height (a spike, not its neighbor), else the nearest in time. Thinning keeps recorded samples
/// unchanged, so this is a recorded value.
pub(super) fn hover_sample(d: &DrawnLane, p: Pos2, map: &Map) -> Option<[f64; 2]> {
    let (fa, fb) = (map.frame(p.x - HOVER_HALF_W), map.frame(p.x + HOVER_HALF_W));
    let runs = &d.runs[d.runs.partition_point(|run| run.last().is_some_and(|q| q[0] < fa))..];
    let runs = || runs.iter().take_while(|run| run.first().is_some_and(|q| q[0] <= fb));
    let height = |q: &[f64; 2]| (map.y(q[1]) - p.y).abs();
    let at = map.frame(p.x);
    let time = |q: &[f64; 2]| (q[0] - at).abs();
    let inside = runs().flat_map(|run| &run[run.partition_point(|q| q[0] < fa)..run.partition_point(|q| q[0] <= fb)])
        .min_by(|a, b| height(a).total_cmp(&height(b)).then(time(a).total_cmp(&time(b))));
    inside.or_else(|| {
        runs().flat_map(|run| {
            let next = run.partition_point(|q| q[0] < fa);
            &run[next.saturating_sub(1)..(next + 1).min(run.len())]
        }).min_by(|a, b| time(a).total_cmp(&time(b)))
    }).copied()
}

/// The curves drawn in lane `li` (v0.29.0 hover), in graph order, each marker's own curve
/// (`shown[0]`) before its laid-over one (`shown[1]`). A marker whose lanes are not built or
/// not thinned yet has none.
pub(super) fn curves_in(d: &Drawn, li: usize, shown: [bool; 3]) -> Vec<(Curve, &DrawnLane)> {
    let mut out = Vec::new();
    let sets = d.signal.map_or(0..d.names.len(), |k| k..k + 1);
    for k in sets {
        let (own, over) = if k == 0 {
            (d.lanes.get(li), d.pair_lanes.get(li))
        } else {
            (d.more_lanes.get(k - 1).and_then(|t| t.lanes.get(li)), d.more_pair_lanes.get(k - 1).and_then(|t| t.lanes.get(li)))
        };
        let third = d.third_lanes.get(k).and_then(|t| t.lanes.get(li));
        for (file_slot, (lane, on)) in [own, over, third].into_iter().zip(shown).enumerate() {
            if let (Some(lane), true) = (lane, on) {
                out.push((Curve { marker: k, file_slot }, lane));
            }
        }
    }
    out
}

/// `--hover` / `--bench-hover`: where the pointer is put for marker `k` (`Drawn::hover_force`):
/// on its own curve in the Y lane (the middle one), `FORCED_HOVER_DX` right of the
/// current-frame line. None when that curve is not drawn there.
pub(super) fn forced_pointer(drawn: &Drawn, maps: &[Option<Map>], k: usize, frame: i64, plot: Rect) -> Option<Pos2> {
    let li = 1.min(maps.len().checked_sub(1)?);
    let m = maps[li]?;
    let x = (m.x(frame as f64) + FORCED_HOVER_DX).clamp(plot.left() + 1.0, plot.right() - 1.0);
    let (_, own) = curves_in(drawn, li, [true, false, false]).into_iter().find(|(c, _)| c.marker == k)?;
    let (top, bottom) = span_at(own, m.frame(x - HOVER_HALF_W), m.frame(x + HOVER_HALF_W), &m)?;
    Some(pos2(x, (top + bottom) / 2.0))
}
