//! Active-view commands. Only fixed-size state and current-frame lookups here.
use crate::app::{dock, egui, graph, layout_tabs::TabAction, Pane, TakViewerApp};
use crate::platform::control::Request;
use crate::pictures::shot::PlateChange;
use serde_json::{json, Value};
mod display;
#[cfg(test)]
mod tests;

const PANELS: &[(&str, Pane)] = &[
    ("explorer", Pane::Explorer),
    ("labeling", Pane::Labeling),
    ("markersets", Pane::Markersets),
    ("edit-tools", Pane::EditTools),
    ("selected", Pane::Selected),
    ("graph", Pane::Graph),
    ("comments", Pane::Comments),
    ("anatomy", Pane::Anatomy),
];

macro_rules! switches {
 ($($name:literal=>$($field:ident).+),+) => {
 const FLAGS:&[&str]=&[$($name),+];
 fn switch(app:&mut TakViewerApp,name:&str,value:&str)->Result<(),String>{
 match name { $($name=>app.settings.scene.$($field).+ = flag(value)?,)+ _=>unreachable!() }
 Ok(())
 }
 }
}
switches!("names"=>names,"grid"=>grid,"axes"=>axes,"sticks"=>sticks,"unlabeled"=>unlabeled,
 "standard-sticks"=>standard_sticks,"bones"=>bones,"asset-names"=>asset_names,
 "measurements"=>measurements,"marker-colors"=>marker_colors,"com"=>center_of_mass,"history"=>history,
 "anatomy"=>anatomy,"xray"=>anatomy_display.xray,
 "stretch"=>anatomy_display.stretch,"gap-lines"=>anatomy_display.gap_lines);

const ACTIONS: &[(&str, &str)] = &[
    ("tab", "new|close|reopen"),
    ("close", "others|saved|all"),
    ("rename", "NAME"),
    ("move", "TAB_NUMBER"),
    ("view", "new|detach"),
    ("overlay", "all|2|3 (remove)"),
    ("shown", "1|2|3,on|off"),
    ("playing", "on|off"),
    ("speed", "0.1..8"),
    ("reverse", "on|off"),
    ("working-range", "FIRST,LAST|all"),
    ("gap", "next|previous"),
    ("select", "visible"),
    ("preset", "perspective|front|back|left|right|top|bottom"),
    ("orbit", "DX,DY"),
    ("pan", "DX,DY"),
    ("zoom", "SCROLL"),
    ("fit", "all|frame|selection"),
    ("follow", "on|off"),
    ("panels", "reset|left|bottom|right (toggle side)"),
    ("panel", "NAME,on|off"),
    ("graph", "channels|combined|tracks|plates|emg|joints"),
    ("shape", "ROWS,COLS"),
    ("swap", "FROM,TO"),
    ("lanes", "CELL,Fx,Fy,Fz,Mx,My,Mz (subset)"),
    ("cell", "N,MARKER|N,uid:HEX|N,name:TEXT|N,plates[:0..2]|N,cop[:PLATE][:time|floor]|N,close"),
    ("cop", "CELL,time|floor"),
    ("combine", "PLATE_NUMBERS|none (force plates to add up)"),
    ("enlarge", "N|off"),
    ("list", "on|off"),
    ("time", "FIRST,LAST|range|all"),
    ("values", "FACTOR|auto|CELL,LANE,DY"),
    ("lock", "on|off"),
    ("float", "on|off"),
    ("opacity", "0..100"),
    ("lines", "Fx,Fy,Fz,Mx,My,Mz (subset)"),
    ("plate", "N|off"),
    ("arrow-size", "0..1000|file"),
    ("minimum-force", "NUMBER>=0|file"),
    ("static", "FILE.takm|auto"),
    ("skeleton", "NAME"),
    ("layers", "4 bits (muscles,bones,connective,head)"),
    ("search", "TEXT"),
    ("pick", "IDS|none"),
    ("hide", "IDS|none"),
    ("expand", "NAME"),
    ("joint", "REFERENCE,MOVING|none"),
];

pub(super) fn setting_name(setting: &str) -> Option<&'static str> {
    let (name, _) = setting.split_once('=')?;
    FLAGS.iter().copied().chain(PlateChange::SWITCHES).chain(ACTIONS.iter().map(|p| p.0)).find(|&key| key == name)
}

pub(crate) fn catalog() -> Value {
    let flags = FLAGS.iter().copied().chain(PlateChange::SWITCHES).collect::<Vec<_>>();
    json!({"on_off":flags,"values":ACTIONS.iter().copied().collect::<std::collections::BTreeMap<_,_>>(),
 "panels":PANELS.iter().map(|p|p.0).collect::<Vec<_>>()})
}
fn flag(s: &str) -> Result<bool, String> {
    match s {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("on 또는 off를 써 주세요. {s}")),
    }
}
fn pair(s: &str) -> Result<(&str, &str), String> {
    s.split_once(',')
        .ok_or_else(|| format!("쉼표로 두 값을 나눠 주세요. {s}"))
}
fn index(s: &str, n: usize) -> Result<usize, String> {
    s.parse::<usize>()
        .ok()
        .filter(|x| (1..=n).contains(x))
        .map(|x| x - 1)
        .ok_or_else(|| format!("번호를 확인해 주세요. {s}"))
}
fn scalar(s: &str, min: f64, max: f64) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|x| (min..=max).contains(x))
        .ok_or_else(|| format!("{min}~{max} 사이 숫자를 써 주세요. {s}"))
}
impl TakViewerApp {
    pub(in crate::app::layout) fn control_display(&self, ctx: &egui::Context) -> Value {
        let v = self.view();
        let single = self.single_pick();
        json!({"scene":self.settings.scene,"shown":v.shown,"overlays":v.overlays.each_ref().map(Option::is_some),
 "plate":v.plate.map(|i|i+1),"lines":self.settings.plate_channels.get(self.active),"combine":self.combined_numbers(),
 "panels":PANELS.iter().filter(|p|dock::has(&self.dock,p.1)).map(|p|p.0).collect::<Vec<_>>(),
 "float":self.graph_floats(),"opacity":self.settings.graph_opacity,"lock":v.graph_view.lock.is_some(),
 "list":v.graph.list_open,"enlarged":v.graph.enlarged.map(|i|i+1),"layout":v.graph.layout,
 "time":graph::tracks::zoom_extent(ctx,v.file_id),"search":self.anatomy.panel.search,
 "zoomed":v.graph.zoomed(),"scales":v.graph.zoom_scales(),
 "joint":self.anatomy.panel.joint.as_ref().map(|j|(&j.reference,&j.moving)),
 "pick":single.map(|p|p.0),"pick_side":single.and_then(|p|p.1),
 "pick_ids":self.structure_ids(self.anatomy.panel.chosen.iter()),"checks":self.checked_rows(),
 "hidden_ids":self.structure_ids(self.settings.scene.anatomy_display.hidden.iter().copied()),
 "stretch":self.settings.scene.anatomy_display.stretch,
 "hidden_count":self.settings.scene.anatomy_display.hidden.len(),
 "anatomy_ready":v.anatomy.is_some(),"anatomy_lower_only":v.anatomy.as_ref().is_some_and(|a|a.frame.lower_only),
 "anatomy_activity_error":v.anatomy.as_ref().and_then(|a|a.activity.error.as_deref()),
 "anatomy_notes":self.anatomy.driver.as_ref().and_then(|d|d.notes_for(v)).map(|n|n.labels().collect::<Vec<_>>()).unwrap_or_default(),"anatomy_error":self.anatomy.driver.as_ref().and_then(|d|d.error.as_deref()),
 "static":v.data.as_ref().and_then(|d|self.angles.picked_static(&d.take.path)).as_deref(),
 "skeleton":v.chosen_skeleton()})
    }
    pub(super) fn apply_control(
        &mut self,
        setting: &str,
        r: &Request,
        now: f64,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let (k, s) = setting
            .split_once('=')
            .ok_or_else(|| format!("NAME=VALUE로 적어 주세요. {setting} {}", catalog()))?;
        if PlateChange::matches(k) {
            PlateChange::parse(k, s)?.apply(&mut self.settings.scene);
            return Ok(());
        }
        if FLAGS.contains(&k) {
            return switch(self, k, s);
        }
        if !ACTIONS.iter().any(|a| a.0 == k) {
            return Err(format!("알 수 없는 항목이에요. {k} {}", catalog()));
        }
        let bad = || format!("값을 확인해 주세요. {setting}");
        let active = self.active;
        let id = match self.layout_tabs.active_id() {
            Some(id) => id,
            None if matches!(setting, "tab=new" | "tab=reopen") => 0,
            None => return Err("열린 탭이 없어요.".into()),
        };
        match k {
            "close" => self.live_editor_close(s, r, ctx)?,
            "tab" if s == "new" => {
                self.new_layout_tab();
            }
            "tab" if s == "close" => {
                self.check_tab_removal(r)?;
                r.check_deadline()?;
                self.close_layout_tab(id);
                self.finish_live_discard(r, None, ctx)?;
                if self.layout_tabs.tab(id).is_some() {
                    return Err("탭을 닫지 못했어요.".into());
                }
            }
            "tab" if s == "reopen" => {
                let before = self.layout_tabs.closed_items().count();
                self.reopen_layout_item_with_context(ctx);
                if let Some(reason) = self.notice.take() {
                    return Err(reason);
                }
                if self.layout_tabs.closed_items().count() >= before {
                    return Err("다시 열 항목이 없어요.".into());
                }
            }
            "rename" => {
                self.layout_tabs
                    .validate_name(id, s)
                    .map_err(|e| e.message())?;
                self.layout_strip_action(ctx, TabAction::Rename { id, name: s.into() });
            }
            "move" => {
                let to_index = index(s, self.layout_tabs.tabs().len())?;
                self.layout_strip_action(ctx, TabAction::Move { id, to_index });
            }
            "view" if s == "new" => {
                self.add_empty_view(None).map_err(|_| "빈 화면 자리가 없어요.")?;
            }
            "view" if s == "detach" => {
                self.move_view_to_new_tab(active);
                if self.layout_tabs.active_id() == Some(id) {
                    return Err("화면이 둘 이상 필요해요.".into());
                }
            }
            "panels" if s == "reset" => self.reset_panel_layout(),
            "panels" => self.toggle_side(match s {
                "left" => dock::Side::Left,
                "right" => dock::Side::Right,
                "bottom" => dock::Side::Bottom,
                _ => return Err(bad()),
            }),
            "panel" => {
                let (name, on) = pair(s)?;
                let pane = PANELS.iter().find(|p| p.0 == name).ok_or_else(bad)?.1;
                self.set_panel_open(pane, flag(on)?);
            }
            "float" => self.set_graph_float(flag(s)?),
            "opacity" => {
                self.settings.graph_opacity =
                    s.parse::<u8>().ok().filter(|x| *x <= 100).ok_or_else(bad)?
            }
            _ => {
                let v = &mut self.views[active];
                if !crate::app::layout::live_view::ready(v) {
                    return Err("파일을 먼저 열어 주세요.".into());
                }
                let data = v.data.as_ref().unwrap();
                match k {
                    "overlay" => {
                        self.check_live_removal(r)?;
                        r.check_deadline()?;
                        match s {
                            "all" if self.view().has_overlays() => self.overlay_off(active),
                            "2" | "3" => {
                                let i = index(s, 3)? - 1;
                                if self.view().overlays[i].is_none() {
                                    return Err(bad());
                                }
                                self.overlay_off_at(active, i)
                            }
                            _ => return Err(bad()),
                        }
                        self.finish_live_discard(r, None, ctx)?;
                    }
                    "shown" => {
                        let (file, on) = pair(s)?;
                        let i = index(file, 3)?;
                        if !v.has_overlays() || i > 0 && v.overlays[i - 1].is_none() {
                            return Err(bad());
                        }
                        v.shown[i] = flag(on)?;
                    }
                    "playing" => {
                        if v.pb.playing != flag(s)? {
                            v.pb.toggle(now)
                        }
                    }
                    "speed" => v.pb.set_speed(scalar(s, 0.1, 8.)?, now),
                    "reverse" => v.pb.set_reverse(flag(s)?, now),
                    "time" if matches!(s, "range" | "all") => {
                        if s == "range" && v.range.is_none() {
                            return Err(bad());
                        }
                        crate::app::graphs::pane::fit_graph(v, ctx, s == "all");
                    }
                    "working-range" | "time" => {
                        let (a, b) = if s == "all" {
                            (v.pb.first, v.pb.last)
                        } else {
                            let (a, b) = pair(s)?;
                            (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?)
                        };
                        if a < v.pb.first || b > v.pb.last || a > b {
                            return Err(bad());
                        }
                        if k == "time" {
                            graph::tracks::set_zoom(ctx, v.file_id, (a, b), data)
                        } else {
                            v.pb.set_working_range(a, b, now)
                        }
                    }
                    "gap" if matches!(s, "next" | "previous") => {
                        if !v.jump_selected_gap(s == "next", now) {
                            return Err("선택한 마커에 이 방향으로 빈 구간이 없어요.".into());
                        }
                    }
                    "select" if s == "visible" && v.scene_rect.is_positive() => {
                        self.select_visible_linked(active)
                    }
                    "preset" => {
                        v.cam.preset = crate::model::camera::Preset::parse(s).ok_or_else(bad)?
                    }
                    "orbit" | "pan" => {
                        let (x, y) = pair(s)?;
                        let delta = |a| scalar(a, -100000., 100000.).map(|n| n as f32);
                        if k == "orbit" {
                            v.cam.orbit(delta(x)?, delta(y)?)
                        } else if v.display_follow_target().is_some() {
                            return Err("마커 따라가기를 끈 뒤 화면을 이동해 주세요.".into());
                        } else if v.scene_rect.is_positive() {
                            v.cam.pan(delta(x)?, delta(y)?, v.scene_rect)
                        } else {
                            return Err(bad());
                        }
                    }
                    "zoom" => v.cam.zoom(scalar(s, -10000., 10000.)? as f32),
                    "follow" => {
                        if flag(s)? != v.cam.follow {
                            v.toggle_follow()
                        }
                    }
                    "fit" => match s {
                        "all" if data.bounds.is_some() => v.fit_all(),
                        "selection" => {
                            if !v.try_focus_selected() {
                                return Err("현재 프레임에 보이는 마커를 선택해 주세요.".into());
                            }
                        }
                        "frame" => {
                            use crate::pictures::capture;
                            let (lo, hi) =
                                capture::fit_bounds(data, v.pb.frame, capture::Fit::Frame, &[])
                                    .ok_or_else(bad)?;
                            v.cam
                                .frame_box(lo, hi, v.scene_rect.aspect_ratio().max(0.1));
                        }
                        _ => return Err(bad()),
                    },
                    _ => self.display_control(k, s)?,
                }
            }
        }
        Ok(())
    }
}
