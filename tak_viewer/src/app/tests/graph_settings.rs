use crate::app::*;

/// app.ron as v0.98.1 declares it: the same fields, and the cell kinds it knows. It has to read
/// everything a later version writes, or that version's user loses the saved folders.
mod v098 {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum Cell {
        Plate { device: String, lanes: LaneSet },
        Channel { device: String, channel: String },
        ChannelIndex { device: String, index: usize },
    }
    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Layout {
        pub name: String,
        pub rows: usize,
        pub cols: usize,
        pub cells: Vec<Option<Cell>>,
    }
    #[derive(Default, Serialize, Deserialize)]
    #[serde(default)]
    pub struct Settings {
        pub scene: SceneOptions,
        pub recent: Vec<String>,
        pub ssh_platforms: BTreeMap<String, String>,
        pub ssh_python: BTreeMap<String, crate::storage::ssh::PythonSetting>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub workspace: Option<String>,
        pub workspace_roots: Vec<String>,
        pub workspace_open: Vec<String>,
        pub workspace_names: BTreeMap<String, String>,
        pub recent_workspaces: Vec<String>,
        pub layout: Option<DockState<Pane>>,
        pub layout_version: u32,
        pub label_split: f32,
        pub hidden: dock::Hidden,
        pub views: Vec<(u8, String)>,
        pub active_view: u8,
        pub layout_tabs: Option<Vec<SavedLayoutTab>>,
        pub active_layout_tab: usize,
        pub file_memory: Vec<Spot>,
        pub speed: f64,
        pub graph_float: bool,
        pub graph_opacity: u8,
        pub graph_boxes: Vec<GraphBox>,
        pub plate_boxes: Vec<GraphBox>,
        pub plate_channels: Vec<LaneSet>,
        pub device_layouts: Vec<Layout>,
        pub channel_names: BTreeMap<String, BTreeMap<usize, String>>,
        pub labeling_increment: crate::model::label_increment::IncrementMode,
        pub labeling_link: bool,
        pub graph_layout: graph::tracks::Layout,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub marker_order: Vec<String>,
        pub marker_orders: BTreeMap<String, Vec<String>>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        pub comment_hotkeys: BTreeMap<String, String>,
    }

    /// Settings a v0.98.1 user could have.
    pub fn sample() -> Settings {
        let plate = Cell::Plate { device: "Force plate 1".into(), lanes: LaneSet::first(6) };
        let emg = |index| Cell::ChannelIndex { device: "EMG box".into(), index };
        let old = Cell::Channel { device: "아날로그 장치 1".into(), channel: "AnalogChannel0".into() };
        Settings {
            workspace_roots: vec!["C:\\Example\\one".into(), "/example/two".into()],
            workspace_open: vec!["/example/two".into()],
            workspace_names: BTreeMap::from([("/example/two".into(), "둘째 \"폴더\"".into())]),
            layout: Some(dock::default_layout()),
            layout_version: dock::LAYOUT_VERSION,
            speed: 0.5,
            graph_opacity: 37,
            device_layouts: vec![
                Layout { name: "Gait".into(), rows: 2, cols: 2, cells: vec![Some(plate), None, Some(emg(3)), Some(old)] },
                Layout { name: "EMG 16".into(), rows: 4, cols: 4, cells: (0..16).map(|i| Some(emg(i))).collect() },
            ],
            channel_names: BTreeMap::from([("EMG box".into(), BTreeMap::from([(0, "L TA".into()), (3, "L GM".into())]))]),
            ..Default::default()
        }
    }
}

#[test]
fn v098_settings_text_loads_presets_folders_and_names() {
    let text = ron::to_string(&v098::sample()).unwrap();
    let mut s: Settings = ron::from_str(&text).unwrap();
    s.migrate();
    let old = v098::sample();
    assert_eq!((&s.workspace_roots, &s.workspace_open, &s.workspace_names), (&old.workspace_roots, &old.workspace_open, &old.workspace_names));
    assert_eq!((s.channel_names.clone(), s.graph_opacity, s.speed), (old.channel_names, 37, 0.5));
    let presets = s.graph_layouts();
    assert_eq!(presets.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Gait", "EMG 16"]);
    assert!(presets.iter().all(|l| l.chosen), "an old preset keeps its shape");
    assert!(presets.iter().zip(&s.device_layouts).all(|(new, old)| new.cells == old.cells && !old.chosen));
    // Nothing is moved until the user changes a preset, so the saved text stays as it was.
    let saved = ron::to_string(&s).unwrap();
    assert!(!saved.contains("graph_layouts") && !saved.contains("graph_start") && !saved.contains("chosen"));
    s.device_layouts.remove(0);
    assert_eq!(s.graph_layouts().len(), 1, "the Devices pane still owns the list");
    s.graph_layouts_mut().clear();
    assert_eq!((s.graph_layouts().len(), s.device_layouts.len()), (0, 1), "the old list stays for older versions");
    let back: Settings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
    assert!(back.graph_layouts().is_empty(), "a deleted preset does not return");
}

#[test]
fn graph_layout_combined_and_tracks_become_the_first_arrangement() {
    use crate::model::graph_cells::{Axes, Cell, Layout};
    for (name, cell) in [
        ("Channels", Cell::Selected { axes: Axes::default() }),
        ("Combined", Cell::Combined),
        ("Tracks", Cell::Tracks),
    ] {
        let mut s: Settings = ron::from_str(&format!("(graph_layout:{name},workspace_roots:[\"/example\"])")).unwrap();
        s.migrate();
        assert_eq!(s.graph_start(), Layout::stacked(vec![cell]));
        s.graph_start = Some(Layout::stacked(vec![Cell::Tracks, Cell::Combined]));
        let back: Settings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.graph_start(), s.graph_start(), "the last arrangement wins");
        assert!(ron::to_string(&back).unwrap().contains(&format!("graph_layout:{name}")));
    }
}

#[test]
fn new_settings_text_still_loads_in_the_old_shape() {
    use crate::model::graph_cells::{Axes, Cell, Joint, Layout, Side};
    use tak_core::biomech::direction::Horizontal;
    let mut s: Settings = ron::from_str(&ron::to_string(&v098::sample()).unwrap()).unwrap();
    s.migrate();
    let mut all = Layout::stacked(vec![
        Cell::Selected { axes: Axes::only(1) },
        Cell::Marker { name: "L\"HEE\\".into(), group: "표식 (1)".into(), uid: Some([7; 16]), binding: None, axes: Axes::default() },
        Cell::Combined,
        Cell::Tracks,
        Cell::ChannelIndex { device: "EMG box".into(), index: 3 },
        Cell::com(Axes::only(0), Some(Horizontal::X)),
        Cell::Joint { joint: Joint::Ankle, side: Side::R },
    ]);
    s.graph_start = Some(all.clone());
    all.name = "새 배치 \"1\"".into();
    all.reshape(4, 2);
    s.graph_layouts_mut().push(all.clone());
    let text = ron::to_string(&s).unwrap();

    let old: v098::Settings = ron::from_str(&text).expect("v0.98.1 reads the new text");
    let sample = v098::sample();
    assert_eq!((&old.workspace_roots, &old.workspace_open, &old.workspace_names), (&sample.workspace_roots, &sample.workspace_open, &sample.workspace_names));
    assert_eq!((&old.device_layouts, &old.channel_names), (&sample.device_layouts, &sample.channel_names));

    // The danger is real: the same cells in the old field lose every setting there.
    s.device_layouts.push(all.clone());
    assert!(ron::from_str::<v098::Settings>(&ron::to_string(&s).unwrap()).is_err());

    // Here nothing is lost, except the UID, which belongs to one file.
    let back: Settings = ron::from_str(&text).unwrap();
    let uid = all.cells.iter_mut().flatten().find_map(|cell| if let Cell::Marker { uid, .. } = cell { Some(uid) } else { None });
    *uid.expect("the marker cell") = None;
    assert_eq!(back.graph_layouts().last(), Some(&all));
    assert_eq!(back.graph_layouts().len(), 3);

    // v0.98.1 saves: it drops what it does not know, and the old presets come back here.
    let again: Settings = ron::from_str(&ron::to_string(&old).unwrap()).unwrap();
    assert_eq!(again.graph_layouts().iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Gait", "EMG 16"]);
    assert_eq!((&again.workspace_roots, &again.channel_names), (&s.workspace_roots, &s.channel_names));
}

/// v0.98.2 to v0.104.1 keep graph layouts as texts and know seven cell kinds.
#[test]
fn body_cells_cost_a_v0104_viewer_only_their_own_layouts() {
    use crate::model::graph_cells::{Axes, Cell, Joint, Layout, Side};
    #[derive(Deserialize)]
    #[allow(dead_code)]
    enum OldCell {
        Plate { device: String, lanes: LaneSet },
        Channel { device: String, channel: String },
        ChannelIndex { device: String, index: usize },
        Selected { axes: Axes },
        Marker { name: String, group: String, axes: Axes },
        Combined,
        Tracks,
    }
    #[derive(Deserialize)]
    struct OldLayout { name: String, #[allow(dead_code)] cells: Vec<Option<OldCell>> }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Old { workspace_roots: Vec<String>, device_layouts: Vec<v098::Layout>, graph_layouts: Option<Vec<String>>, graph_start: Option<String> }

    let mut s: Settings = ron::from_str(&ron::to_string(&v098::sample()).unwrap()).unwrap();
    s.migrate();
    let named = |name: &str, cells| Layout { name: name.into(), ..Layout::stacked(cells) };
    for layout in [
        named("COM", vec![Cell::com(Axes::default(), None)]),
        named("Knees", Joint::Knee.sides().to_vec()),
        named("Heels", vec![Cell::Selected { axes: Axes::only(1) }]),
    ] {
        s.change_graph_layouts(crate::ui::graph::cells::Preset::Save(layout));
    }
    s.graph_start = Some(Layout::stacked(vec![Cell::Joint { joint: Joint::Hip, side: Side::L }]));
    let text = ron::to_string(&s).unwrap();
    let old: Old = ron::from_str(&text).unwrap();
    assert_eq!(old.workspace_roots, v098::sample().workspace_roots);
    assert_eq!(old.device_layouts, v098::sample().device_layouts, "no new kind in the field v0.98.1 reads");
    let known: Vec<_> = old.graph_layouts.unwrap().iter().filter_map(|t| ron::from_str::<OldLayout>(t).ok()).map(|l| l.name).collect();
    assert_eq!(known, ["Gait", "EMG 16", "Heels"]);
    assert!(ron::from_str::<OldLayout>(&old.graph_start.unwrap()).is_err(), "it opens with `Selected`");
    let back: Settings = ron::from_str(&text).unwrap();
    assert_eq!((back.graph_layouts(), back.graph_start()), (s.graph_layouts(), s.graph_start()));
}

/// v0.104.2 to v0.157.0 know nine cell kinds and no ticks of force plates.
#[test]
fn combined_plates_cost_a_v0157_viewer_only_their_own_layouts() {
    use crate::model::graph_cells::{Axes, Cell, CopView, Joint, Layout, Side};
    #[derive(Deserialize)]
    #[allow(dead_code)]
    enum OldCell {
        Plate { device: String, lanes: LaneSet },
        Channel { device: String, channel: String },
        ChannelIndex { device: String, index: usize },
        Selected { axes: Axes },
        Marker { name: String, group: String, axes: Axes },
        Combined,
        Tracks,
        Com { axes: Axes, front: Option<tak_core::biomech::direction::Horizontal> },
        Joint { joint: Joint, side: Side },
    }
    #[derive(Deserialize)]
    struct OldLayout { name: String, #[allow(dead_code)] cells: Vec<Option<OldCell>> }
    #[derive(Serialize, Deserialize, Default)]
    #[serde(default)]
    struct Old { workspace_roots: Vec<String>, device_layouts: Vec<v098::Layout>, graph_layouts: Option<Vec<String>>, graph_start: Option<String>, com_auto_dir: bool }

    // Settings of that version: no ticks, everything else as it was.
    let mut s: Settings = ron::from_str(&ron::to_string(&v098::sample()).unwrap()).unwrap();
    s.migrate();
    assert!(s.combined_plates.is_empty());
    let plate = |name: &str| format!("Force plate: {name}");
    let all: Vec<_> = [None, Some(plate("A"))].into_iter().flat_map(|device| CopView::ALL.map(|view| Cell::Cop { device: device.clone(), view }))
        .chain([LaneSet::first(3), LaneSet::only(1)].map(|lanes| Cell::PlateSum { lanes })).collect();
    let mut grid = Layout::stacked(all.clone());
    grid.reshape(4, 2);
    s.change_graph_layouts(crate::ui::graph::cells::Preset::Save(Layout { name: "Plates".into(), ..grid }));
    s.change_graph_layouts(crate::ui::graph::cells::Preset::Save(Layout { name: "Heels".into(), ..Layout::stacked(vec![Cell::Selected { axes: Axes::only(1) }]) }));
    s.graph_start = Some(Layout::stacked(all.clone()));
    s.combined_plates = [plate("A"), plate("B")].into();
    s.com_auto_dir = true;
    let text = ron::to_string(&s).unwrap();
    let old: Old = ron::from_str(&text).unwrap();
    assert_eq!((&old.workspace_roots, old.com_auto_dir), (&v098::sample().workspace_roots, true));
    assert_eq!(old.device_layouts, v098::sample().device_layouts, "no new kind in the field v0.98.1 reads");
    let known: Vec<_> = old.graph_layouts.iter().flatten().filter_map(|t| ron::from_str::<OldLayout>(t).ok()).map(|l| l.name).collect();
    assert_eq!(known, ["Gait", "EMG 16", "Heels"]);
    assert!(ron::from_str::<OldLayout>(old.graph_start.as_ref().unwrap()).is_err(), "it opens with `Selected`");
    // Here every cell, its view and the ticks come back.
    let back: Settings = ron::from_str(&text).unwrap();
    assert_eq!((back.graph_layouts(), back.graph_start(), &back.combined_plates), (s.graph_layouts(), s.graph_start(), &s.combined_plates));
    let cells = back.graph_start().cells;
    assert!(cells.iter().flatten().count() == all.len() && all.iter().all(|cell| cells.contains(&Some(cell.clone()))));
    let again: Settings = ron::from_str(&ron::to_string(&old).unwrap()).unwrap();
    assert!(again.combined_plates.is_empty() && again.com_auto_dir, "saved by the older version");
}

#[test]
fn a_cell_kind_from_a_later_version_costs_one_preset_not_the_folders() {
    let text = r#"(workspace_roots:["/example"],graph_layouts:Some(["(name:\"New\",rows:1,cols:1,cells:[Some(JointAngle(side:Left))])","(name:\"Known\",rows:1,cols:1,cells:[Some(Tracks)],later:3)"]),graph_start:Some("(cells:[Some(JointAngle)])"))"#;
    let s: Settings = ron::from_str(text).unwrap();
    assert_eq!(s.workspace_roots, ["/example"]);
    assert_eq!(s.graph_layouts().iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Known"]);
    assert_eq!(s.graph_start(), crate::model::graph_cells::Layout::channels());
}
