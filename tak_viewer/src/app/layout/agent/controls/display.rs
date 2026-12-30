//! Graph, plate and anatomy controls share the pane operations.
use super::{flag, graph, index, pair, scalar, TakViewerApp};
use crate::anatomy::panel::JointFocus;
use crate::model::graph_cells::{self as cells, Cell, Layout};
use crate::model::plates;
use graph::cells::Edit;
#[cfg(test)]
mod tests;
fn lanes(s: &str, offer: graph::float::LaneSet) -> Result<graph::float::LaneSet, String> {
    let mut bits = 0;
    for name in s.split(',') {
        let i = graph::float::PLATE_LANES.iter().position(|p| p.0 == name)
            .ok_or_else(|| format!("힘판 선 이름을 확인해 주세요. {name}"))?;
        if !offer.has(i) { return Err(format!("이 힘판에는 {name} 선이 없어요.")); }
        bits |= 1 << i;
    }
    Ok(graph::float::LaneSet(bits))
}

impl TakViewerApp {
    /// Floor numbers of the ticked force plates of this file.
    pub(super) fn combined_numbers(&self) -> Vec<u32> {
        let Some(data) = &self.view().data else { return Vec::new() };
        plates::ticked(data, &self.settings.combined_plates).into_iter().filter_map(|di| Some(plates::plate(data, di)?.number)).collect()
    }

    /// How much of each list row the choice covers. Rows without any are left out.
    pub(super) fn checked_rows(&self) -> Vec<serde_json::Value> {
        let view = self.view();
        let Some(scene) = view.anatomy.as_ref().filter(|a| a.file_id == view.file_id) else {
            return Vec::new();
        };
        let catalog = &scene.renderer.catalog;
        catalog.checked_rows(&self.anatomy.panel.chosen).map(|(row, [left, right, middle])| {
            serde_json::json!({"row":row, "name":catalog.rows[row].name, "left":left, "right":right, "middle":middle})
        }).collect()
    }

    /// The row and side when the choice is exactly one of them. `None` as side means the whole row.
    pub(super) fn single_pick(&self) -> Option<(usize, Option<usize>)> {
        let view = self.view();
        let scene = view.anatomy.as_ref().filter(|a| a.file_id == view.file_id)?;
        scene.renderer.catalog.single(&self.anatomy.panel.chosen)
    }

    /// Atlas names of these structures. Empty without a body.
    pub(super) fn structure_ids(&self, parts: impl Iterator<Item = usize>) -> Vec<&str> {
        let view = self.view();
        let Some(scene) = view.anatomy.as_ref().filter(|a| a.file_id == view.file_id) else {
            return Vec::new();
        };
        let mut ids: Vec<_> = parts.filter_map(|i| scene.renderer.model.structures.get(i))
            .map(|structure| structure.id.as_str()).collect();
        ids.sort_unstable();
        ids
    }

    pub(super) fn display_control(&mut self, k: &str, s: &str) -> Result<(), String> {
        let bad = || format!("이 화면에서 쓸 수 없는 값이에요. {k}={s}");
        let slot = self.active;
        if k == "values" && s != "auto" && !crate::ui::dock::graph_in_front(&self.dock) {
            return Err("그래프 패널을 먼저 열어 주세요.".into());
        }
        let v = &mut self.views[slot];
        let data = v.data.as_ref().ok_or_else(bad)?;
        match k {
            "joint" | "pick" | "expand" | "hide" | "search"
                if !self.settings.scene.anatomy
                    || !v.anatomy.as_ref().is_some_and(|scene| scene.file_id == v.file_id) => {
                return Err("인체 모형을 먼저 표시해 주세요.".into());
            }
            "skeleton" if v.remote.is_none() => {
                if s.is_empty() || data.take.assets.iter().filter(|a| a.name == s).count() != 1 {
                    return Err(bad());
                }
                v.skeleton_choice = Some((v.file_id, s.into()));
                self.restart_body_model(slot);
            }
            "lock" => {
                let on = flag(s)?;
                if on != v.graph_view.lock.is_some() {
                    self.toggle_graph_lock(slot);
                }
                if self.views[slot].graph_view.lock.is_some() != on {
                    return Err("그래프에 표시할 마커를 골라 주세요.".into());
                }
            }
            "values" if s == "auto" => v.graph.reset_zoom(),
            "values" if s.contains(',') => {
                let (cell, rest) = pair(s)?;
                let (lane, dy) = pair(rest)?;
                let at = index(cell, cells::MAX_CELLS)?;
                let lanes = v.graph.drawn_value_lanes(at);
                if lanes == 0 {
                    return Err(format!("이 칸에 확대할 그래프 선이 없어요. {s}"));
                }
                let lane = index(lane, lanes)?;
                let delta = scalar(dy, -10000., 10000.)?;
                v.graph
                    .zoom_mut(at)
                    .ok_or_else(bad)?
                    .drag(lane, delta as f32);
            }
            "values" => {
                if !(0..cells::MAX_CELLS).any(|at| v.graph.drawn_value_lanes(at) > 0) {
                    return Err("지금 확대할 그래프 선이 없어요.".into());
                }
                v.graph.magnify(scalar(s, 1. / 64., 64.)?);
            }
            "lines" => {
                let plate = v.plate.filter(|&p| p < data.plates.len())
                    .ok_or("힘판을 먼저 골라 주세요.")?;
                if data.analog_pending { return Err("힘판 자료를 읽고 있어요.".into()); }
                let offer = graph::lanes::plate_offer(data, plate);
                *self.settings.plate_channels.get_mut(slot).ok_or_else(bad)? = lanes(s, offer)?;
            }
            "plate" => {
                let target = if s == "off" {
                    None
                } else {
                    Some(index(s, data.plates.len())?)
                };
                if target != v.plate {
                    v.toggle_plate(target.or(v.plate).unwrap())
                }
            }
            "layers" if s.len() == 4 && s.bytes().all(|b| matches!(b, b'0' | b'1')) => {
                self.settings.scene.anatomy_display.layers =
                    std::array::from_fn(|i| s.as_bytes()[i] == b'1');
            }
            "search" => self.anatomy.panel.search = s.into(),
            "joint" => {
                let focus = if s == "none" {
                    None
                } else {
                    let (a, b) = pair(s)?;
                    let f = JointFocus {
                        reference: a.into(),
                        moving: b.into(),
                    };
                    f.graph_joint().ok_or_else(bad)?;
                    Some(f)
                };
                v.graph.joint_focus = focus.as_ref().and_then(JointFocus::graph_joint);
                self.set_anatomy_joint_focus(focus);
            }
            "pick" | "expand" | "hide" => {
                let c = &v
                    .anatomy
                    .as_ref()
                    .ok_or("인체 모형을 먼저 표시해 주세요.")?
                    .renderer
                    .catalog;
                match k {
                    "expand" => {
                        if !self.anatomy.panel.expand_named(c, s) {
                            return Err(bad());
                        }
                    }
                    "pick" => self.anatomy.panel.choose_ids(c, s).map_err(|_| bad())?,
                    _ if s == "none" => self.settings.scene.anatomy_display.show_all(),
                    _ => {
                        if s.split(',').any(|id| c.index(id).is_none()) {
                            return Err(bad());
                        }
                        self.settings.scene.anatomy_display.hide_ids(c, s);
                    }
                }
            }
            "combine" => {
                if data.analog_pending { return Err("힘판 자료를 읽고 있어요.".into()); }
                let numbers = if s == "none" { Vec::new() } else { tak_core::cli_args::plate_numbers(s).ok_or_else(bad)? };
                let titles = plates::titles(data, &numbers)?;
                let ticks = &mut self.settings.combined_plates;
                // Ticks of plates that are not in this file stay.
                for di in plates::usable(data) { ticks.remove(&data.devices[di].title); }
                ticks.extend(titles);
            }
            "graph" | "list" | "shape" | "cell" | "enlarge" | "swap" | "lanes" | "cop" => {
                let layout = v.graph.layout.as_ref();
                let count = layout.map_or(0, |l| l.cells.len());
                let edit = match k {
                    "list" => Edit::List(flag(s)?),
                    "shape" => {
                        let (a, b) = pair(s)?;
                        Edit::Reshape(index(a, cells::SIDE)? + 1, index(b, cells::SIDE)? + 1)
                    }
                    "swap" => {
                        let (a, b) = pair(s)?;
                        let (from, to) = (index(a, count)?, index(b, count)?);
                        if from == to || layout.unwrap().cells[from].is_none() { return Err(bad()); }
                        Edit::Move(from, to)
                    }
                    "lanes" => {
                        let (a, names) = pair(s)?;
                        let at = index(a, count)?;
                        let Some(cell @ Cell::Plate { .. }) = &layout.unwrap().cells[at] else { return Err(bad()) };
                        if data.analog_pending { return Err("힘판 자료를 읽고 있어요.".into()); }
                        let (di, _) = cell.resolve(data).ok_or_else(bad)?;
                        Edit::Lanes(at, lanes(names, graph::float::LaneSet::first(data.devices[di].channels.len()))?)
                    }
                    "cop" => {
                        let (a, name) = pair(s)?;
                        let at = index(a, count)?;
                        if !matches!(layout.unwrap().cells[at], Some(Cell::Cop { .. })) { return Err(bad()); }
                        Edit::Cop(at, cells::CopView::parse(name).ok_or_else(bad)?)
                    }
                    "cell" => {
                        let (a, name) = pair(s)?;
                        let at = index(a, count)?;
                        if name == "close" {
                            if layout.unwrap().cells[at].is_none() {
                                return Err(format!("이미 빈 칸이에요. {a}"));
                            }
                            Edit::Close(at)
                        } else if let Some(cell) = cells::plates_cell(data, name) {
                            if !cell.fits(data) { return Err("이 파일에는 그 힘판이 없어요.".into()); }
                            Edit::Drop(at, vec![cell])
                        } else {
                            let i = crate::app::layout::live_view::unique_marker(data, name)?;
                            Edit::Drop(
                                at,
                                vec![cells::marker_cell(data, i, Default::default())
                                    .ok_or_else(bad)?],
                            )
                        }
                    }
                    "enlarge" => Edit::Enlarge(if s == "off" {
                        None
                    } else {
                        let at = index(s, count)?;
                        if layout.unwrap().cells.iter().flatten().count() < 2 {
                            return Err("확대하려면 그래프가 두 칸 이상 필요해요.".into());
                        }
                        if layout.unwrap().cells[at].is_none() {
                            return Err(bad());
                        }
                        Some(at)
                    }),
                    _ => match s {
                        "joints" => Edit::FillJoints,
                        "channels" => Edit::Load(Layout::channels()),
                        "combined" => Edit::Load(Layout::stacked(vec![Cell::Combined])),
                        "tracks" => Edit::Load(Layout::stacked(vec![Cell::Tracks])),
                        "plates"
                            if data
                                .devices
                                .iter()
                                .any(|d| d.plate.is_some() && !d.channels.is_empty()) =>
                        {
                            Edit::Load(Layout::plates(data))
                        }
                        "emg" => Edit::Fill(
                            data.devices
                                .iter()
                                .position(|d| d.plate.is_none() && !d.channels.is_empty())
                                .ok_or_else(bad)?,
                        ),
                        _ => return Err(bad()),
                    },
                };
                v.graph.layout.get_or_insert_with(Layout::channels);
                v.graph.apply(data, edit);
            }
            _ => return Err(bad()),
        }
        Ok(())
    }
}
