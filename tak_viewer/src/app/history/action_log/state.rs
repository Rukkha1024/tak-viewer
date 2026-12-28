//! Screen values are captured after drawing, including the orbit-only pass.
use super::*;
use crate::ui::graph::conveniences::LockedSelection;
use serde::Serialize;
use std::sync::Arc;

pub(super) fn rect(r: egui::Rect) -> Option<[f32; 4]> {
    r.is_finite().then_some([r.left(), r.top(), r.right(), r.bottom()])
}

#[derive(PartialEq, Serialize)]
pub(super) struct Surface {
    pub(super) window: Option<[f32; 4]>,
    pub(super) nodes: Vec<Node>,
}

#[derive(PartialEq, Serialize)]
pub(super) enum Node {
    Empty,
    Horizontal(f32),
    Vertical(f32),
    Leaf { tabs: Vec<Pane>, active: usize, rect: Option<[f32; 4]> },
}

fn surfaces(app: &TakViewerApp) -> Vec<Surface> {
    use egui_dock::Node as N;
    app.dock
        .iter_surfaces()
        .map(|s| Surface {
            window: match s {
                egui_dock::Surface::Window(_, w) => rect(w.rect()),
                _ => None,
            },
            nodes: s
                .node_tree()
                .into_iter()
                .flat_map(|t| t.iter())
                .map(|n| match n {
                    N::Empty => Node::Empty,
                    N::Horizontal { fraction, .. } => Node::Horizontal(*fraction),
                    N::Vertical { fraction, .. } => Node::Vertical(*fraction),
                    N::Leaf { tabs, active, .. } => {
                        Node::Leaf { tabs: tabs.clone(), active: active.0, rect: n.rect().and_then(rect) }
                    }
                })
                .collect(),
        })
        .collect()
}

#[derive(PartialEq, Serialize)]
struct File {
    file_id: usize,
    path: Option<panels::LogPath>,
    target: Option<panels::LogPath>,
    size: Option<u64>,
    modified: Option<std::time::SystemTime>,
    unsaved: Option<bool>,
    progress: Option<i64>,
    preview: bool,
    analog_pending: bool,
    loading: bool,
}

impl File {
    fn of(v: &View) -> Self {
        let data = v.data.as_ref();
        let stamp = v.source_stamp.as_ref().and_then(|s| s.try_lock().ok()?.clone());
        Self {
            file_id: v.file_id,
            path: v.path().map(|p| panels::LogPath(p.to_owned())),
            target: v.target().map(|p| panels::LogPath(p.to_owned())),
            size: stamp.as_ref().map(|s| s.1).or_else(|| data.map(|d| d.take.file_size)),
            modified: stamp.and_then(|s| s.2),
            unsaved: v.try_unsaved(),
            progress: v.take_progress().and_then(|s| s.0),
            preview: v.is_ssh_preview(),
            analog_pending: data.is_some_and(|d| d.analog_pending),
            loading: v.loading.is_some() || v.remote_loading.is_some() || v.waiting_shared_path().is_some(),
        }
    }
}

struct CommentIds(Arc<BTreeMap<u64, u64>>);

impl PartialEq for CommentIds {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Serialize for CommentIds {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.0.keys())
    }
}

#[derive(PartialEq, Serialize)]
pub(super) struct Still {
    file: File,
    overlays: [Option<File>; views::OVERLAY_LIMIT],
    overlay_targets: [Option<panels::LogPath>; views::OVERLAY_LIMIT],
    shown: [bool; views::FILE_SLOTS],
    tag_pick: Option<usize>,
    playing: bool,
    reverse: bool,
    looping: bool,
    speed: f64,
    rate: f64,
    primary: Option<usize>,
    selected: Vec<usize>,
    order: Vec<usize>,
    comment: Option<u64>,
    comments: CommentIds,
    armed: Option<([u8; 16], i32)>,
    linked: [Option<[u8; 16]>; 2],
    anchors: [Option<[u8; 16]>; 2],
    plate: Option<usize>,
    graph: Option<crate::model::graph_cells::Layout>,
    enlarged: Option<usize>,
    list_open: bool,
    closed_groups: [bool; 4],
    expanded: BTreeSet<usize>,
    #[serde(serialize_with = "serialize_folds")]
    group_folds: Arc<Vec<usize>>,
    boxes: (Option<usize>, bool),
    lock: Option<LockedSelection>,
    #[serde(skip)]
    graph_visible: bool,
    #[serde(skip)]
    plate_visible: bool,
}

fn serialize_folds<S: serde::Serializer>(ids: &Arc<Vec<usize>>, s: S) -> Result<S::Ok, S::Error> {
    ids.as_slice().serialize(s)
}

impl Still {
    fn of(v: &View, tag_pick: Option<usize>, previous: Option<&Picture>) -> Self {
        let pick = v.labels.linked_pick;
        Self {
            file: File::of(v),
            overlays: v.overlays.each_ref().map(|o| o.as_ref().map(|o| File::of(o.owner()))),
            overlay_targets: std::array::from_fn(|i| {
                v.overlay_target_at(i).map(|p| panels::LogPath(p.to_owned()))
            }),
            shown: v.shown,
            tag_pick,
            playing: v.pb.playing,
            reverse: v.pb.controls().reverse(),
            looping: v.pb.looping,
            speed: v.pb.speed,
            rate: v.pb.rate,
            primary: v.primary,
            selected: v.selected.iter().copied().collect(),
            order: v.selection_order.clone(),
            comment: v.picked,
            comments: CommentIds(v.comment_selection.shared_ranks()),
            armed: v.armed_label.map(|k| (k.parent, k.slot)),
            linked: [pick.asset, pick.track],
            anchors: v.labels.list_selection.each_ref().map(|s| s.anchor),
            plate: v.plate,
            graph: v.graph.layout.clone(),
            enlarged: v.graph.enlarged,
            list_open: v.graph.list_open,
            lock: v.graph_view.lock.clone(),
            closed_groups: v.graph.closed_groups,
            expanded: v.graph.expanded.iter().copied().collect(),
            group_folds: previous.map(|p| &p.still.group_folds)
                .filter(|ids| ids.len() == v.labels.collapsed.len() && ids.iter().all(|i| v.labels.collapsed.contains(i)))
                .cloned().unwrap_or_else(|| {
                    let mut ids: Vec<_> = v.labels.collapsed.iter().copied().collect();
                    ids.sort_unstable();
                    Arc::new(ids)
                }),
            boxes: v.graph.log_boxes(),
            graph_visible: v.graph_rect.and_then(rect).is_some(),
            plate_visible: v.plate_rect.and_then(rect).is_some(),
        }
    }
}

#[derive(PartialEq)]
pub(super) struct Picture {
    pub(super) graph_rect: Option<[f32; 4]>,
    pub(super) plate_rect: Option<[f32; 4]>,
    pub(super) list_scroll: f32,
    pub(super) still: Still,
    pub(super) drawn: scene::Drawn,
    pub(super) motion: Motion,
    pub(super) pending_camera: Option<ActionSource>,
}

impl Picture {
    fn capture(v: &View, ctx: &egui::Context, drawn: Option<scene::Drawn>, pick: Option<usize>, previous: Option<&Picture>) -> Self {
        let motion = Motion::of(ctx, v).unwrap_or(Motion {
            id: v.file_id,
            frame: v.pb.frame,
            camera: v.cam,
            range: v.range,
            working: v.pb.working_range(),
            graph_time: [None; 4],
            graph_value: v.graph.zoom_scales(),
            graph_scroll: (0., None),
        });
        let drawn = drawn.unwrap_or_else(|| scene::Drawn {
            camera: v.cam,
            center: v.follow_target.filter(|_| v.cam.follow).unwrap_or(v.cam.pivot),
            frame: v.data.as_ref().map_or(v.pb.frame, |d| d.display_frame(v.pb.frame)),
            rect: v.scene_rect,
            scale: v.cam.view(v.scene_rect).focal_px,
        });
        Self {
            graph_rect: v.graph_rect.and_then(rect),
            plate_rect: v.plate_rect.and_then(rect),
            list_scroll: v.graph.list_scroll, still: Still::of(v, pick, previous), drawn, motion,
            pending_camera: None,
        }
    }

    fn json(&self) -> Value {
        let d = self.drawn;
        let m = &self.motion;
        let mut view = json!(self.still);
        view["list_scroll"] = json!(self.list_scroll);
        view["graph_rect"] = json!(self.graph_rect);
        view["plate_rect"] = json!(self.plate_rect);
        let mut camera = camera_json(d.camera);
        camera["center"] = json!([d.center.x, d.center.y, d.center.z]);
        camera["rect"] = json!(rect(d.rect));
        camera["scale"] = json!(d.scale);
        view["camera"] = camera;
        view["cursor"] = json!(m.frame);
        view["frame"] = json!(d.frame);
        view["range"] = json!(m.range);
        view["working_range"] = json!(m.working);
        view["graph_time"] = json!(m.graph_time);
        view["graph_value"] = json!(m.graph_value);
        view["graph_scroll"] = json!(m.graph_scroll.0);
        view
    }
}

#[derive(PartialEq, Serialize)]
pub(super) struct Window {
    active_view: usize,
    layout_tab: Option<u64>,
    tabs: Vec<(u64, String, Option<dock::EditorLayout>)>,
    pub(super) dock: Vec<Surface>,
    hidden: dock::Hidden,
    places: Option<dock::Places>,
    pub(super) label_split: f32,
    pub(super) strip: (Option<u64>, Option<u64>, f32),
    minimized: Option<bool>,
    maximized: Option<bool>,
    outer: Option<[f32; 4]>,
    inner: Option<[f32; 4]>,
    pixels_per_point: f32,
    zoom: f32,
    pub(super) panels: panels::Panels,
}

impl Window {
    fn same_dock(&self, other: &Self) -> bool {
        self.dock.len() == other.dock.len() && self.dock.iter().zip(&other.dock).all(|(a,b)| {
            a.window.is_some() == b.window.is_some() && a.nodes.len() == b.nodes.len()
                && a.nodes.iter().zip(&b.nodes).all(|(x,y)| match (x,y) {
                    (Node::Horizontal(_), Node::Horizontal(_)) | (Node::Vertical(_), Node::Vertical(_)) => true,
                    (Node::Leaf { tabs, active, rect }, Node::Leaf { tabs: t, active: i, rect: r }) =>
                        tabs == t && active == i && rect.is_some() == r.is_some(),
                    _ => x == y,
                })
        })
    }

    fn same_controls(&self, other: &Self) -> bool {
        self.same_dock(other) && self.strip.0 == other.strip.0 && self.strip.1 == other.strip.1
            && self.active_view == other.active_view && self.layout_tab == other.layout_tab
            && self.tabs == other.tabs && self.hidden == other.hidden && self.places == other.places
            && self.minimized == other.minimized && self.maximized == other.maximized
            && self.outer == other.outer && self.inner == other.inner
            && self.pixels_per_point == other.pixels_per_point && self.zoom == other.zoom
            && self.panels == other.panels
    }
}

pub(super) struct Screen {
    pub(super) scroll: [f32; crate::model::action_source::Scroll::COUNT],
    pub(super) window: Window,
    pub(super) views: Vec<Picture>,
    hidden_views: Vec<(u64, usize, Vec<Picture>)>,
}

impl Screen {
    pub(super) fn capture(app: &TakViewerApp, ctx: &egui::Context) -> Self {
        let tabs = app.layout_tabs.tabs();
        let window = Window {
            active_view: app.active + 1,
            layout_tab: app.layout_tabs.active_id(),
            tabs: tabs
                .iter()
                .map(|t| (t.id, t.name.clone(), t.layout.as_ref().map(|r| r.layout.clone())))
                .collect(),
            dock: surfaces(app),
            hidden: app.hidden.clone(),
            places: app.settings.panel_places.clone(),
            label_split: app.settings.label_split,
            outer: ctx.input(|i| i.viewport().outer_rect.and_then(rect)),
            strip: app.layout_strip.action_state(),
            minimized: ctx.input(|i| i.viewport().minimized),
            maximized: ctx.input(|i| i.viewport().maximized),
            inner: rect(ctx.screen_rect()),
            pixels_per_point: ctx.pixels_per_point(),
            zoom: ctx.zoom_factor(),
            panels: panels::capture(app, ctx),
        };
        let views = app
            .views
            .iter()
            .enumerate()
            .map(|(s, v)| {
                let mut picture = Picture::capture(v, ctx, app.action_log.drawn[s], app.view_pick_order(s),
                    app.action_log.screen.as_ref().and_then(|old| old.views.get(s)));
                // Focus, follow and double-click can change the camera after scene painting.
                if picture.drawn.camera != picture.motion.camera {
                    picture.pending_camera = app.action_log.motion_sources.get(&(s, MotionKind::Camera)).copied();
                }
                picture
            })
            .collect();
        let hidden_views = tabs
            .iter()
            .filter_map(|t| {
                let r = t.layout.as_ref()?;
                let old = app.action_log.screen.as_ref()
                    .and_then(|screen| screen.hidden_views.iter().find(|(id, _, _)| *id == t.id));
                Some((t.id, r.active + 1, r.views.iter().enumerate().map(|(i,v)|
                    Picture::capture(v, ctx, None, None, old.and_then(|(_, _, views)| views.get(i)))).collect()))
            })
            .collect();
        Self { window, views, hidden_views, scroll: crate::model::action_source::PanelDraw::read(ctx).0 }
    }

    pub(super) fn json(&self) -> Value {
        let mut value = json!(self.window);
        // Older viewers read exactly seven places.
        let [rest @ .., anatomy] = &self.scroll;
        value["panels"]["scroll"] = json!(rest);
        value["panels"]["anatomy_scroll"] = json!(anatomy);
        value["views"] = json!(self.views.iter().map(Picture::json).collect::<Vec<_>>());
        value["hidden_views"] = json!(self
            .hidden_views
            .iter()
            .map(|(id, active, views)| json!({
                "layout_tab": id, "active_view": active,
                "views": views.iter().map(Picture::json).collect::<Vec<_>>()
            }))
            .collect::<Vec<_>>());
        value
    }

    fn reset(&self, old: &Self) -> bool {
        self.window.layout_tab != old.window.layout_tab
            || self.views.iter().zip(&old.views).any(|(a, b)| {
                let (a, b) = (&a.still, &b.still);
                a.file.file_id != b.file.file_id
                    || a.file.path != b.file.path
                    || a.file.preview != b.file.preview
                    || a.overlays != b.overlays
            })
    }
}

impl TakViewerApp {
    #[cfg(test)]
    pub(in crate::app) fn recorded_state(&self) -> Value {
        self.action_log.screen.as_ref().unwrap().json()
    }

    #[cfg(test)]
    pub(in crate::app) fn recorded_seq(&self) -> u64 {
        self.action_log.writer.as_ref().unwrap().sequence()
    }

    pub(super) fn record_screen(&mut self, ctx: &egui::Context) {
        if let Some(delay) = self.action_log.writer.as_ref().and_then(Writer::retry_delay) {
            ctx.request_repaint_after(delay);
            return;
        }
        let next = Arc::new(Screen::capture(self, ctx));
        // egui applies its zoom shortcut at the start of the following pass.
        if let Some(before) = self.action_log.screen.as_ref().map(|s| s.window.zoom)
            .filter(|&before| before != next.window.zoom) {
            let source = self.action_log.zoom_key.unwrap_or_else(unknown_source);
            self.log_action_from(source, "ui_zoom", "Changed text size",
                || json!({"before":before, "after":next.window.zoom}));
        }
        self.action_log.zoom_key = ctx.options(|o| o.zoom_with_keyboard).then(|| ctx.input(|i|
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key: key @ (Key::Plus | Key::Equals | Key::Minus | Key::Num0),
                    modifiers, pressed: true, .. } if modifiers.command => Some(ActionSource::key(*key, *modifiers)),
                _ => None,
            }))).flatten();
        let log = &mut self.action_log;
        let old = log.screen.replace(next.clone());
        let full = log.needs_full_state() || old.as_ref().is_none_or(|o| next.reset(o));
        if !full {
            let before = old.as_ref().unwrap();
            log.paths(before, &next);
            if before.window.same_controls(&next.window)
                && before.hidden_views == next.hidden_views
                && before.views.iter().zip(&next.views).all(|(a, b)| a.still == b.still)
            {
                return;
            }
        }
        log.state(ActionSource::program(), full, || {
            move || {
                let mut state = next.json();
                if !full {
                    let old = old.unwrap();
                    let previous = old.json();
                    let fields = state.as_object_mut().unwrap();
                    fields.remove("label_split");
                    if old.window.same_dock(&next.window) { fields.remove("dock"); }
                    if old.window.strip.0 == next.window.strip.0 && old.window.strip.1 == next.window.strip.1 {
                        fields.remove("strip");
                    }
                    // Motion samples already own the changing fields of each view.
                    let mut views = json!({});
                    for (slot, view) in state["views"].as_array_mut().unwrap().iter_mut().enumerate() {
                        let fields = view.as_object_mut().unwrap();
                        fields.retain(|k, v| {
                            if matches!(k.as_str(), "graph_rect" | "plate_rect") && !v.is_null() {
                                return false;
                            }
                            !matches!(
                                k.as_str(),
                                "frame"
                                    | "cursor"
                                    | "camera"
                                    | "range"
                                    | "working_range"
                                    | "graph_time"
                                    | "graph_value"
                                    | "graph_scroll" | "list_scroll"
                            ) && previous["views"][slot].get(k) != Some(v)
                        });
                        if !fields.is_empty() {
                            views[slot.to_string()] = view.take();
                        }
                    }
                    state.as_object_mut().unwrap().remove("views");
                    if views != json!({}) {
                        state["views"] = views;
                    }
                    let panels = state["panels"].as_object_mut().unwrap();
                    panels.retain(|k, v| !matches!(k.as_str(), "scroll" | "anatomy_scroll") && previous["panels"].get(k) != Some(v));
                    if panels.is_empty() {
                        state.as_object_mut().unwrap().remove("panels");
                    }
                    state.as_object_mut().unwrap().retain(|k, v| previous.get(k) != Some(v));
                }
                json!({"state": state})
            }
        });
    }
}
