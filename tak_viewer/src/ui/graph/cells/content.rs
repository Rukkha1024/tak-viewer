//! What a cell shows: its content in this pass, its name, and the curves of its markers, body value or
//! device, prepared on workers and painted.
use super::{Body, Pane, State, AXES, CHIP_H};
use crate::ui::{
    graph::{self, Lane, Look},
    graph_float::PLATE_LANES,
    theme,
};
use crate::{
    body_curves::{Curves, Source},
    device_filter::Display,
    graph_cells::{self as model, Axes, Cell, ChannelNames},
    model::plates::{self, Loads},
};
use eframe::egui::{vec2, Color32, Id, Rect, Ui};
use std::sync::Arc;
use tak_core::view_data::{SignalView, ViewData};

/// What stands in a visible cell.
pub(super) enum Content<'a> {
    /// Markers in graph order.
    Markers(Vec<usize>),
    Device { di: usize, channels: Vec<usize>, display: Display },
    /// Lanes `places` of a computed value.
    Curves { curves: Arc<Curves>, places: Vec<usize> },
    /// Center of pressure on the floor, seen from above.
    Floor(Arc<Loads>),
    Tracks,
    Text(&'a str),
    /// Why there are no angles, with a way to pick the static.
    NoStatic(&'a str),
}
impl<'a> Content<'a> {
    pub(super) fn body(source: Source<'a>, waiting: &'static str, places: impl FnOnce(&Curves) -> Vec<usize>) -> Self {
        match source {
            Source::Waiting => Self::Text(waiting),
            Source::Missing(why) => Self::Text(why),
            Source::NoStatic(why) => Self::NoStatic(why),
            Source::Ready(curves) => Self::Curves { curves: curves.clone(), places: places(curves) },
        }
    }
}

/// What a combined or COP cell is made of.
pub(super) struct PlateLoads {
    /// Lowest floor number first.
    pub(super) devices: Vec<usize>,
    /// Filter of these devices, which the values follow.
    pub(super) badge: Option<String>,
    pub(super) loads: Option<Arc<Loads>>,
}

pub(super) struct Shown<'a> {
    pub(super) at: usize,
    pub(super) cell: Cell,
    pub(super) rect: Rect,
    pub(super) content: Content<'a>,
    /// Of a combined or COP cell that knows its plates.
    pub(super) plates: Option<PlateLoads>,
}
impl Shown<'_> {
    /// Devices whose samples it shows: those its `Filter` is about.
    pub(super) fn devices(&self) -> &[usize] {
        match (&self.content, &self.plates) {
            (Content::Device { di, .. }, _) => std::slice::from_ref(di),
            (_, Some(plates)) => &plates.devices,
            _ => &[],
        }
    }
    pub(super) fn chip_row(&self) -> Rect {
        Rect::from_min_size(self.rect.min, vec2(self.rect.width(), CHIP_H))
    }
    pub(super) fn body(&self) -> Rect {
        Rect::from_min_max(self.rect.min + vec2(0.0, CHIP_H), self.rect.max)
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static LANE_COUNTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl State {
    /// Curves of a visible cell, prepared on workers.
    pub(super) fn prepare(&mut self, ui: &Ui, p: &Pane<'_>, at: usize, cell: &Cell, content: &Content<'_>) {
        let Some(runtime) = &mut self.runtimes[at] else { return };
        match (&mut runtime.body, content) {
            (Body::Markers(cache), Content::Markers(markers)) => {
                let combined = *cell == Cell::Combined;
                if let Cell::Selected { axes } | Cell::Marker { axes, .. } = cell {
                    cache.set_axes([0, 1, 2].map(|k| axes.has(k)));
                }
                cache.prepare_arc(p.data, p.file_id, markers, p.overlays, p.shown, ui.ctx(), combined);
                cache.hover_at = self.hover.and_then(|m| markers.iter().position(|&k| k == m));
            }
            (Body::Device(graph), Content::Device { di, channels, display }) => {
                let key = graph_key(p.data, cell, display, p.file_id);
                if graph.as_ref().is_none_or(|g| g.key != key) {
                    let mut next = CellGraph::new(p.data, cell, *di, channels, display, p.file_id);
                    // Nothing of the old curves stays: the name beside them is the new filter's already.
                    if let Some(old) = graph.as_mut().filter(|old| old.key.0 == key.0 && old.key.1 == key.1) {
                        let mut drawn = std::mem::take(&mut old.drawn);
                        drawn.retarget_background(std::mem::take(&mut next.drawn));
                        next.drawn = drawn;
                    }
                    crate::platform::work_queue::drop_later(graph.replace(Box::new(next)));
                }
                let graph = graph.as_mut().unwrap();
                let device = &p.data.devices[*di];
                if device.plate.is_none() {
                    let name = model::display_name(p.names, p.data, *di, channels[0]);
                    if graph.lanes[0].letter != name { graph.lanes[0].letter = name.to_owned(); }
                    graph.drawn.set_signal_name(name);
                } else {
                    graph.drawn.set_signal_name(&device_title(p.data, *di));
                }
            }
            (Body::Curves(graph), Content::Curves { curves, places }) => {
                if graph.as_ref().is_some_and(|g| Arc::ptr_eq(&g.curves, curves) && g.places == *places) { return; }
                let color = matches!(cell, Cell::PlateSum { .. } | Cell::Cop { device: None, .. }).then_some(theme::PLATE_SUM);
                let name = if color.is_some() { "Combined" } else { cell.saved_name() };
                let mut next = CurveGraph::new(curves, places, name, color);
                if let Some(old) = graph.as_mut() {
                    let mut drawn = std::mem::take(&mut old.drawn);
                    drawn.retarget_background(std::mem::take(&mut next.drawn));
                    next.drawn = drawn;
                }
                crate::platform::work_queue::drop_later(graph.replace(Box::new(next)));
            }
            (Body::Floor(map), Content::Text(_)) => map.clear(),
            (Body::Curves(graph), Content::Text(_) | Content::NoStatic(_)) => crate::platform::work_queue::drop_later(graph.take()),
            _ => {}
        }
    }

    pub(super) fn lane_count(&self, s: &Shown<'_>) -> usize {
        #[cfg(test)]
        LANE_COUNTS.with(|n| n.set(n.get() + 1));
        match &s.content {
            Content::Device { channels, .. } => channels.len(),
            Content::Curves { places, .. } => places.len(),
            Content::Markers(_) => if s.cell == Cell::Combined { 1 } else { s.cell.lines().len() },
            _ => 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(&mut self, ui: &mut Ui, s: &Shown<'_>, place: &graph::Place, input: &graph::Input, p: &Pane<'_>, extent: Id, spans: &[graph::Span]) -> graph::Parts {
        let Some(runtime) = &mut self.runtimes[s.at] else { return Vec::new() };
        let zoom = &runtime.zoom;
        let mut nameless;
        // One channel per analog cell, up to six per plate. Borrow the recorded gaps even
        // when a filter is on. Never copy or sort a whole take's gaps on the drawing thread.
        let mut lists: [&[(i64, i64)]; PLATE_LANES.len()] = [&[]; PLATE_LANES.len()];
        let (lanes, drawn) = match (&mut runtime.body, &s.content) {
            (Body::Markers(cache), Content::Markers(markers)) => {
                let (lanes, gaps, drawn) = cache.get();
                // A locked cell may not hold the picked marker: then the first one, named beside its value.
                drawn.set_value_marker(p.primary.and_then(|m| markers.iter().position(|&k| k == m)).unwrap_or(0), s.cell == Cell::Combined);
                lists[0] = gaps;
                (lanes, drawn)
            }
            (Body::Device(Some(graph)), Content::Device { di, channels, .. }) => {
                let graph = &mut **graph;
                for (list, &ci) in lists.iter_mut().zip(channels) {
                    *list = &p.data.devices[*di].channels[ci].signal.gaps;
                }
                (&graph.lanes[..], &mut graph.drawn)
            }
            // A missing frame is a gap in the line, without a mark.
            (Body::Curves(Some(graph)), Content::Curves { .. }) => (&graph.lanes[..], &mut graph.drawn),
            _ => return Vec::new(),
        };
        // Without a gutter the letter would lie on the curve; a one-line cell has it in its chip.
        let lanes = if place.gutter() == 0.0 && lanes.len() == 1 && !lanes[0].letter.is_empty() {
            nameless = lanes.to_vec();
            nameless[0].letter.clear();
            &nameless
        } else { lanes };
        let turns = if let Content::Curves { curves, .. } = &s.content { &curves.turns[..] } else { &[] };
        graph::paint(ui, place, input, drawn, &graph::Picture {
            extent, take: (p.data.start_frame, p.data.end_frame), frame: p.frame, lanes, gaps: &lists, turns, look: &Look::pane(),
            spans, range: Some(*p.range), zoom: Some(zoom), value_outside: true, flow: Some(p.flow),
        })
    }
}

/// Head (may be cut) and tail (stays) of a cell's name, and what pointing at it says.
pub(super) fn chip_text(s: &Shown<'_>, p: &Pane<'_>) -> (Vec<(String, Color32)>, Vec<(String, Color32)>, String) {
    let data = p.data;
    let dim = |text: &str| (text.to_owned(), theme::TEXT_DIM);
    let plain = |text: &str| (text.to_owned(), theme::TEXT);
    let name = |marker: usize| {
        let marker = &data.markers[marker];
        (marker.name.clone(), if marker.present(p.frame) { theme::LABEL_TRACKED } else { theme::LABEL_UNTRACKED })
    };
    let lines = |axes: Axes| {
        let letters: String = axes.iter().map(|k| ["X", "Y", "Z"][k]).collect();
        if axes == Axes::default() { vec![] } else { vec![dim(" · "), plain(&letters)] }
    };
    let markers = |title: &str| {
        let mut head = vec![plain(title)];
        for &marker in &p.graphed.0 {
            head.push(dim(" · "));
            head.push(name(marker));
        }
        let all: Vec<_> = p.graphed.0.iter().map(|&m| data.markers[m].name.as_str()).collect();
        (head, all.join(" · "))
    };
    let more = |tail: &mut Vec<_>| if p.graphed.1 > p.graphed.0.len() {
        tail.push(dim(&format!("  {}", graph::lanes::left_out_text(p.graphed.0.len(), p.graphed.1))));
    };
    match (&s.cell, &s.content) {
        (Cell::Selected { axes }, _) => {
            let (head, all) = markers("Selected");
            let mut tail = lines(*axes);
            more(&mut tail);
            (head, tail, all)
        }
        (Cell::Combined, _) => {
            let (head, all) = markers("Combined");
            let mut tail = vec![];
            more(&mut tail);
            (head, tail, all)
        }
        (Cell::Marker { axes, .. }, Content::Markers(marker)) => {
            let m = &data.markers[marker[0]];
            let group = crate::ui::panels::group_title(&data.groups[m.group], m.parent);
            (vec![name(marker[0])], lines(*axes), format!("{} · {group}", m.name))
        }
        (Cell::Marker { axes, name, .. }, _) => (vec![plain(name)], lines(*axes), name.clone()),
        (cell @ Cell::Com { axes, .. }, content) => {
            let (letters, mut about): (Vec<_>, Vec<_>) = if let Content::Curves { curves, places } = content {
                places.iter().map(|&at| (curves.lanes[at].letter, curves.lanes[at].about)).unzip()
            } else { axes.iter().map(|k| (AXES[k].0, "")).unzip() };
            about.insert(0, cell.saved_name());
            about.retain(|line| !line.is_empty());
            let tail = if letters.len() < 3 { vec![dim(" · "), plain(&letters.join(" "))] } else { vec![] };
            (vec![plain(cell.saved_name())], tail, about.join("\n"))
        }
        (cell @ Cell::Joint { joint, side }, _) => (vec![plain(cell.saved_name())], vec![], model::joint_about(*joint, *side)),
        (Cell::PlateSum { .. } | Cell::Cop { .. }, _) => plate_text(&s.cell, p, s.rect.width() < super::cop::NARROW_W),
        (cell, _) => {
            let Some((di, channels)) = cell.resolve(data) else {
                let name = if let Cell::Channel { channel, .. } = cell { channel } else { cell.saved_name() };
                return (vec![plain(name)], vec![], name.to_owned());
            };
            let title = cell_title(data, cell, di, &channels, p.names);
            let about = match data.devices[di].plate.and_then(|plate| data.plates.get(plate)) {
                Some(plate) => format!("{title} · max |Fz|: {:.1}", plate.fz_abs_max),
                None => format!("{title} · ch {}", channels[0]),
            };
            match title.rsplit_once(" · ") {
                Some((device, line)) if channels.len() == 1 && data.devices[di].plate.is_some() => (vec![plain(device)], vec![dim(" · "), plain(line)], about),
                _ => (vec![plain(&title)], vec![], about),
            }
        }
    }
}

/// `chip_text` of a combined or COP cell. A narrow COP cell keeps the numbers of its plates.
fn plate_text(cell: &Cell, p: &Pane<'_>, narrow: bool) -> (Vec<(String, Color32)>, Vec<(String, Color32)>, String) {
    let data = p.data;
    let devices = plates::of_cell(data, p.ticks, cell);
    let one = cell.device().is_some();
    let color = if one { theme::TEXT } else { theme::PLATE_SUM_TEXT };
    let numbers = devices.as_ref().map(|devices| plates::numbers(data, devices)).unwrap_or_default();
    let name = match cell.resolve(data) {
        Some((di, _)) => device_title(data, di),
        None if one || devices.is_err() => cell.saved_name().to_owned(),
        None => format!("Combined {numbers}"),
    };
    let line = match cell {
        Cell::PlateSum { lanes } if lanes.len() == 1 => lanes.iter().next().map(|lane| PLATE_LANES[lane].0),
        Cell::Cop { .. } => Some("COP"),
        _ => None,
    };
    let mut about = vec![line.map_or_else(|| name.clone(), |line| format!("{name} · {line}"))];
    if let (Ok(devices), false) = (&devices, one) {
        about.push(devices.iter().map(|&di| device_title(data, di)).collect::<Vec<_>>().join(" + "));
        about.push("Only plates with the minimum force count.".into());
    }
    if matches!(cell, Cell::Cop { .. }) { about.push("Seen from above, in mm: X of the 3D view, Y opposite of its Z.".into()); }
    let about = about.join("\n");
    if narrow && line == Some("COP") && !numbers.is_empty() { return (vec![(numbers, color)], vec![(" COP".into(), color)], about); }
    (vec![(name, color)], line.map_or_else(Vec::new, |line| vec![(format!(" · {line}"), color)]), about)
}

pub(super) fn cell_name(cell: &Cell, p: &Pane<'_>) -> String {
    if matches!(cell, Cell::PlateSum { .. } | Cell::Cop { .. }) {
        let (head, tail, _) = plate_text(cell, p, false);
        return head.into_iter().chain(tail).map(|(text, _)| text).collect();
    }
    match cell.resolve(p.data) {
        Some((di, channels)) => cell_title(p.data, cell, di, &channels, p.names),
        None => cell.saved_name().to_owned(),
    }
}

// ───────────────────────────── Body curves ─────────────────────────────

/// Drawing state of a Body cell or one of added plates. Its curves come finished
/// (`model/body/curves.rs`).
pub(super) struct CurveGraph {
    pub(super) curves: Arc<Curves>,
    places: Vec<usize>,
    lanes: Vec<Lane>,
    pub(super) drawn: graph::Drawn,
}
impl CurveGraph {
    /// `color`: one for all curves. Their letters keep the axis colors.
    fn new(curves: &Arc<Curves>, places: &[usize], name: &str, color: Option<Color32>) -> Self {
        let lanes = places.iter().map(|&at| {
            let lane = &curves.lanes[at];
            Lane { letter: lane.letter.to_owned(), color: color.unwrap_or(AXES[lane.axis].1), runs: lane.runs.clone(), unit: curves.unit }
        }).collect();
        let mut drawn = graph::Drawn::default();
        drawn.set_signal(0);
        drawn.set_signal_name(name);
        if color.is_some() { drawn.set_letter_colors(places.iter().map(|&at| AXES[curves.lanes[at].axis].1).collect()); }
        Self { curves: curves.clone(), places: places.to_vec(), lanes, drawn }
    }
}

// ───────────────────────────── Device curves ─────────────────────────────

pub(in crate::ui::graph) struct CellGraph {
    pub(in crate::ui::graph) key: (usize, Cell, usize, bool, u64),
    // Retain sources so pointer cache keys cannot be reused after a result is evicted.
    pub(in crate::ui::graph) _display: Display,
    pub(in crate::ui::graph) lanes: Vec<Lane>,
    pub(in crate::ui::graph) drawn: graph::Drawn,
}
impl CellGraph {
    fn new(
        data: &ViewData,
        cell: &Cell,
        di: usize,
        channels: &[usize],
        display: &Display,
        file_id: usize,
    ) -> Self {
        let d = &data.devices[di];
        let processed = display.output.is_some();
        let raw = processed && display.show_raw;
        let make = |ci: usize, signal: &Arc<SignalView>, shade: f32| {
            let (letter, color) = if d.plate.is_some() && ci < 6 {
                (PLATE_LANES[ci].0.to_owned(), PLATE_LANES[ci].1)
            } else {
                (
                    d.channels[ci]
                        .name
                        .trim_start_matches("AnalogChannel")
                        .to_owned(),
                    Color32::from_rgb(200, 200, 200),
                )
            };
            Lane {
                letter,
                color: color.gamma_multiply(shade),
                runs: signal.runs.clone(),
                unit: "",
            }
        };
        let output = |ci: usize| {
            display
                .output
                .as_ref()
                .and_then(|o| o.channels.get(ci))
                .unwrap_or(&d.channels[ci].signal)
        };
        let lanes = channels
            .iter()
            .map(|&ci| {
                if raw {
                    make(ci, &d.channels[ci].signal, 0.22)
                } else {
                    make(ci, output(ci), 1.0)
                }
            })
            .collect();
        let mut drawn = graph::Drawn::default();
        if d.plate.is_none() && (!processed || raw) {
            let shade = if raw { 0.14 } else { 0.35 };
            drawn.push_more(
                channels
                    .iter()
                    .map(|&ci| make(ci, &d.channels[ci].raw_min, shade))
                    .collect(),
            );
            drawn.push_more(
                channels
                    .iter()
                    .map(|&ci| make(ci, &d.channels[ci].raw_max, shade))
                    .collect(),
            );
        }
        if raw {
            drawn.push_more(
                channels
                    .iter()
                    .map(|&ci| make(ci, output(ci), 1.0))
                    .collect(),
            );
        }
        if d.plate.is_none() && processed {
            for upper in [false, true] {
                drawn.push_more(
                    channels
                        .iter()
                        .map(|&ci| {
                            let band = display
                                .output
                                .as_ref()
                                .and_then(|o| o.bands.get(ci))
                                .and_then(Option::as_ref);
                            make(
                                ci,
                                band.map_or(output(ci), |b| if upper { &b.1 } else { &b.0 }),
                                0.35,
                            )
                        })
                        .collect(),
                );
            }
        }
        // Raw curves lie under the signal: one set, or with the raw envelope three.
        drawn.set_signal(if !raw { 0 } else if d.plate.is_none() { 3 } else { 1 });
        Self {
            key: graph_key(data, cell, display, file_id),
            _display: display.clone(),
            lanes,
            drawn,
        }
    }
}
fn graph_key(
    data: &ViewData,
    cell: &Cell,
    display: &Display,
    file: usize,
) -> (usize, Cell, usize, bool, u64) {
    (
        file,
        cell.clone(),
        display
            .output
            .as_ref()
            .map_or(0, |o| Arc::as_ptr(o) as usize),
        display.show_raw,
        data.analog_generation(),
    )
}

pub(super) fn device_title(data: &ViewData, di: usize) -> String {
    let d = &data.devices[di];
    d.plate
        .and_then(|pi| data.plates.get(pi))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| {
            data.take
                .device_names
                .get(di)
                .and_then(Option::as_ref)
                .map_or_else(
                    || format!("Analog device {} ({} ch)", di + 1, d.channels.len()),
                    |name| format!("{name} ({} ch)", d.channels.len()),
                )
        })
}
fn cell_title(
    data: &ViewData,
    cell: &Cell,
    di: usize,
    channels: &[usize],
    names: &ChannelNames,
) -> String {
    match cell {
        Cell::Plate { .. } if channels.len() == 1 => format!(
            "{} · {}",
            device_title(data, di),
            PLATE_LANES[channels[0]].0
        ),
        Cell::Plate { .. } => device_title(data, di),
        _ => model::display_name(names, data, di, channels[0]).to_owned(),
    }
}
pub(super) fn display_badge(display: &Display) -> Option<&str> {
    display
        .output
        .as_ref()
        .map(|o| o.badge.as_str())
        .filter(|s| !s.is_empty())
}
/// The badge of several devices together, `Mixed` when their filters differ. The badge alone does
/// not tell an order or a direction.
pub(super) fn common_badge(displays: &[Display]) -> Option<String> {
    let steps = |display: &Display| display.output.as_ref().map_or_else(Vec::new, |output| output.steps.clone());
    let first = displays.first()?;
    if displays.iter().all(|display| steps(display) == steps(first)) { display_badge(first).map(str::to_owned) } else { Some("Mixed".into()) }
}
