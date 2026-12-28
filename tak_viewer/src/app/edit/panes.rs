//! LABELING and EDIT TOOLS panes: rows, label orders and settings.
use super::*;
use super::pattern::PATTERN_REFRESH;
use crate::ui::edit_tools::TrackChoice;
use crate::ui::labeling::{AssetChoice, LabelRow, UnlabeledRow};

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum PanelSetting {
    Directions(bool, bool),
    Fragment(bool),
    SpikeLimit(u32),
    GapLimit(u32),
    Asset(Option<Uid>),
    Interpolation(FillMethod),
    MaxGap(String),
    MaxFrequency(String),
}

#[cfg(test)]
#[test]
fn shown_06_rigid_body_title_keeps_the_parent_prefix() {
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    let mut take = crate::model::views::sample_take("group.takm", &["M"]);
    let track = &mut take.trajectories[0];
    track.kind = tak_core::tak::MarkerKind::OtherParent;
    track.parent_uid = Some([17; 16]);
    track.slot = Some(1);
    let (_tx, rx) = std::sync::mpsc::channel();
    app.views[0].show(tak_core::view_data::ViewData::build(take), rx, 1, 1.0, 0.0);
    app.refresh_marker_ui(0);
    assert_eq!(app.marker_ui[0].labeling.groups[0].title, "Other Group 11111111");
}

impl TakViewerApp {
    pub(in crate::app) fn quick_label_available(&self, ctx: &egui::Context, slot: usize) -> bool {
        !self.views[slot].is_ssh_preview()
            && self.comment_edit.is_none()
            && self.hold.is_none()
            && self.dirty_prompt.is_none()
            && !ctx.memory(|m| m.any_popup_open())
            && !self.marker_job_running(slot)
            && !self.remote_saving(slot)
            && self.views[slot].edit_refresh.is_none()
    }

    pub(super) fn panel_setting(&self, slot: usize, value: &PanelSetting) -> PanelSetting {
        let ui = &self.marker_ui[slot];
        match value {
            PanelSetting::Directions(..) => PanelSetting::Directions(ui.labeling.backward, ui.labeling.forward),
            PanelSetting::Fragment(_) => PanelSetting::Fragment(ui.labeling.fragment),
            PanelSetting::SpikeLimit(_) => PanelSetting::SpikeLimit(ui.labeling.spike_limit),
            PanelSetting::GapLimit(_) => PanelSetting::GapLimit(ui.labeling.gap_limit),
            PanelSetting::Asset(_) => PanelSetting::Asset(ui.labeling.asset_filter),
            PanelSetting::Interpolation(_) => PanelSetting::Interpolation(ui.tools.interpolation),
            PanelSetting::MaxGap(_) => PanelSetting::MaxGap(ui.tools.max_gap.clone()),
            PanelSetting::MaxFrequency(_) => {
                PanelSetting::MaxFrequency(ui.tools.max_frequency.clone())
            }
        }
    }

    pub(in crate::app) fn apply_panel_setting(&mut self, slot: usize, value: &PanelSetting) {
        if self.marker_ui[slot].file_id != self.views[slot].file_id {
            self.refresh_marker_ui(slot);
        }
        let ui = &mut self.marker_ui[slot];
        match value {
            PanelSetting::Directions(back, fwd) => (ui.labeling.backward, ui.labeling.forward) = (*back, *fwd),
            PanelSetting::Fragment(v) => ui.labeling.fragment = *v,
            PanelSetting::SpikeLimit(v) => ui.labeling.spike_limit = *v,
            PanelSetting::GapLimit(v) => ui.labeling.gap_limit = *v,
            PanelSetting::Asset(v) => ui.labeling.asset_filter = *v,
            PanelSetting::Interpolation(v) => ui.tools.interpolation = *v,
            PanelSetting::MaxGap(v) => ui.tools.max_gap = v.clone(),
            PanelSetting::MaxFrequency(v) => ui.tools.max_frequency = v.clone(),
        }
    }

    /// One switch for the whole window, so its undo belongs to no view or file.
    pub(super) fn set_labeling_mode(&mut self, after: LabelingMode) {
        let before = self.labeling_mode;
        if before == after {
            return;
        }
        self.observe(true);
        self.labeling_mode = after;
        if !self.no_persist {
            self.push_history(vec![undo::Part::LabelingMode { before, after }]);
        }
    }

    pub(super) fn change_panel_setting(&mut self, slot: usize, after: PanelSetting) {
        let before = self.panel_setting(slot, &after);
        if before == after {
            return;
        }
        self.observe(true);
        self.apply_panel_setting(slot, &after);
        if !self.no_persist {
            if let Some(file) = self.views[slot].path().map(Path::to_path_buf) {
                let part = self.view_undo_part(slot, undo::Part::PanelSetting {
                    file,
                    before,
                    after,
                });
                self.push_history(vec![part]);
            }
        }
    }

    pub(in crate::app) fn refresh_marker_ui(&mut self, slot: usize) {
        self.views[slot].sync_shared();
        let busy = self.marker_job_running(slot) || self.remote_saving(slot);
        let view = &self.views[slot];
        let Some(data) = &view.data else { return };
        let ui = &mut self.marker_ui[slot];
        if ui.file_id != view.file_id {
            *ui = MarkerUi {
                file_id: view.file_id,
                ..MarkerUi::default()
            };
        }
        let assets: Vec<_> = data
            .take
            .label_groups
            .iter()
            .map(|a| AssetChoice {
                uid: a.uid,
                name: a.name.clone(),
            })
            .chain(data.take.assets.iter().map(|a| AssetChoice {
                uid: a.uid,
                name: a.name.clone(),
            }))
            .collect();
        if ui
            .labeling
            .asset_filter
            .is_some_and(|id| !assets.iter().any(|asset| asset.uid == id))
        {
            ui.labeling.asset_filter = None;
        }
        let mut groups = Vec::new();
        let mut unlabeled = Vec::new();
        let mut seen = HashSet::new();
        let mut selected_labeled_count = 0;
        for (gi, group) in data.groups.iter().enumerate() {
            let mut rows = Vec::new();
            let mut parents = HashSet::new();
            for &index in &group.members {
                let Some(m) = data.markers.get(index) else {
                    continue;
                };
                let selected = view.selected.contains(&index);
                if is_free(m, group.kind) {
                    if m.n_samples == 0 {
                        continue;
                    }
                    unlabeled.push(UnlabeledRow {
                        uid: m.uid,
                        name: m.name.clone(),
                        fill_pct: m.fill_pct,
                        present: m.present(view.pb.frame),
                        selected,
                        primary: view.primary == Some(index),
                    });
                    continue;
                }
                let key = crate::app::edit::scene_menu::label_key(m, group.kind);
                if let Some(key) = key {
                    parents.insert(key.parent);
                    seen.insert(key);
                }
                if selected && key.is_some() {
                    selected_labeled_count += 1;
                }
                rows.push(LabelRow {
                    file_index: 0,
                    moved: false,
                    key,
                    track_uid: Some(m.uid),
                    has_samples: m.n_samples > 0,
                    name: m.name.clone(),
                    color: theme::color(m.color),
                    fill_pct: m.fill_pct,
                    present: m.present(view.pb.frame),
                    selected,
                    primary: view.primary == Some(index),
                });
            }
            if rows.is_empty() && !matches!(group.kind, GroupKind::AssetTemplate | GroupKind::LabelGroup) {
                continue;
            }
            let asset_uid = group
                .asset
                .and_then(|i| data.take.assets.get(i).map(|a| a.uid))
                .or_else(|| (parents.len() == 1).then(|| *parents.iter().next().unwrap()));
            let id = gi as u64;
            groups.push(LabelGroup {
                id,
                asset_uid,
                order_scope: marker_order::group_scope(&data.take, group.kind, asset_uid),
                title: match group.kind {
                    GroupKind::AssetExtra => group.asset.and_then(|i| data.take.assets.get(i))
                        .map(|asset| format!("{} · Extra Markers", asset.name))
                        .unwrap_or_else(|| "Extra Markers".into()),
                    GroupKind::Unknown => "Unknown Membership".into(),
                    GroupKind::LabelGroup => group.title.strip_suffix(" (LabelGroup)").unwrap_or(&group.title).to_owned(),
                    _ => crate::ui::panels::group_title(group, asset_uid),
                },
                collapsed: view.labels.collapsed.contains(&(id as usize)),
                labels: rows,
            });
        }
        let declarations = data
            .take
            .assets
            .iter()
            .flat_map(|asset| {
                asset.labeling_model().into_iter().flat_map(move |model| {
                    model
                        .constraints
                        .iter()
                        .filter(|c| c.primary)
                        .map(move |c| {
                            (
                                LabelKey {
                                    parent: asset.uid,
                                    slot: c.slot,
                                },
                                c.name.clone(),
                            )
                        })
                })
            })
            .chain(data.take.label_groups.iter().flat_map(|group| {
                group.labels.iter().map(move |(name, slot)| {
                    (
                        LabelKey {
                            parent: group.uid,
                            slot: *slot as i32,
                        },
                        name.clone(),
                    )
                })
            }));
        for (key, name) in declarations {
            if !seen.insert(key) {
                continue;
            }
            // Skeleton slot <= 0 is an extra marker: it belongs under "Extra Markers", not the set.
            let kind = if data.take.assets.iter().any(|a| a.uid == key.parent) {
                if key.slot <= 0 { GroupKind::AssetExtra } else { GroupKind::AssetTemplate }
            } else {
                GroupKind::LabelGroup
            };
            let extra = kind == GroupKind::AssetExtra;
            let declared_id = if extra { panels::declared_extra_group_id(&key.parent) } else { panels::declared_group_id(&key.parent) } as u64;
            let index = groups
                .iter()
                .position(|group| group.asset_uid == Some(key.parent)
                    && (data.groups.get(group.id as usize).is_some_and(|g| g.kind == kind)
                        || group.id == declared_id))
                .unwrap_or_else(|| {
                    let id = declared_id;
                    let title = assets
                        .iter()
                        .find(|a| a.uid == key.parent)
                        .map(|a| if extra { format!("{} · Extra Markers", a.name) } else { a.name.clone() })
                        .unwrap_or_else(|| "Labels".to_owned());
                    groups.push(LabelGroup {
                        id,
                        asset_uid: Some(key.parent),
                        order_scope: marker_order::group_scope(&data.take, kind, Some(key.parent)),
                        title,
                        collapsed: view.labels.collapsed.contains(&(id as usize)),
                        labels: Vec::new(),
                    });
                    groups.len() - 1
                });
            groups[index].labels.push(LabelRow {
                file_index: 0,
                moved: false,
                key: Some(key),
                track_uid: None,
                has_samples: false,
                name,
                color: theme::TEXT_DIM,
                fill_pct: 0.0,
                present: false,
                selected: false,
                primary: false,
            });
        }
        ui.labeling.inventory = marker_order::order_label_rows(&mut groups, &data.take, &self.settings);
        // A legacy list for unrelated labels must not suppress the paired default.
        let saved = self.settings.marker_order_for(marker_order::CONVENTIONAL);
        ui.labeling.saved_columns = self.settings.marker_orders.contains_key(marker_order::SIDES[0])
            .then(|| marker_order::SIDES.map(|k| self.settings.marker_orders.get(k).cloned().unwrap_or_default()));
        ui.labeling.conventional_custom = !saved.is_empty() && groups.iter().any(|group| {
            group.order_scope.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(marker_order::CONVENTIONAL))
                && group.labels.iter().any(|row| saved.iter().any(|name| name.eq_ignore_ascii_case(&row.name)))
        });
        unlabeled.sort_by_key(|row| row.name.starts_with("FKA-"));
        ui.labeling.view_slot = slot;
        ui.labeling.mode = self.labeling_mode;
        ui.labeling.increment = self.settings.labeling_increment;
        ui.labeling.link_to_3d = self.settings.labeling_link;
        ui.labeling.linked_pick = view.labels.linked_pick;
        ui.labeling.assets = assets;
        ui.labeling.filter = view.labels.filter.clone();
        ui.labeling.groups = groups;
        ui.labeling.unlabeled = unlabeled;
        ui.labeling.armed = view.armed_label;
        ui.labeling.selected_labeled_count = selected_labeled_count;
        ui.labeling.blocked_reason = if data.is_preview() {
            Some("전체 마커를 읽은 뒤 편집해 주세요.".to_owned())
        } else if view.edit_refresh.is_some() {
            Some(PATTERN_REFRESH.to_owned())
        } else if self.dirty_prompt.is_some()
            || busy
            || view.loading.is_some()
            || view.waiting_shared_path().is_some()
        {
            Some("마커 작업이 끝날 때까지 기다려 주세요.".to_owned())
        } else {
            None
        };
        ui.labeling.sets_unread = data.take.label_groups_unread;
        ui.tools.selected_tracks = view.ordered_selection().into_iter()
            .filter_map(|index| data.markers.get(index))
            .map(|marker| TrackChoice { uid: marker.uid, name: marker.name.clone() })
            .collect();
        ui.tools.editable_track_count = data.markers.len();
        ui.labeling.yellow_range = view.range;
        ui.tools.range = view
            .range
            .and_then(|(a, b)| Some((u32::try_from(a).ok()?, u32::try_from(b).ok()?)));
        ui.tools.sample_rate_hz = Some(data.take.frame_rate);
        ui.tools.blocked_reason = ui.labeling.blocked_reason.clone();
    }

    pub(super) fn open_marker_names(&self) -> BTreeMap<String, Vec<String>> {
        let mut names = BTreeMap::new();
        for data in self.live_views().filter_map(|view| view.data.as_ref()) {
            marker_order::collect_names(data, &mut names);
        }
        names
    }

    pub(super) fn labeling_order_scopes(&self, slot: usize) -> impl Iterator<Item = &str> {
        let labeling = &self.marker_ui[slot].labeling;
        labeling.groups.iter()
            .filter(move |group| self.views[slot].data.is_some()
                && labeling.shown_asset().is_none_or(|asset| Some(asset) == group.asset_uid))
            .filter_map(|group| group.order_scope.as_deref())
    }

    pub(super) fn set_marker_orders(&mut self, orders: BTreeMap<String, Vec<String>>, clear_legacy: bool) {
        if self.settings.marker_orders == orders && (!clear_legacy || self.settings.marker_order.is_empty()) {
            return;
        }
        self.observe(true);
        self.remember_app_source("options", self.action_source());
        self.settings.marker_orders = orders;
        if clear_legacy {
            self.settings.marker_order.clear();
        }
        self.observe(true);
    }

    pub(in crate::app) fn clear_marker_orders(&mut self) {
        self.set_marker_orders(BTreeMap::new(), true);
    }

    pub(in crate::app) fn labeling_tab(&mut self, ui: &mut egui::Ui) {
        let slot = self.active;
        let empty = self.views[slot].data.is_none();
        if empty {
            ui.label("Open a take to start.");
            if !self.labeling_reorder { return; }
        }
        self.refresh_marker_ui(slot);
        let reorder = labeling::Reorder {
            enabled: self.labeling_reorder,
            file_id: self.views[slot].file_id,
            frame: self.views[slot].pb.frame,
            preview_menu: self.auto.as_ref().and_then(|shot| shot.output.marker_order.as_ref())
                .is_some_and(|order| order.pane == crate::pictures::shot_output::MarkerOrderPane::Menu),
            can_reset: self.labeling_reorder && self.labeling_order_scopes(slot)
                .any(|scope| !self.settings.marker_order_for(scope).is_empty()
                    || scope.eq_ignore_ascii_case(marker_order::CONVENTIONAL)
                        && self.settings.marker_orders.contains_key(marker_order::SIDES[0])),
            can_add: self.labeling_reorder && !self.open_marker_names().is_empty(),
        };
        let action = if empty {
            let state = LabelingState { mode: self.labeling_mode, ..Default::default() };
            labeling::show_with_split(ui, &state, reorder, &mut self.settings.label_split)
        } else {
            let target = self.views[slot].labels.scroll_to.take().and_then(|index| {
                self.views[slot].data.as_ref()?.markers.get(index).map(|m| m.uid)
            });
            if target.is_some() {
                self.marker_ui[slot].labeling.scroll_to_track = target;
            }
            labeling::show_with_split(ui, &self.marker_ui[slot].labeling, reorder, &mut self.settings.label_split)
        };
        self.marker_ui[slot].labeling.scroll_to = None;
        self.marker_ui[slot].labeling.scroll_to_track = None;
        if let Some((action, source)) = action {
            self.with_source(source, |app| app.labeling_action(ui.ctx(), slot, action));
        }
    }

    pub(in crate::app) fn edit_tools_tab(&mut self, ui: &mut egui::Ui) {
        let slot = self.active;
        if self.views[slot].data.is_none() {
            ui.label("Open a take to start.");
            return;
        }
        if ui.is_visible() && !ui.is_sizing_pass() {
            self.pattern_edit_tools_slot = Some(slot);
            if self.pattern_cache.0.is_none() && !self.views[slot].pb.playing && !self.no_persist {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        self.refresh_marker_ui(slot);
        if let Some((action, source)) = edit_tools::show(ui, &self.marker_ui[slot].tools) {
            self.with_source(source, |app| app.tools_action(ui.ctx(), slot, action));
        }
    }

    /// Ctrl+A is routed here only when this exact list owns keyboard focus.
    pub(in crate::app) fn labeling_select_all(&mut self, ctx: &egui::Context, slot: usize, list: MarkerList) {
        self.labeling_action(ctx, slot, LabelingAction::SelectTracks { list, uid: None, gesture: SelectionGesture::All });
    }

    pub(super) fn select_labeling_tracks(&mut self, slot: usize, list: MarkerList, uid: Option<tak_core::tak::Uid>, gesture: SelectionGesture) {
        self.refresh_marker_ui(slot);
        let order = self.marker_ui[slot].labeling.track_order(list);
        let view = &mut self.views[slot];
        let Some(data) = view.data.as_ref() else { return };
        let current: Vec<_> = view.ordered_selection().iter().filter_map(|&i| data.markers.get(i).map(|m| m.uid)).collect();
        let Some(selected) = view.labels.list_selection[list.index()].apply(&order, &current, uid, gesture) else { return };
        let indices: std::collections::HashMap<_, _> = data.markers.iter().enumerate().map(|(i, m)| (m.uid, i)).collect();
        let selected: Vec<_> = selected.iter().filter_map(|uid| indices.get(uid).copied()).collect();
        view.edit_selection = None;
        view.clear_comment_selection();
        view.selected = selected.iter().copied().collect();
        view.selection_order = selected;
        view.primary = view.selection_order.last().copied();
        view.labels.scroll_to = if list == MarkerList::Unlabeled && uid.is_some() {
            None
        } else {
            view.primary
        };
    }
}
