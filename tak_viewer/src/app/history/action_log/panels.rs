//! Display and panel settings. Never visit sample, marker or Comment rows here.
use crate::app::{comment_list, egui, explorer, GraphBox, LaneSet, SceneOptions, TakViewerApp, MAX_VIEWS};
use crate::ui::key_focus::other_popup_open;
use crate::model::{action_source::PanelDraw, device_filter, graph_cells, label_increment::IncrementMode};
use crate::storage::ssh::HostState;
use serde::{Serialize, Serializer};
use std::{collections::{BTreeMap, HashSet}, path::PathBuf, sync::Arc};
use tak_core::{edit::fill::FillMethod, signal::Step};

#[derive(Clone, PartialEq, Serialize)]
pub(super) struct Panels {
    marker_order: SharedOrders,
    scene: SceneOptions,
    joint_auto_step: Option<u16>,
    anatomy_stretch: bool,
    #[serde(serialize_with = "hidden_ids")]
    anatomy_hidden: Arc<HashSet<usize>>,
    #[serde(serialize_with = "chosen_ids")]
    anatomy_picks: crate::anatomy::panel::Chosen,
    anatomy_list: crate::anatomy::panel::Listed,
    anatomy_joint: Option<(String, String)>,
    chosen_static: [Option<LogPath>; MAX_VIEWS],
    graph_float: bool,
    graph_opacity: u8,
    graph_boxes: Vec<GraphBox>,
    plate_boxes: Vec<GraphBox>,
    plate_channels: Vec<LaneSet>,
    channel_names: graph_cells::ChannelNames,
    emg_map: [Vec<crate::model::activity::RecordedDevice>; MAX_VIEWS],
    graph_layouts: Vec<graph_cells::Layout>,
    com_auto_dir: bool,
    /// Ticked force plates in the file of each view, as device indexes. No name leaves its take.
    combined_plates: [Vec<usize>; MAX_VIEWS],
    filters: [BTreeMap<usize, Filter>; MAX_VIEWS],
    quick_label: bool,
    increment: IncrementMode,
    link_to_3d: bool,
    reorder: bool,
    tools: [Tools; MAX_VIEWS],
    comment_sort: &'static str,
    comment_descending: bool,
    comment_edit: Option<(usize, u64, &'static str)>,
    type_strip: Option<(usize, u64)>,
    held_comment: Option<(usize, i64, u64)>,
    comment_types: tak_core::comment_types::TypeList,
    explorer: Explorer,
    windows: Windows,
    recordings: crate::app::history::watch::bar::Shown,
}

#[derive(Clone, PartialEq)]
struct SharedOrders(Arc<(Vec<String>, BTreeMap<String, Vec<String>>)>);

impl SharedOrders {
    fn capture(app: &TakViewerApp) -> Self {
        let s = &app.settings;
        if let Some(old) = &app.action_log.screen {
            let cached = &old.window.panels.marker_order;
            if cached.0.0 == s.marker_order && cached.0.1 == s.marker_orders {
                return cached.clone();
            }
        }
        Self(Arc::new((s.marker_order.clone(), s.marker_orders.clone())))
    }
}

impl Serialize for SharedOrders {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(s)
    }
}

// Keep the atlas reference on the drawing thread. Sort only on the writer.
fn hidden_ids<S: Serializer>(ids: &Arc<HashSet<usize>>, s: S) -> Result<S::Ok, S::Error> {
    let mut ids: Vec<_> = ids.iter().copied().collect();
    ids.sort_unstable();
    ids.serialize(s)
}

fn chosen_ids<S: Serializer>(chosen: &crate::anatomy::panel::Chosen, s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(chosen.iter())
}

#[derive(Clone, PartialEq)]
pub(super) struct LogPath(pub(super) PathBuf);

impl Serialize for LogPath {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0.to_string_lossy())
    }
}

#[derive(Clone, PartialEq)]
struct Filter(device_filter::Settings);

impl Serialize for Filter {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde_json::json;
        let steps: Vec<_> = self.0.steps.iter().map(|step| match step {
            Step::Demean => json!({"method":"demean"}),
            Step::Rectify => json!({"method":"rectify"}),
            Step::MovingRms { window_ms } => json!({"method":"moving_rms","window_ms":window_ms}),
            Step::LowPass { cutoff_hz, order, zero_phase } | Step::HighPass { cutoff_hz, order, zero_phase } =>
                json!({"method":if matches!(step, Step::LowPass { .. }) {"low_pass"} else {"high_pass"},
                    "cutoff_hz":cutoff_hz,"order":order,"zero_phase":zero_phase}),
            Step::BandPass { low_hz, high_hz, order, zero_phase } | Step::BandStop { low_hz, high_hz, order, zero_phase } =>
                json!({"method":if matches!(step, Step::BandPass { .. }) {"band_pass"} else {"band_stop"},
                    "low_hz":low_hz,"high_hz":high_hz,"order":order,"zero_phase":zero_phase}),
        }).collect();
        json!({"enabled":self.0.enabled,"show_raw":self.0.show_raw,"steps":steps}).serialize(s)
    }
}

#[derive(Clone, PartialEq, Serialize)]
struct Tools {
    backward: bool,
    forward: bool,
    fragment: bool,
    spike_limit: u32,
    gap_limit: u32,
    asset: Option<tak_core::tak::Uid>,
    method: &'static str,
    max_gap: Option<u32>,
    max_frequency: Option<f64>,
    column_sort: [Option<bool>; 2],
    unlabeled_sort: Option<bool>,
    definition_order: bool,
}

#[derive(Clone, PartialEq, Serialize)]
struct Explorer {
    root_count: usize,
    host_count: usize,
    roots: Vec<(LogPath, Option<String>)>,
    collapsed: bool,
    scope: Option<LogPath>,
    editors_collapsed: bool,
    editors: Vec<(u64, usize, usize, LogPath)>,
    ssh_collapsed: bool,
    hosts: Vec<(String, bool, &'static str)>,
}

#[derive(Clone, PartialEq, Serialize)]
struct Windows {
    settings: bool,
    controls: bool,
    hotkey: bool,
    open_by_path: bool,
    about: bool,
    c3d: Option<tak_core::c3d::Options>,
    updates: bool,
    read_warnings: bool,
    captures_saved: bool,
    unsaved: bool,
    notice: bool,
    error: bool,
    messages: BTreeMap<&'static str, String>,
    menu: Option<&'static str>,
    scene_marker_menu: bool,
    explorer_menu: bool,
    popup: bool,
    capturing: bool,
}

pub(super) fn capture(app: &TakViewerApp, ctx: &egui::Context) -> Panels {
    let s = &app.settings;
    let (_, menu) = PanelDraw::read(ctx);
    let editing = |gap| PanelDraw::shown(ctx, ("number", gap));
    Panels {
        marker_order: SharedOrders::capture(app),
        scene: s.scene.clone(),
        joint_auto_step: app.view().anatomy.as_ref()
            .filter(|scene| s.scene.anatomy_display.joint_scale == 0 && scene.file_id == app.view().file_id)
            .and_then(|scene| scene.legs.auto_step()),
        anatomy_stretch: s.scene.anatomy_display.stretch,
        anatomy_hidden: s.scene.anatomy_display.hidden.clone(),
        anatomy_picks: app.anatomy.panel.chosen.clone(),
        anatomy_list: app.anatomy.panel.listed(),
        anatomy_joint: app.anatomy.panel.joint.as_ref().map(|j| (j.reference.clone(), j.moving.clone())),
        chosen_static: app.views.each_ref().map(|view| view.data.as_ref()
            .and_then(|data| app.angles.picked_static(&data.take.path)).map(|p| LogPath((*p).clone()))),
        graph_float: s.graph_float,
        graph_opacity: s.graph_opacity,
        graph_boxes: s.graph_boxes.clone(),
        plate_boxes: s.plate_boxes.clone(),
        plate_channels: s.plate_channels.clone(),
        channel_names: s.channel_names.clone(),
        emg_map: app.views.each_ref().map(|view| {
            let Some(data) = view.data.as_ref().filter(|_| s.scene.anatomy_display.emg_colors) else {
                return Vec::new();
            };
            crate::model::activity::RecordedDevice::capture(data, &s.emg_bindings, &s.channel_names)
        }),
        graph_layouts: s.graph_layouts(),
        com_auto_dir: s.com_auto_dir,
        combined_plates: app.views.each_ref().map(|view| {
            view.data.as_ref().map_or_else(Vec::new, |data| crate::model::plates::ticked(data, &s.combined_plates))
        }),
        filters: app.views.each_ref().map(|view| {
            let guard = view.filters.lock().unwrap_or_else(|e| e.into_inner());
            guard.devices.iter().map(|(&id, device)| (id, Filter(device.settings.clone()))).collect()
        }),
        quick_label: app.labeling_mode == crate::ui::labeling::LabelingMode::QuickLabel,
        increment: s.labeling_increment,
        link_to_3d: s.labeling_link,
        reorder: app.labeling_reorder,
        tools: std::array::from_fn(|slot| {
            let active = slot == app.active;
            let ui = &app.marker_ui[slot];
            let label = &ui.labeling;
            Tools {
                backward: label.backward,
                forward: label.forward,
                fragment: label.fragment,
                spike_limit: label.spike_limit,
                gap_limit: label.gap_limit,
                asset: label.asset_filter,
                method: match ui.tools.interpolation {
                    FillMethod::Constant => "constant",
                    FillMethod::Linear => "linear",
                    FillMethod::Cubic => "cubic",
                    FillMethod::PatternBased => "pattern_based",
                },
                max_gap: (!active || !editing(true)).then(|| ui.tools.parsed_max_gap()).flatten(),
                max_frequency: (!active || !editing(false)).then(|| ui.tools.max_frequency.trim().parse::<f64>().ok())
                    .flatten().filter(|v| v.is_finite()),
                column_sort: label.coverage_sort,
                unlabeled_sort: label.unlabeled_sort,
                definition_order: label.definition_order,
            }
        }),
        comment_sort: app.comment_sort.key.name(),
        comment_descending: app.comment_sort.desc,
        comment_edit: app.comment_edit.as_ref().map(|e| (e.file_id, e.id, match e.field {
            comment_list::Field::Markers => "markers",
            comment_list::Field::Frames => "frames",
            comment_list::Field::Text => "text",
            comment_list::Field::Type => "type",
        })),
        type_strip: app.type_strip.as_ref().map(|s| (s.file_id, s.id)),
        held_comment: app.hold.as_ref().map(|h| (h.file_id, h.start, h.wraps)),
        comment_types: app.comment_types.types.clone(),
        explorer: Explorer {
            root_count: app.workspace.roots().len(),
            host_count: app.remote.manager.hosts.len(),
            roots: app.workspace.roots().iter().filter(|p| PanelDraw::shown(ctx, ("root", *p))).map(|p| {
                (LogPath(p.clone()), app.workspace.name_of(p).map(str::to_owned))
            }).collect(),
            collapsed: app.explorer.folds().1,
            scope: app.explorer.scope.clone().filter(|p| PanelDraw::shown(ctx, ("root", p))).map(LogPath),
            editors_collapsed: app.explorer.editors_collapsed,
            editors: app.editor_selection.selected.iter()
                .map(|r| (r.tab_id, r.slot, r.file_slot, LogPath(r.path.clone()))).collect(),
            ssh_collapsed: app.remote.manager.collapsed,
            hosts: app.remote.manager.hosts.iter().filter(|h| PanelDraw::shown(ctx, ("host", &h.alias))).map(|host| (host.alias.clone(), host.expanded, match host.state {
                HostState::Off => "off",
                HostState::Connecting => "connecting",
                HostState::Connected => "connected",
                HostState::Lost => "lost",
            })).collect(),
        },
        windows: Windows {
            settings: app.show_settings,
            controls: app.show_help,
            hotkey: app.hotkey_window.open,
            open_by_path: app.path_input.is_some(),
            about: app.anatomy.show_about,
            c3d: app.c3d_window.as_ref().map(|w| w.view.options.clone()),
            updates: app.updater.is_open(),
            read_warnings: app.show_warnings,
            captures_saved: app.capture_done.is_some(),
            unsaved: app.dirty_prompt.is_some(),
            notice: app.notice.is_some(),
            error: app.error.is_some(),
            messages: app.action_log.notices.clone(),
            menu,
            scene_marker_menu: app.scene_marker_menu.is_open(),
            explorer_menu: explorer::menu::is_open(ctx),
            popup: other_popup_open(ctx, egui::Id::NULL),
            capturing: app.capture.is_some(),
        },
        recordings: app.shown_recordings(ctx.input(|i| i.time)),
    }
}

#[cfg(test)]
#[test]
fn joint_scale_captures_only_the_active_take_and_not_a_stale_step() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.settings.scene.anatomy_display.joint_bars = true;
    app.settings.scene.anatomy_display.joint_scale = 0;
    let mut scene = crate::anatomy::SceneFrame::sample(app.view().file_id, 0);
    scene.legs.set_auto_step(Some(400));
    app.view_mut().anatomy = Some(scene);
    let state = serde_json::to_value(capture(&app, &ctx)).unwrap();
    assert_eq!(state["scene"]["anatomy_display"]["joint_scale"], 0);
    assert_eq!(state["joint_auto_step"], 400);
    app.settings.scene.anatomy_display.joint_scale = 200;
    assert_eq!(capture(&app, &ctx).joint_auto_step, None);
    app.settings.scene.anatomy_display.joint_scale = 0;
    app.view_mut().anatomy.as_mut().unwrap().file_id ^= 1;
    assert_eq!(capture(&app, &ctx).joint_auto_step, None);
}

#[cfg(test)]
#[test]
fn ticked_force_plates_are_recorded_without_their_names() {
    use crate::model::plates::tests::{step, ticks, walk};
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.settings.combined_plates = ticks(&["Right", "Elsewhere"]);
    app.views[0].data = Some(Arc::new(walk("a.takm", &step())));
    let panels = serde_json::to_value(capture(&app, &ctx)).unwrap();
    assert_eq!(panels["combined_plates"][0], serde_json::json!([1]));
    assert!(!panels.to_string().contains("Elsewhere") && !panels["combined_plates"].to_string().contains("Right"));
}
