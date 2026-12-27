//! What a button, a 3D click or a key does to the markers.
use super::*;
use tak_core::edit::label::{next_label_in_order, LabelScope};

pub(super) fn is_free(marker: &MarkerView, group: GroupKind) -> bool {
    marker.kind == MarkerKind::Unlabeled || group == GroupKind::Unlabeled
}

pub(super) fn label_scope(state: &LabelingState, range: Option<(u32, u32)>, data: &ViewData, source: Option<&MarkerView>) -> LabelScope {
    if range.is_none() && !source.is_some_and(|m| is_free(m, data.groups[m.group].kind)) && state.fragment {
        LabelScope::FragmentSpike {
            max_gap: state.gap_limit,
            max_spike_mm: state.spike_limit,
            display_mm_per_unit: f64::from(data.unit_scale * crate::ui::scene::measurement::DISPLAY_MM_PER_UNIT as f32),
        }
    } else {
        LabelScope::SelectedOrAll { range }
    }
}

pub(super) fn visible_labels(state: &LabelingState) -> Vec<LabelKey> {
    labeling::visible_labels(state)
}

pub(super) fn increment_order(state: &LabelingState, target: LabelKey, moving_at_frame: Option<Uid>) -> Vec<LabelKey> {
    if state.increment == IncrementMode::Stay { return Vec::new(); }
    let mut order = if state.increment == IncrementMode::Next {
        labeling::ordered_labels(state, state.pane_columns.get())
    } else {
        visible_labels(state)
    };
    if !order.contains(&target) { order.insert(0, target); }
    if state.increment == IncrementMode::NextMissing {
        let present: HashSet<_> = state.groups.iter().flat_map(|group| &group.labels)
            .filter(|row| row.present && row.track_uid != moving_at_frame)
            .filter_map(|row| row.key).collect();
        order.retain(|key| *key == target || !present.contains(key));
    }
    order
}

pub(super) fn label_marker_source(view: &View) -> Result<Uid, &'static str> {
    if view.selected.len() != 1 {
        return Err("3D에서 점을 하나만 선택해 주세요.");
    }
    view.data.as_ref().and_then(|data| {
        let marker = data.markers.get(*view.selected.first()?)?;
        let free = is_free(marker, data.groups[marker.group].kind);
        (free && (view.shown[0] || !view.has_overlays()) && marker.present(view.pb.frame)).then_some(marker.uid)
    }).ok_or("현재 프레임에서 이름 없는 점을 선택해 주세요.")
}

impl TakViewerApp {
    pub(in crate::app) fn labeling_action(&mut self, ctx: &egui::Context, slot: usize, action: LabelingAction) {
        match &action {
            LabelingAction::SelectTracks { .. } | LabelingAction::SelectLabel { .. }
            | LabelingAction::SelectUnlabeled { .. } | LabelingAction::StepLabel { .. }
            | LabelingAction::EditContextTrack { .. } => self.remember_view_source(slot, "selection", self.action_source()),
            LabelingAction::FrameSelected => self.remember_view_source(slot, "camera", self.action_source()),
            LabelingAction::SortColumn(column) => self.log_action("marker_sort", "Sorted labels", || serde_json::json!({"column":column})),
            LabelingAction::SortUnlabeled => self.log_action("marker_sort", "Sorted unlabeled markers", || serde_json::json!({})),
            _ => {}
        }
        match action {
            LabelingAction::SetReorder(enabled) => {
                self.log_action("label_reorder", "Changed label order editing",
                    || serde_json::json!({"enabled": enabled, "view": slot + 1}));
                self.labeling_reorder = enabled;
                if enabled {
                    let pane = &mut self.marker_ui[slot].labeling;
                    pane.definition_order = false;
                    pane.coverage_sort = [None; 2];
                }
            }
            LabelingAction::MoveColumn { parent, name, side, before } => {
                let pane = &self.marker_ui[slot].labeling;
                if let Some(columns) = pane.move_column(parent, &name, side, before.as_deref()) {
                    let mut orders = self.settings.marker_orders.clone();
                    orders.extend(marker_order::SIDES.map(String::from).into_iter().zip(columns));
                    self.set_marker_orders(orders, false);
                }
            }
            LabelingAction::MoveLabel { group, source, boundary } => {
                let Some(group) = self.marker_ui[slot].labeling.groups.iter().find(|g| g.id == group) else { return };
                let Some(scope) = &group.order_scope else { return };
                let Some(order) = marker_order::drop_order(self.settings.marker_order_for(scope), group, source, boundary) else { return };
                let mut orders = self.settings.marker_orders.clone();
                let key = marker_order::saved_scope(&orders, scope).cloned().unwrap_or_else(|| scope.clone());
                orders.insert(key, order);
                self.set_marker_orders(orders, false);
            }
            LabelingAction::UseFileOrder => {
                let mut orders = self.settings.marker_orders.clone();
                for scope in self.labeling_order_scopes(slot) {
                    if scope.eq_ignore_ascii_case(marker_order::CONVENTIONAL) {
                        for key in marker_order::SIDES { orders.remove(key); }
                    }
                    let saved = marker_order::saved_scope(&orders, scope);
                    if self.settings.marker_order.is_empty() {
                        if let Some(key) = saved.cloned() {
                            orders.remove(&key);
                        }
                    } else {
                        orders.insert(saved.cloned().unwrap_or_else(|| scope.to_owned()), Vec::new());
                    }
                }
                self.set_marker_orders(orders, false);
            }
            LabelingAction::AddOpenNames => {
                let mut orders = self.settings.marker_orders.clone();
                for (scope, names) in self.open_marker_names() {
                    let current = self.settings.marker_order_for(&scope);
                    let mut order = current.to_vec();
                    marker_order::append_missing(&mut order, names);
                    if order.len() != current.len() {
                        let key = marker_order::saved_scope(&orders, &scope).cloned().unwrap_or(scope);
                        orders.insert(key, order);
                    }
                }
                self.set_marker_orders(orders, false);
            }
            LabelingAction::SetMode(mode) => self.set_labeling_mode(mode),
            LabelingAction::SetIncrement(mode) => {
                self.observe(true);
                self.remember_app_source("options", self.action_source());
                self.settings.labeling_increment = mode;
                self.observe(true);
            }
            LabelingAction::SetLinkTo3d(link) => {
                self.observe(true);
                self.remember_app_source("options", self.action_source());
                self.settings.labeling_link = link;
                self.observe(true);
            }
            LabelingAction::LabelMarker(target) => {
                match label_marker_source(&self.views[slot]) {
                    Ok(source) => self.assign_point_label(ctx, slot, source, target, true),
                    Err(reason) => self.takm_note = Some((reason.into(), ctx.input(|i| i.time))),
                }
            }
            LabelingAction::EditContextTrack { uid, unlabel } => {
                let view = &mut self.views[slot];
                if let Some(index) = view.marker_of(&uid) {
                    view.select(index, false);
                    if unlabel { self.unlabel_selected(ctx, slot); }
                    else { self.delete_selected(ctx, slot); }
                }
            }
            LabelingAction::SelectTracks { list, uid, gesture } => {
                self.select_labeling_tracks(slot, list, uid, gesture);
            }
            // Older callers use additive=true for a modifier click too.
            LabelingAction::SelectLabel { track_uid, additive: true, .. } => {
                self.select_labeling_tracks(slot, MarkerList::Named, track_uid, SelectionGesture::Toggle);
            }
            LabelingAction::SelectUnlabeled { uid, additive: true } => {
                self.select_labeling_tracks(slot, MarkerList::Unlabeled, Some(uid), SelectionGesture::Toggle);
            }
            LabelingAction::SetFilter(filter) => self.views[slot].labels.filter = filter,
            LabelingAction::ToggleGroup(id) => {
                self.observe(true);
                self.remember_view_source(slot, "folds", self.action_source());
                let folds = &mut self.views[slot].labels.collapsed;
                if !folds.remove(&(id as usize)) {
                    folds.insert(id as usize);
                }
                self.refresh_marker_ui(slot);
                self.observe(true);
            }
            LabelingAction::RemoveMarker => self.delete_selected(ctx, slot),
            LabelingAction::Unlabel => self.unlabel_selected(ctx, slot),
            LabelingAction::SortColumn(column) => self.marker_ui[slot].labeling.sort_column(column),
            LabelingAction::SortUnlabeled => self.marker_ui[slot].labeling.cycle_unlabeled_sort(),
            LabelingAction::SetBackward(v) => {
                let forward = !v || self.marker_ui[slot].labeling.forward;
                self.change_panel_setting(slot, PanelSetting::Directions(v, forward));
            }
            LabelingAction::SetForward(v) => {
                let backward = !v || self.marker_ui[slot].labeling.backward;
                self.change_panel_setting(slot, PanelSetting::Directions(backward, v));
            }
            LabelingAction::SetFragment(v) => self.change_panel_setting(slot, PanelSetting::Fragment(v)),
            LabelingAction::SetSpikeLimit(v) => self.change_panel_setting(slot, PanelSetting::SpikeLimit(v)),
            LabelingAction::SetGapLimit(v) => self.change_panel_setting(slot, PanelSetting::GapLimit(v)),
            // The asset comes from the 3D selection then.
            LabelingAction::SetAssetFilter(_) if self.settings.labeling_link => {}
            LabelingAction::SetAssetFilter(v) => self.change_panel_setting(slot, PanelSetting::Asset(v)),
            LabelingAction::FrameSelected => self.views[slot].focus_selected(),
            LabelingAction::StepLabel { forward } => {
                let (ui, view) = (&mut self.marker_ui[slot].labeling, &mut self.views[slot]);
                view.labels.list_selection[MarkerList::Named.index()].end_range();
                let keys: Vec<_> = ui.displayed_order(false).into_iter().filter_map(|row| row.key).collect();
                let next = match view.armed_label.and_then(|key| keys.iter().position(|k| *k == key)) {
                    Some(i) => {
                        if forward {
                            i.checked_add(1).filter(|n| *n < keys.len())
                        } else {
                            i.checked_sub(1)
                        }
                    },
                    None if forward => (!keys.is_empty()).then_some(0),
                    None => keys.len().checked_sub(1),
                };
                if let Some(key) = next.map(|i| keys[i]) {
                    view.armed_label = Some(key);
                    ui.scroll_to = Some(key);
                    let track = ui
                        .groups
                        .iter()
                        .flat_map(|g| &g.labels)
                        .find(|row| row.key == Some(key))
                        .and_then(|row| row.track_uid);
                    if let Some(index) = track.and_then(|uid| view.marker_of(&uid)) {
                        view.select(index, false);
                    }
                }
            }
            LabelingAction::SelectLabel { key, track_uid, additive: false } => {
                let (ui, view) = (&self.marker_ui[slot].labeling, &mut self.views[slot]);
                view.labels.list_selection[MarkerList::Named.index()].end_range();
                view.armed_label = key;
                if let Some(uid) = track_uid {
                    if let Some(index) = view.marker_of(&uid) {
                        view.select(index, false);
                        let order = ui.track_order(MarkerList::Named);
                        view.labels.list_selection[MarkerList::Named.index()].apply(&order, &[uid], Some(uid), SelectionGesture::Plain);
                    }
                }
            }
            LabelingAction::SelectUnlabeled { uid, additive: false } => {
                let (ui, view) = (&self.marker_ui[slot].labeling, &mut self.views[slot]);
                if let Some(index) = view.marker_of(&uid) {
                    view.select(index, false);
                    view.labels.scroll_to = None;
                    let order = ui.track_order(MarkerList::Unlabeled);
                    view.labels.list_selection[MarkerList::Unlabeled.index()].apply(&order, &[uid], Some(uid), SelectionGesture::Plain);
                }
            }
        }
    }

    pub(super) fn tools_action(&mut self, ctx: &egui::Context, slot: usize, action: EditToolsAction) {
        match action {
            EditToolsAction::SetInterpolation(value) => {
                self.change_panel_setting(slot, PanelSetting::Interpolation(value))
            }
            EditToolsAction::SetMaxGap(value) => {
                self.change_panel_setting(slot, PanelSetting::MaxGap(value))
            }
            EditToolsAction::SetMaxFrequency(value) => {
                self.change_panel_setting(slot, PanelSetting::MaxFrequency(value))
            }
            EditToolsAction::Fill(scope) => {
                let method = self.marker_ui[slot].tools.interpolation;
                self.fill_markers(ctx, slot, scope, method);
            }
            EditToolsAction::Smooth(scope) => self.smooth_markers(ctx, slot, scope),
        }
    }

    pub(in crate::app) fn merge_selected_tracks(&mut self, ctx: &egui::Context, slot: usize, up: bool) {
        let view = &self.views[slot];
        let range = match view.range {
            Some((a, b)) => match (u32::try_from(a), u32::try_from(b)) {
                (Ok(a), Ok(b)) => Some((a, b)),
                _ => {
                    self.takm_note = Some((edit_error(EditError::InvalidRange), ctx.input(|i| i.time)));
                    return;
                }
            },
            None => None,
        };
        let selection = view.edit_selection_state();
        // Tracks filters out empty free rows but preserves marker index order.
        let Some(upper) = view.selected.first().and_then(|&i| view.data.as_ref()?.markers.get(i))
            .map(|m| m.uid) else { return };
        self.start_marker_command(ctx, slot, MarkerCommand::Merge { up, upper, range, selection });
    }

    pub(in crate::app) fn unlabel_selected(&mut self, ctx: &egui::Context, slot: usize) {
        self.refresh_marker_ui(slot);
        if let Some(reason) = self.marker_ui[slot].labeling.unlabel_reason() {
            let (range, frame) = (self.views[slot].range, self.views[slot].pb.frame);
            let label = &self.marker_ui[slot].labeling;
            let (backward, forward) = (label.backward, label.forward);
            self.refused_edit(slot, "Unlabel", reason, move || serde_json::json!({
                "target":"selection", "range":range, "scope":"selected_or_all",
                "method":"unlabel", "settings":{"current_frame":frame,"backward":backward,"forward":forward}
            }));
            self.takm_note = Some((format!("Unlabel · {reason}"), ctx.input(|i| i.time)));
            return;
        }
        let view = &self.views[slot];
        let state = &self.marker_ui[slot].labeling;
        let selection = view.edit_selection_state();
        let Ok(current_frame) = u32::try_from(view.pb.frame) else {
            return;
        };
        let Some(data) = view.data.as_ref() else { return };
        let request = UnlabelRequest {
            tracks: selection.order.clone(),
            current_frame,
            scope: label_scope(state, self.marker_ui[slot].tools.range, data, None),
            backward: state.backward,
            forward: state.forward,
            selection,
        };
        self.start_marker_command(ctx, slot, MarkerCommand::Unlabel(request));
    }

    pub(in crate::app) fn request_marker_delete(&mut self, ctx: &egui::Context, slot: usize) {
        let view = &self.views[slot];
        let selection = view.edit_selection_state();
        if selection.selected.is_empty() {
            let (range, frame) = (self.views[slot].range, self.views[slot].pb.frame);
            self.refused_edit(slot, "Remove Marker", "마커를 선택해 주세요.", move || serde_json::json!({
                "target":"selection", "range":range, "scope":"selected_or_current",
                "method":"delete", "settings":{"current_frame":frame}
            }));
            self.takm_note = Some(("Delete · 마커를 선택해 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        let Some(data) = view.data.as_ref() else { return };
        let (first, last) = view.range.unwrap_or((data.start_frame, data.end_frame));
        let (Ok(first), Ok(last), Ok(current_frame)) =
            (u32::try_from(first), u32::try_from(last), u32::try_from(view.pb.frame)) else { return };
        let request = DeleteRequest { selection, range: Some((first, last)), current_frame };
        self.start_marker_command(ctx, slot, MarkerCommand::Delete(request));
    }

    pub(in crate::app) fn delete_selected(&mut self, ctx: &egui::Context, slot: usize) {
        let view = &self.views[slot];
        let selection = view.edit_selection_state();
        if selection.selected.is_empty() {
            let (range, frame) = (self.views[slot].range, self.views[slot].pb.frame);
            self.refused_edit(slot, "Remove Marker", "마커를 선택해 주세요.", move || serde_json::json!({
                "target":"selection", "range":range, "scope":"selected_or_current",
                "method":"delete", "settings":{"current_frame":frame}
            }));
            self.takm_note = Some(("Delete · 마커를 선택해 주세요.".into(), ctx.input(|i| i.time)));
            return;
        }
        let Ok(current_frame) = u32::try_from(view.pb.frame) else { return };
        let range = view.range.and_then(|(a, b)| Some((u32::try_from(a).ok()?, u32::try_from(b).ok()?)));
        let request = DeleteRequest { selection, range, current_frame };
        self.start_marker_command(ctx, slot, MarkerCommand::Delete(request));
    }

    pub(in crate::app) fn label_sample(&mut self, ctx: &egui::Context, slot: usize, source: Uid) {
        if let Some(target) = self.views[slot].armed_label {
            self.assign_label_to_point(ctx, slot, source, target);
        }
    }

    pub(in crate::app) fn assign_label_to_point(&mut self, ctx: &egui::Context, slot: usize, source: Uid, target: LabelKey) {
        self.assign_point_label(ctx, slot, source, target, false);
    }

    pub(in crate::app) fn assign_point_label(&mut self, ctx: &egui::Context, slot: usize, source: Uid, target: LabelKey, keep_armed: bool) {
        if self.labeling_reorder {
            self.takm_note = Some((labeling::LABEL_REORDER.into(), ctx.input(|i| i.time)));
            return;
        }
        self.refresh_marker_ui(slot);
        let view = &self.views[slot];
        let ui = &self.marker_ui[slot].labeling;
        let Some(data) = view.data.as_ref() else { return };
        let range = self.marker_ui[slot].tools.range;
        let source_marker = data.markers.iter().find(|marker| marker.uid == source);
        if let Some(marker) = source_marker.filter(|marker| {
            marker.parent == Some(target.parent) && marker.slot == Some(target.slot)
                && marker.present(view.pb.frame)
        }) {
            let now = ctx.input(|i| i.time);
            if keep_armed {
                self.takm_note = Some(("Label already set".into(), now));
                return;
            }
            if !ui.backward && !ui.forward {
                self.takm_note = Some(("앞이나 뒤 방향을 하나 이상 선택해 주세요.".into(), now));
                return;
            }
            if let Some((first, last)) = range {
                let (mut first, mut last) = (i64::from(first), i64::from(last));
                if !ui.backward { first = first.max(view.pb.frame); }
                if !ui.forward { last = last.min(view.pb.frame); }
                let index = marker.segments.partition_point(|&(_, end)| end < first);
                if first > last || marker.segments.get(index).is_none_or(|&(start, _)| start > last) {
                    self.takm_note = Some(("선택한 범위에 바꿀 점이 없어요.".into(), now));
                    return;
                }
            }
            let mut message = format!("Label · {} · already set", marker.name);
            if ui.increment != IncrementMode::Stay {
                match next_label_in_order(&increment_order(ui, target, None), target) {
                    Ok(Some(next)) => {
                        self.views[slot].armed_label = Some(next);
                        self.marker_ui[slot].labeling.scroll_to = Some(next);
                    }
                    Ok(None) => message.push_str(" · No next label"),
                    Err(_) => message.push_str(" · 다음 라벨을 고를 수 없어요."),
                }
            }
            self.takm_note = Some((message, now));
            return;
        }
        let Ok(current_frame) = u32::try_from(view.pb.frame) else {
            return;
        };
        let moving_at_frame = range.is_none_or(|(first, last)| (first..=last).contains(&current_frame)).then_some(source);
        let request = LabelRequest {
            source,
            target,
            current_frame,
            scope: label_scope(ui, range, data, source_marker),
            backward: ui.backward,
            forward: ui.forward,
            increment: ui.increment != IncrementMode::Stay && !keep_armed,
            visible_labels: if keep_armed { Vec::new() } else { increment_order(ui, target, moving_at_frame) },
            selection: view.edit_selection_state(),
        };
        self.start_marker_command(ctx, slot, MarkerCommand::Label { request, keep_armed });
    }

    pub(super) fn fill_markers(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        scope: edit_tools::FillScope,
        method: FillMethod,
    ) {
        self.refresh_marker_ui(slot);
        let tools = &self.marker_ui[slot].tools;
        if let Some(reason) = tools.fill_reason_for(scope, method) {
            let (range, frame) = (self.views[slot].range, self.views[slot].pb.frame);
            let gap = tools.parsed_max_gap();
            self.refused_edit(slot, "Fill gaps", reason, move || serde_json::json!({
                "target":"selection", "range":range, "scope":format!("{scope:?}"),
                "method":format!("{method:?}"), "settings":{"current_frame":frame,"max_gap":gap}
            }));
            self.takm_note = Some((format!("Fill · {reason}"), ctx.input(|i| i.time)));
            return;
        }
        let scope = match scope {
            edit_tools::FillScope::SelectedRange => CoreFillScope::Selected,
            edit_tools::FillScope::SelectedTracksAllFrames => CoreFillScope::All,
            edit_tools::FillScope::Everything => CoreFillScope::Everything,
        };
        let command = MarkerCommand::Fill {
            method,
            scope,
            range: tools.range,
            max_gap: tools.parsed_max_gap().unwrap_or_default(),
            selection: self.views[slot].edit_selection_state(),
        };
        self.start_marker_command(ctx, slot, command);
    }

    pub(super) fn smooth_markers(&mut self, ctx: &egui::Context, slot: usize, scope: edit_tools::SmoothScope) {
        self.refresh_marker_ui(slot);
        let tools = &self.marker_ui[slot].tools;
        if let Some(reason) = tools.smooth_reason(scope) {
            let (range, frame) = (self.views[slot].range, self.views[slot].pb.frame);
            let cutoff = tools.parsed_ui_cutoff();
            self.refused_edit(slot, "Smooth", reason, move || serde_json::json!({
                "target":"selection", "range":range, "scope":format!("{scope:?}"),
                "method":"smooth", "settings":{"current_frame":frame,"cutoff_hz":cutoff}
            }));
            self.takm_note = Some((format!("Smooth · {reason}"), ctx.input(|i| i.time)));
            return;
        }
        let scope = match scope {
            edit_tools::SmoothScope::SelectedRange => CoreSmoothScope::Selection,
            edit_tools::SmoothScope::SelectedTracksAllFrames => CoreSmoothScope::Track,
            edit_tools::SmoothScope::AllTracksSelectedRange => CoreSmoothScope::AllInRange,
            edit_tools::SmoothScope::AllTracksAllFrames => CoreSmoothScope::AllTracks,
        };
        let command = MarkerCommand::Smooth {
            scope,
            range: tools.range,
            cutoff: tools.parsed_ui_cutoff().unwrap(),
            rate: tools.sample_rate_hz.unwrap(),
            selection: self.views[slot].edit_selection_state(),
        };
        self.start_marker_command(ctx, slot, command);
    }

    pub(in crate::app) fn marker_keys(&mut self, ctx: &egui::Context) {
        if self.hold.is_some() || self.comment_edit.is_some() || ctx.memory(|m| m.any_popup_open())
        {
            return;
        }
        // egui-winit sends command+C as Copy even when Shift is held.
        let model_copy = ctx.input_mut(|input| {
            let m = input.modifiers;
            if !(m.command || m.ctrl) || !m.shift || m.alt {
                return None;
            }
            let count = input.events.len();
            input.events.retain(|e| !matches!(e, egui::Event::Copy));
            (input.events.len() != count).then(|| hotkeys::Stroke::new(Key::C, m))
        });
        if model_copy.or_else(|| exact_key(ctx, Key::C, true, true, false)).is_some() {
            self.takm_note = Some((edit_tools::MODEL_UNAVAILABLE.into(), ctx.input(|i| i.time)));
        }
        if !ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: Key::Q | Key::D | Key::S | Key::A | Key::C | Key::X,
                        pressed: true,
                        ..
                    }
                )
            })
        }) {
            return;
        }
        let slot = self.active;
        self.refresh_marker_ui(slot);
        // Motive live row MOT-Q2: D toggles like Q.
        if let Some(stroke) = exact_key(ctx, Key::Q, false, false, false).or_else(|| exact_key(ctx, Key::D, false, false, false)) {
            let mode = self.labeling_mode.toggled();
            self.with_source(stroke.source(), |app| app.labeling_action(ctx, slot, LabelingAction::SetMode(mode)));
        }
        if let Some(stroke) = exact_key(ctx, Key::D, false, true, false).filter(|_| !self.edit_key_refused(ctx, "Unlabel")) {
            self.with_source(stroke.source(), |app| app.unlabel_selected(ctx, slot));
        }
        if let Some(stroke) = exact_key(ctx, Key::S, false, false, false) {
            self.with_source(stroke.source(), |app| app.labeling_action(ctx, slot, LabelingAction::StepLabel { forward: true }));
        }
        if let Some(stroke) = exact_key(ctx, Key::A, false, false, false) {
            self.with_source(stroke.source(), |app| app.labeling_action(ctx, slot, LabelingAction::StepLabel { forward: false }));
        }
        if let Some(stroke) = exact_key(ctx, Key::C, false, true, false).filter(|_| !self.edit_key_refused(ctx, "Fill")) {
            self.with_source(stroke.source(), |app| app.fill_markers(
                ctx,
                slot,
                edit_tools::FillScope::SelectedRange,
                FillMethod::PatternBased,
            ));
        }
        if let Some(stroke) = exact_key(ctx, Key::C, false, false, false).filter(|_| !self.edit_key_refused(ctx, "Fill")) {
            self.with_source(stroke.source(), |app| app.fill_markers(
                ctx,
                slot,
                edit_tools::FillScope::SelectedRange,
                FillMethod::Cubic,
            ));
        }
        if let Some(stroke) = exact_key(ctx, Key::X, true, false, true).filter(|_| !self.edit_key_refused(ctx, "Smooth")) {
            self.with_source(stroke.source(), |app| app.smooth_markers(ctx, slot, edit_tools::SmoothScope::AllTracksAllFrames));
        }
        if let Some(stroke) = exact_key(ctx, Key::X, false, true, false).filter(|_| !self.edit_key_refused(ctx, "Smooth")) {
            self.with_source(stroke.source(), |app| app.smooth_markers(ctx, slot, edit_tools::SmoothScope::AllTracksSelectedRange));
        }
        if let Some(stroke) = exact_key(ctx, Key::X, false, false, false).filter(|_| !self.edit_key_refused(ctx, "Smooth")) {
            self.with_source(stroke.source(), |app| app.smooth_markers(ctx, slot, edit_tools::SmoothScope::SelectedRange));
        }
    }
}
