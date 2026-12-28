//! Resolve each operation against the current document, including preceding edits.
use super::*;
use crate::edit::label::{CreationStreams, LabelEditor, LabelRequest, LabelScope, UnlabelRequest};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Direction { Up, Down }

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    AddAdditional {
        source: TrackRef, name: String, group: Option<usize>, new_group: Option<String>, range: Option<[u32; 2]>,
        frame: Option<u32>, backward: Option<bool>, forward: Option<bool>,
    },
    Assign {
        source: TrackRef, target: TrackRef, range: Option<[u32; 2]>, frame: Option<u32>,
        backward: Option<bool>, forward: Option<bool>, fragment: Option<bool>,
        max_gap: Option<u32>, max_spike_mm: Option<u32>,
    },
    Unlabel {
        tracks: Vec<TrackRef>, range: Option<[u32; 2]>, frame: Option<u32>,
        backward: Option<bool>, forward: Option<bool>, fragment: Option<bool>,
        max_gap: Option<u32>, max_spike_mm: Option<u32>,
    },
    Merge { tracks: [TrackRef; 2], direction: Direction, range: Option<[u32; 2]> },
    Exchange { tracks: [TrackRef; 2], range: Option<[u32; 2]> },
    Move { target: TrackRef, index: usize },
    Rename { target: TrackRef, name: String },
    DeleteDefinition { target: TrackRef },
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Action) = |action| match action {
    Action::AddAdditional { .. } | Action::Assign { .. } | Action::Unlabel { .. } | Action::Merge { .. } | Action::Exchange { .. }
    | Action::Move { .. } | Action::Rename { .. } | Action::DeleteDefinition { .. } => (),
};

fn label_key(s: &DocumentSnapshot, report: &mut Report, target: &TrackRef) -> Result<LabelKey, String> {
    // A declaration can exist before its first point. Never guess among groups.
    let key = if let TrackRef::Name(name) = target {
        let mut matches = s.labels().filter(|l| l.name == *name);
        let declaration = matches.next().map(|l| l.key);
        if matches.next().is_some() {
            return Err(format!("여러 세트에 같은 마커 이름이 있어요. {name}"));
        }
        if s.tracks().any(|t| t.name == *name) {
            let uid = report.resolve(s, target)?;
            let k = s.track(&uid).and_then(|t| t.label)
                .ok_or_else(|| format!("이름이 없는 마커예요. {name}"))?;
            if declaration.is_some_and(|d| d != k) {
                return Err(format!("마커 이름이 다른 세트와 겹쳐요. {name}"));
            }
            k
        } else {
            declaration.ok_or_else(|| format!("마커를 찾을 수 없어요. {name} (--dump FILE OUT.json)"))?
        }
    } else {
        let uid = report.resolve(s, target)?;
        s.track(&uid).and_then(|t| t.label).ok_or("이름이 없는 마커예요.")?
    };
    for &uid in s.track_uids_for_label(&key) { report.include(uid); }
    Ok(key)
}

fn select(s: &DocumentSnapshot, report: &mut Report, tracks: &[TrackRef]) -> Result<EditSelection, String> {
    let mut selection = EditSelection::default();
    for track in tracks {
        let uid = report.resolve(s, track)?;
        if !selection.selected.insert(uid) { return Err("같은 마커를 두 번 골랐어요.".into()); }
        selection.order.push(uid);
    }
    selection.primary = selection.order.first().copied();
    if selection.primary.is_none() { return Err("마커를 한 개 이상 골라 주세요.".into()); }
    Ok(selection)
}

fn definition(
    s: &DocumentSnapshot, report: &mut Report, target: TrackRef, action: DefinitionEdit,
) -> Result<Option<EditPatch>, String> {
    let key = label_key(s, report, &target)?;
    // The editor remaps the armed definition even when it has no trajectory.
    let selection = EditSelection { armed_label: Some(key), ..Default::default() };
    let requested = match &action { DefinitionEdit::Rename(name) => Some(name.clone()), _ => None };
    let patch = match s.edit_definition(key, action, selection) {
        Ok(patch) => Some(patch),
        Err(EditError::NoChange) => None,
        Err(EditError::DuplicateLabel) if requested.is_some() => {
            let name = requested.unwrap();
            let used: std::collections::HashSet<_> = s.labels().map(|l| l.name.as_str())
                .chain(s.tracks().map(|t| t.name.as_str())).collect();
            let candidate = |base: &str| (2u64..).map(|i| format!("{base}_{i}"))
                .find(|n| !used.contains(n.as_str())).unwrap();
            // Probe the actual encoded definition and node, including JSON escaping.
            let fits = |n: &str| s.edit_definition(key, DefinitionEdit::Rename(n.into()),
                EditSelection { armed_label: Some(key), ..Default::default() }).is_ok();
            let mut free = candidate(&name);
            if !fits(&free) {
                free = candidate("M");
                if !fits(&free) {
                    return Err(format!("이미 쓰는 마커 이름이에요. ({name})"));
                }
            }
            return Err(format!("이미 쓰는 마커 이름이에요. ({name}) 예를 들어 {free}을 쓸 수 있어요."));
        }
        Err(e) => return Err(e.to_string()),
    };
    let set = s.definition_groups().map_err(|e| e.to_string())?.into_iter()
        .find(|set| set.uid == key.parent).ok_or("마커 세트를 찾을 수 없어요.")?;
    let entry = |doc: &DocumentSnapshot, k: LabelKey| {
        doc.label(&k).map(|label| json!({"name":label.name, "index":k.slot}))
            .ok_or("마커 정의를 찾을 수 없어요.")
    };
    let before = entry(s, key)?;
    let after = match &patch {
        None => before.clone(),
        Some(p) => match p.selection_after.armed_label {
            Some(next) => entry(&p.after_snapshot(), next)?,
            None => Value::Null,
        }
    };
    report.definition = Some(json!({"set":set.name, "set_uid":uid_hex(&key.parent), "before":before, "after":after}));
    Ok(patch)
}

fn additional_group(groups: &[crate::tak::LabelGroup], number: Option<usize>) -> Result<&crate::tak::LabelGroup, String> {
    match (number, groups) {
        (_, []) => Err("추가 마커를 넣을 그룹이 없어요.".into()),
        (None, [only]) => Ok(only),
        (None, _) => Err("그룹이 여러 개예요. group 번호를 입력해 주세요.".into()),
        (Some(n), sets) => n.checked_sub(1).and_then(|i| sets.get(i))
            .ok_or_else(|| "그룹 번호를 1부터 확인해 주세요.".into()),
    }
}

pub(super) fn prepare(
    s: &DocumentSnapshot, row: Value, report: &mut Report, streams: &CreationStreams, unit_scale: f32,
) -> Result<Option<EditPatch>, String> {
    let editor = LabelEditor::with_creation_streams(streams);
    let action: Action = serde_json::from_value(row).map_err(|e| e.to_string())?;
    let result = match action {
        Action::Merge { tracks, direction, range: bounds } => {
            range(s, bounds)?;
            let selection = select(s, report, &tracks)?;
            // Window uses the upper visible row, independent of selection order.
            let upper = s.track_order().iter().find(|&id| selection.selected.contains(id))
                .copied().ok_or("위쪽 마커를 찾을 수 없어요.")?;
            label::merge_tracks(&editor, s, selection, upper, bounds.map(Into::into), matches!(direction, Direction::Up))
        }
        Action::Exchange { tracks, range: bounds } => {
            let selection = select(s, report, &tracks)?;
            exchange(s, selection, range(s, bounds)?)
        }
        Action::Move { target, index } => return definition(s, report, target, DefinitionEdit::MoveTo(index)),
        Action::Rename { target, name } => return definition(s, report, target, DefinitionEdit::Rename(name)),
        Action::DeleteDefinition { target } => return definition(s, report, target, DefinitionEdit::Delete),
        _ => {
            let mut addition = None;
            let (selection, target, bounds, frame, backward, forward, fragment, gap, spike) = match action {
                Action::AddAdditional { source, name, group, new_group, range, frame, backward, forward } => {
                    let groups = s.definition_groups().map_err(|_| "추가 마커 세트를 읽지 못한 파일이라 넣을 수 없어요.")?;
                    let (key, set, create) = match (group, new_group) {
                        (Some(_), Some(_)) => return Err("group과 new_group 중 하나만 입력해 주세요.".into()),
                        (None, Some(title)) => (LabelKey { parent: [0;16], slot: 0 }, title, true),
                        (None, None) if groups.is_empty() =>
                            (LabelKey { parent: [0;16], slot: 0 }, "Additional".into(), true),
                        (number, None) => {
                            let set = additional_group(&groups, number)?;
                            let key = LabelKey { parent: set.uid, slot: set.labels.len() as i32 };
                            (key, set.name.clone(), false)
                        }
                    };
                    addition = Some((key, set, name, create));
                    (select(s, report, &[source])?, Some(key), range, frame, backward, forward, Some(false), None, None)
                }
                Action::Assign { source, target, range, frame, backward, forward, fragment, max_gap, max_spike_mm } =>
                    (select(s, report, &[source])?, Some(label_key(s, report, &target)?),
                        range, frame, backward, forward, fragment, max_gap, max_spike_mm),
                Action::Unlabel { tracks, range, frame, backward, forward, fragment, max_gap, max_spike_mm } =>
                    (select(s, report, &tracks)?, None, range, frame, backward, forward, fragment, max_gap, max_spike_mm),
                _ => unreachable!(),
            };
            let affected = range(s, bounds)?;
            let backward = backward.unwrap_or(true);
            let forward = forward.unwrap_or(true);
            if !backward && !forward { return Err("앞이나 뒤 방향을 하나 이상 선택해 주세요.".into()); }
            let source = selection.order[0];
            let free = target.is_some() && s.track(&source).is_some_and(|t| t.label.is_none());
            let scope = if bounds.is_none() && !free && fragment.unwrap_or(true) {
                LabelScope::FragmentSpike {
                    max_gap: gap.unwrap_or(10), max_spike_mm: spike.unwrap_or(45),
                    display_mm_per_unit: f64::from(unit_scale * 1000.0),
                }
            } else {
                LabelScope::SelectedOrAll { range: bounds.map(Into::into) }
            };
            // Direction still uses the reference frame on a whole track.
            let current_frame = frame.unwrap_or_else(|| {
                s.track(&source).and_then(|t| t.samples.iter().map(|p| p.frame())
                    .find(|n| (affected.first..=affected.last).contains(n))).unwrap_or(affected.first)
            });
            range(s, Some([current_frame, current_frame]))?;
            report.frame = Some(current_frame);
            if let Some((target, set, name, create)) = addition {
                let patch = editor.add_additional_in(s, &LabelRequest {
                    source, target, current_frame, scope, backward, forward,
                    increment: false, visible_labels: Vec::new(), selection,
                }, &name, create.then_some(set.as_str())).map_err(|e| e.to_string())?;
                let key = patch.selection_after.armed_label.ok_or("새 마커를 찾을 수 없어요.")?;
                report.definition = Some(json!({"set":set, "set_uid":uid_hex(&key.parent),
                    "set_created":create,"before":null, "after":{"name":name,"index":key.slot}}));
                return Ok(Some(patch));
            }
            let has_anchor = |uid: &Uid| {
                let present = s.track(uid).is_some_and(|t|
                    t.samples.binary_search_by_key(&current_frame, |p| p.frame()).is_ok());
                if !present {
                    report.skip(*uid, current_frame, current_frame, "기준 프레임에 점이 없어요.");
                }
                present
            };
            // An implicit range can cover tracks starting on different frames.
            let mut tracks = selection.order.clone();
            if frame.is_some() || matches!(scope, LabelScope::FragmentSpike { .. }) || tracks.len() == 1 {
                tracks.retain(has_anchor);
                if tracks.is_empty() { return Ok(None); }
            }
            let outcome = if let Some(target) = target {
                editor.label_with_outcome(s, &LabelRequest {
                    source, target, current_frame, scope, backward, forward,
                    increment: false, visible_labels: Vec::new(), selection,
                })
            } else {
                editor.unlabel_with_outcome(s, &UnlabelRequest {
                    tracks, current_frame, scope, backward, forward, selection,
                })
            };
            return match outcome {
                Ok(out) => {
                    let first = if backward { affected.first } else { affected.first.max(current_frame) };
                    let last = if forward { affected.last } else { affected.last.min(current_frame) };
                    if first <= last {
                        for skipped in out.skipped {
                            report.skip(skipped.uid, first, last, skipped.reason.message_ko());
                        }
                        if target.is_some() && out.patch.is_none() {
                            let reason = if out.already_assigned { "이미 같은 이름이에요." } else { "선택한 범위에 점이 없어요." };
                            report.skip(source, first, last, reason);
                        }
                    }
                    Ok(out.patch)
                }
                Err(EditError::NoChange) => Ok(None),
                Err(e) => Err(e.to_string()),
            };
        }
    };
    match result {
        Ok(patch) => Ok(Some(patch)),
        Err(EditError::NoChange) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

// Swap the two complete slices, including absences. A collision-based assignment
// cannot do this when only one side has a sample. Preserve every opaque XYZ bit.
fn exchange(s: &DocumentSnapshot, selection: EditSelection, span: AffectedFrames) -> Result<EditPatch, EditError> {
    let a = s.track(&selection.order[0]).ok_or(EditError::BeforeMismatch)?;
    let b = s.track(&selection.order[1]).ok_or(EditError::BeforeMismatch)?;
    let split = |track: &RawTrack| {
        let start = track.samples.partition_point(|p| p.frame() < span.first);
        let end = track.samples.partition_point(|p| p.frame() <= span.last);
        start..end
    };
    let left = split(a);
    let right = split(b);
    let mut changes = Vec::with_capacity(2);
    for (track, cut, replacement) in [
        (a, left.clone(), &b.samples[right.clone()]),
        (b, right, &a.samples[left]),
    ] {
        let mut after = (**track).clone();
        after.samples = [&track.samples[..cut.start], replacement, &track.samples[cut.end..]].concat().into();
        changes.push(TrackChange { uid: track.uid, before: Some(track.clone()), after: Some(after.into()) });
    }
    let result = EditResult {
        tracks: 2,
        message: format!("Exchange · {} ↔ {} · {}–{}", a.name, b.name, span.first, span.last),
        ..Default::default()
    };
    EditPatch::prepare(s, changes, selection.clone(), selection, span, result)
        .map(|patch| patch.with_transfers(|_| {
            a.samples[split(a)].iter().map(|p| (a.uid, b.uid, p.frame()))
                .chain(b.samples[split(b)].iter().map(|p| (b.uid, a.uid, p.frame()))).collect()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (EditDocument, CreationStreams) {
        let dir = crate::test_support::TempDir::new("batch_labels");
        let path = dir.join("sample.takm");
        let mut file = std::fs::File::create(&path).unwrap();
        crate::takm::write(&mut file, &crate::sample_tak::sample_tak_for_definitions(), "fixture.tak", "").unwrap();
        drop(file);
        let (input, _) = PreparedInput::read_from_path(&path).unwrap();
        let streams = CreationStreams::read_from_path(&path).unwrap();
        let mut doc = EditDocument::unloaded(path);
        doc.install_prepared(doc.revision(), input).unwrap();
        (doc, streams)
    }

    fn run(s: &DocumentSnapshot, streams: &CreationStreams, row: Value) -> EditPatch {
        prepare(s, row, &mut Report::default(), streams, 1.0).unwrap().unwrap()
    }

    #[test]
    fn additional_group_requires_a_number_for_multiple_groups_even_with_identical_names() {
        let (doc, _) = fixture();
        let mut groups = doc.snapshot().definition_groups().unwrap();
        assert!(additional_group(&[], None).is_err());
        let mut second = groups[0].clone();
        second.uid = [91;16];
        groups.push(second);
        assert!(additional_group(&groups, None).is_err());
        assert_eq!(additional_group(&groups, Some(2)).unwrap().uid, [91;16]);
    }

    #[test]
    fn additional_invalid_set_choices_leave_the_whole_batch_untouched() {
        let (mut doc, streams) = fixture();
        let original = doc.revision();
        for (name, group) in [("", None), (" ", None), ("bad\nname", None), ("Set", None), ("New", Some(1))] {
            let mut row = json!({"op":"add_additional","source":"A","name":"Point","new_group":name});
            if let Some(n) = group { row["group"] = json!(n); }
            let rows = json!([{"op":"delete_definition","target":"A"}, row]).to_string();
            let error = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap_err();
            assert!(error.contains("2행"), "{error}");
            assert_eq!(doc.revision(), original);
        }
    }

    #[test]
    fn additional_appends_in_one_group_and_accepts_a_missing_reference() {
        let (mut doc, streams) = fixture();
        let release = json!({"op":"delete_definition","target":"A"});
        let mut add = json!({"op":"add_additional","source":{"uid":uid_hex(&[1;16])},
            "name":"New","range":[4,8],"frame":6,"backward":false});
        for group in [json!(0), json!(2), Value::Null] {
            add["group"] = group;
            let original = doc.revision();
            let rows = json!([release, add]).to_string();
            assert!(apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap_err().contains("2행"));
            assert_eq!(doc.revision(), original);
        }
        add.as_object_mut().unwrap().remove("group");
        let rows = json!([release, add]).to_string();
        let receipt = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap();
        assert_eq!(receipt[1]["definition"], json!({"set":"Set","set_uid":uid_hex(&[90;16]),"set_created":false,
            "before":null,"after":{"name":"New","index":2}}));
        assert_eq!(receipt[1]["frame"], 6);
        assert_eq!(receipt[1]["changed_frames"], json!([[7,8]]));
        let snapshot = doc.snapshot();
        let track = snapshot.tracks().find(|t| t.name == "New").unwrap();
        assert_eq!(track.samples.iter().map(|p| p.frame()).collect::<Vec<_>>(), [7,8]);
    }

    #[test]
    fn missing_reference_skips_just_that_frame_without_unlabeling() {
        for row in [
            json!({"op":"unlabel","tracks":["A"],"frame":6}),
            json!({"op":"unlabel","tracks":["A"],"frame":6,"range":[5,7]}),
            json!({"op":"assign","source":"A","target":"B","frame":6}),
        ] {
            let (mut doc, streams) = fixture();
            let initial = doc.revision();
            let rows = json!([row]).to_string();
            let receipt = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap();
            assert_eq!(receipt[0]["skipped"][0]["range"], json!([6,6]));
            assert_eq!(receipt[0]["frame"], 6);
            assert_eq!(receipt[0]["changed"], false);
            assert_eq!(doc.revision(), initial);
        }
    }

    #[test]
    fn label_receipts_report_effective_reference_even_on_no_change() {
        let (mut doc, streams) = fixture();
        let rows = json!([
            {"op":"assign","source":"A","target":"A","range":[6,9]},
            {"op":"unlabel","tracks":["A"],"range":[6,8]},
            {"op":"assign","source":"A","target":"B","frame":4},
            {"op":"unlabel","tracks":["A"],"range":[7,8]}
        ]).to_string();
        let receipt = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap();
        for (row, frame) in receipt.iter().zip([7,7,4,7]) {
            assert_eq!(row["frame"], frame);
        }
        assert_eq!(receipt[3]["changed"], false);
    }

    #[test]
    fn definition_receipts_identify_empty_rows_across_move_rename_delete() {
        let (mut doc, streams) = fixture();
        let rows = json!([
            {"op":"move","target":"Empty","index":2},
            {"op":"rename","target":"Empty","name":"Knee"},
            {"op":"move","target":"Knee","index":2},
            {"op":"delete_definition","target":"Knee"}
        ]).to_string();
        let receipt = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap();
        let empty = json!({"name":"Empty","index":0});
        let moved = json!({"name":"Empty","index":2});
        let knee = json!({"name":"Knee","index":2});
        let deleted = Value::Null;
        for (row, (before, after)) in receipt.iter().zip([
            (&empty,&moved), (&moved,&knee), (&knee,&knee), (&knee,&deleted)
        ]) {
            assert_eq!(row["definition"], json!({"set":"Set","set_uid":uid_hex(&[90;16]),
                "before":before, "after":after}));
        }
        assert_eq!(receipt[2]["changed"], false);
    }

    #[test]
    fn exchange_swaps_gaps_and_collisions_and_is_an_involution() {
        let (doc, streams) = fixture();
        let s = doc.snapshot();
        let row = json!({"op":"exchange","tracks":["A","B"],"range":[4,6]});
        let after = run(&s, &streams, row.clone()).after_snapshot();
        let restored = run(&after, &streams, row).after_snapshot();
        assert_eq!(after.track_order(), s.track_order());
        for (uid, other) in [([1; 16], [2; 16]), ([2; 16], [1; 16])] {
            assert_eq!(restored.track(&uid), s.track(&uid));
            for frame in 0..=12 {
                let from = if (4..=6).contains(&frame) { other } else { uid };
                let sample = |view: &DocumentSnapshot, id| view.track(&id).unwrap().samples.iter()
                    .find(|p| p.frame() == frame).copied();
                assert_eq!(sample(&after, uid), sample(&s, from));
            }
        }
        assert!(prepare(&s, json!({"op":"exchange","tracks":["B","B"]}),
            &mut Report::default(), &streams, 1.0).is_err());
    }

    #[test]
    fn duplicate_names_require_uid_and_bad_rows_leave_the_document_alone() {
        let (original, streams) = fixture();
        let mut input = original.snapshot().input().unwrap().clone();
        input.tracks[1].name = "A".into();
        let mut doc = EditDocument::unloaded("ambiguous.takm".into());
        doc.install_input(doc.revision(), input).unwrap();
        let revision = doc.revision();
        let rows = br#"[{"op":"delete","tracks":["A"],"range":[1,2]}]"#;
        assert!(apply_rows(&mut doc, rows, &streams, 1.0).unwrap_err().contains("1행"));
        assert_eq!(doc.revision(), revision);
        let rows = json!([{"op":"delete","tracks":[{"uid":uid_hex(&[1;16])}],"range":[1,2]}]);
        let receipt = apply_rows(&mut doc, rows.to_string().as_bytes(), &streams, 1.0).unwrap();
        assert_eq!(receipt[0]["changed_frames"], json!([[1,2]]));
        assert_eq!(doc.snapshot().track(&[2;16]).unwrap().samples,
            original.snapshot().track(&[2;16]).unwrap().samples);
    }

    #[test]
    fn a_new_track_can_be_named_by_the_next_row_and_failures_rollback() {
        let (mut doc, streams) = fixture();
        let initial = doc.revision();
        let create = json!({"op":"assign","source":"A","target":"Empty","range":[1,3]});
        let delete = json!({"op":"delete","tracks":["Empty"],"range":[2,2]});
        let bad = json!({"op":"delete","tracks":["Empty"],"range":[1,999999]});
        let rows = json!([create, delete, bad]).to_string();
        let error = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap_err();
        assert!(error.contains("3행"), "{error}");
        assert_eq!(doc.revision(), initial);
        let rows = json!([create, delete]).to_string();
        let receipt = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap();
        assert_eq!(receipt[1]["changed_frames"], json!([[2,2]]));
        let s = doc.snapshot();
        let track = s.tracks().find(|t| t.name == "Empty").unwrap();
        assert_eq!(track.samples.iter().map(|p| p.frame()).collect::<Vec<_>>(), [1,3]);
    }

    #[test]
    fn compat_long_rename_retry() {
        let (doc, streams) = fixture();
        let long = "Q".repeat(65_450);
        let s = run(&doc.snapshot(), &streams, json!({"op":"rename","target":"B","name":long})).after_snapshot();
        let row = |name: &str| json!({"op":"rename","target":"A","name":name});
        let error = prepare(&s, row(&long), &mut Report::default(), &streams, 1.0).err().unwrap();
        let free = error.split_once("예를 들어 ").unwrap().1.strip_suffix("을 쓸 수 있어요.").unwrap();
        run(&s, &streams, row(free));
    }

    #[test]
    fn rename_suggests_an_unused_name() {
        let (doc, streams) = fixture();
        let s = doc.snapshot();
        let row = |name: &str| json!({"op":"rename","target":"A","name":name});
        let error = prepare(&s, row("B"), &mut Report::default(), &streams, 1.0).err().unwrap();
        assert!(error.contains("이미") && error.contains("B_2"), "{error}");
        run(&s, &streams, row("B_2"));
    }

    #[test]
    fn definition_follows_current_slots_and_names() {
        let (doc, streams) = fixture();
        let moved = run(&doc.snapshot(), &streams, json!({"op":"move","target":"A","index":0})).after_snapshot();
        assert_eq!(moved.track(&[1;16]).unwrap().label.unwrap().slot, 0);
        let renamed = run(&moved, &streams, json!({"op":"rename","target":"A","name":"New"})).after_snapshot();
        let deleted = run(&renamed, &streams, json!({"op":"delete_definition","target":"New"})).after_snapshot();
        assert!(deleted.track(&[1;16]).unwrap().label.is_none());
    }

    #[test]
    fn range_overrides_fragment_like_window_and_merge_uses_row_order() {
        let (doc, streams) = fixture();
        let s = doc.snapshot();
        let patch = run(&s, &streams, json!({"op":"assign","source":"A","target":"B",
            "range":[4,4],"max_gap":0,"max_spike_mm":0}));
        let window = LabelEditor::with_creation_streams(&streams).label_with_outcome(&s, &LabelRequest {
            source: [1;16], target: s.track(&[2;16]).unwrap().label.unwrap(), current_frame: 4,
            scope: LabelScope::SelectedOrAll { range: Some((4,4)) }, backward: true, forward: true,
            increment: false, visible_labels: vec![], selection: EditSelection::default(),
        }).unwrap().patch.unwrap();
        assert_eq!(patch.changes, window.changes);
        let merged = run(&s, &streams, json!({"op":"merge","direction":"down","tracks":["B","A"],"range":[4,4]}));
        assert_eq!(merged.changes, window.changes);
    }

    fn malformed_label_groups_take() -> Vec<u8> {
        let raw = crate::sample_tak::sample_tak_for_definitions();
        let old = crate::sample_tak::definition_group(&[("Empty", 1), ("A", 2), ("B", 3)]);
        let mut record = crate::sample_tak::definition_group(
            &[("Empty", 1), ("A", 2), ("B", 3), ("C", 4), ("D", 5)],
        );
        // The display header and member count follow the label table: make the last label
        // index and its member slot skip from 4 to 6.
        let header = record
            .windows(9)
            .position(|w| w == &[1, 0, 0, 0, 0, 5, 0, 0, 0][..])
            .unwrap();
        record[header - 4..header].copy_from_slice(&6u32.to_le_bytes());
        let slot = record.len() - 16;
        record[slot..slot + 4].copy_from_slice(&6u32.to_le_bytes());
        let c = crate::tak::container::Container::parse(&raw).unwrap();
        let mut streams = Vec::new();
        for (name, entry) in c.streams().unwrap() {
            let mut bytes = c.read_stream(entry).unwrap();
            if name == "Nodes.dat" {
                assert_eq!(&bytes[5..5 + old.len()], old.as_slice());
                bytes.splice(5..5 + old.len(), record.iter().copied());
            }
            streams.push((name, bytes));
        }
        let owned: Vec<(&str, Vec<u8>)> = streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        crate::sample_tak::cfb(&owned)
    }

    fn malformed_fixture() -> (EditDocument, CreationStreams) {
        let dir = crate::test_support::TempDir::new("batch_labels_unread");
        let path = dir.join("damaged.takm");
        let mut file = std::fs::File::create(&path).unwrap();
        crate::takm::write(&mut file, &malformed_label_groups_take(), "fixture.tak", "").unwrap();
        drop(file);
        let (input, take) = PreparedInput::read_from_path(&path).unwrap();
        assert!(take.label_groups.is_empty());
        let streams = CreationStreams::read_from_path(&path).unwrap();
        let mut doc = EditDocument::unloaded(path);
        doc.install_prepared(doc.revision(), input).unwrap();
        (doc, streams)
    }

    #[test]
    fn add_additional_refuses_label_groups_unread() {
        let (mut doc, streams) = malformed_fixture();
        let original = doc.revision();
        let rows = json!([{"op":"add_additional","source":"A","name":"Point"}]).to_string();
        let error = apply_rows(&mut doc, rows.as_bytes(), &streams, 1.0).unwrap_err();
        assert!(error.contains("추가 마커 세트를 읽지 못한 파일이라 넣을 수 없어요."), "{error}");
        assert_eq!(doc.revision(), original);
    }
}
