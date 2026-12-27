//! Guarded edits and deletes. All paths stay locked through verification and recovery.
use super::*;
use batch::{AddItem, BatchRows};

struct Request {
    id: u64,
    expected: Row,
    replacement: Option<Row>,
}

fn validate(rows: &[Value], take: &Take, kind: Kind, types: &TypeList) -> Result<Vec<Request>, String> {
    let names = marker_names(take);
    let mut seen = HashSet::new();
    let mut parse = |value: &Value| -> Result<Request, String> {
        let fields = value.as_object().ok_or("각 행을 JSON 객체로 써 주세요.")?;
        let id = value["id"].as_u64().ok_or("id에 저장된 고유번호를 써 주세요.")?;
        if !seen.insert(id) {
            return Err(format!("같은 id {id}를 두 번 지정했어요."));
        }
        let expected: Row = serde_json::from_value(value["expected"].clone())
            .map_err(|e| format!("expected에 이전 내용을 모두 써 주세요. ({e})"))?;
        let replacement = if kind == Kind::Edit {
            let mut raw = value["replacement"].clone();
            let _: Row = serde_json::from_value(raw.clone())
                .map_err(|e| format!("replacement에 새 내용을 모두 써 주세요. ({e})"))?;
            // Keep a saved type even if the user since removed it from the choices.
            let keep_type = raw["type"] == expected.comment_type;
            if keep_type {
                raw["type"] = Value::String(String::new());
            }
            let mut row = validate_row(
                &raw, &names, take.start_frame, take.end_frame.max(take.start_frame), false, types,
            )?;
            if keep_type {
                row.comment_type.clone_from(&expected.comment_type);
            }
            Some(row)
        } else {
            None
        };
        if fields.len() != 2 + usize::from(replacement.is_some()) {
            return Err("id, expected와 수정할 때만 replacement를 써 주세요.".into());
        }
        Ok(Request { id, expected, replacement })
    };
    rows.iter().enumerate().map(|(i, row)| {
        parse(row).map_err(|reason| format!("{}번째 행: {reason}", i + 1))
    }).collect()
}

#[derive(Serialize)]
pub(super) struct Change {
    id: u64,
    old: Row,
    new: Option<Row>,
    #[serde(skip)]
    before: Comment,
    #[serde(skip)]
    after: Option<Comment>,
    #[serde(skip)]
    source_time: String,
    #[serde(skip)]
    writer: &'static str,
}

#[derive(Serialize)]
pub(super) struct Receipt {
    file: String,
    changes: Vec<Change>,
    #[serde(skip)]
    journal_used: Option<u64>,
    #[serde(skip)]
    forward: Vec<Event>,
    #[serde(skip)]
    inverse: Vec<Event>,
    live_total: usize,
    fixed_unchanged: bool,
    dry_run: bool,
    #[serde(flatten)]
    version: Version,
}

impl Prepared<'_, Request> {
    fn plan_changes(&self, dry_run: bool) -> Result<Receipt, String> {
        let parsed = self.healthy_journal()?;
        let mut plan = Receipt::plan(self.path.display().to_string(), &self.rows, &parsed, self.types, dry_run)?;
        let file = fs::File::open(&self.actual).map_err(read_error)?;
        let len = file.metadata().map_err(read_error)?.len();
        if takm::v2::is_archive(&file, len).map_err(read_error)? {
            let archive = takm::v2::Archive::open(&file, len).map_err(read_error)?;
            plan.journal_used = Some(archive.journal().map_err(read_error)?.append_offset
                - takm::v2_write::comment_header(archive.fixed_len()));
        }
        Ok(plan)
    }

    fn prepare_events(&self, plan: &mut Receipt, time: &str) -> Result<(), String> {
        let label = comments::file_label(&self.path, self.before.0);
        plan.prepare_events(time, label)
    }
}

impl Receipt {
    fn plan(file: String, rows: &[Request], parsed: &comments::Parsed, types: &TypeList, dry_run: bool) -> Result<Self, String> {
        let (live, sources) = parsed.comments_with_sources();
        let mut changes = Vec::new();
        for (i, request) in rows.iter().enumerate() {
            let id = request.id;
            let error = |reason: &str| format!("{}번째 행: Comment {id} {reason}", i + 1);
            if live.id_is_ambiguous(id) {
                return Err(error("번호가 여러 메모에 붙어 있어요."));
            }
            let before = live.get(id).ok_or_else(|| error("메모가 없어요."))?;
            let source = sources[live.number(id) - 1];
            let old = Row::from_comment(before);
            if old != request.expected {
                return Err(error("내용이 expected와 달라요. 목록을 다시 확인해 주세요."));
            }
            if request.replacement.as_ref() == Some(&old) {
                return Err(error("이전 내용과 새 내용이 같아요."));
            }
            let after = request.replacement.clone().map(|row| {
                let mut comment = row.into_comment(id, types);
                if comment.comment_type == before.comment_type {
                    comment.type_meaning.clone_from(&before.type_meaning);
                }
                comment
            });
            changes.push(Change {
                id, old, new: request.replacement.clone(), before: before.clone(), after,
                source_time: source.time.clone(), writer: comments::writer_of(source),
            });
        }
        Ok(Receipt {
            file,
            changes,
            journal_used: None, forward: Vec::new(), inverse: Vec::new(),
            live_total: live.len(),
            fixed_unchanged: true,
            dry_run,
            version: Version::new(1),
        })
    }

    fn prepare_events(&mut self, time: &str, label: String) -> Result<(), String> {
        let plan = self;
        for change in &plan.changes {
            let after = change.after.as_ref();
            let mut event = Event::of(if after.is_some() { Kind::Edit } else { Kind::Delete },
                after.unwrap_or(&change.before), time.into(), label.clone());
            event.expected = Some(change.before.clone());
            event.operation.as_mut().unwrap().insert_str(0, comments::AGENT_OPERATION_PREFIX);
            plan.forward.push(event);

            // Preserve attribution but never reuse the original idempotency token.
            let mut inverse = Event::of(if after.is_some() { Kind::Edit } else { Kind::Add },
                &change.before, change.source_time.clone(), label.clone());
            inverse.expected = after.cloned();
            match change.writer {
                "agent" => inverse.operation.as_mut().unwrap().insert_str(0, comments::AGENT_OPERATION_PREFIX),
                "legacy" => inverse.operation = None,
                _ => {}
            }
            plan.inverse.push(inverse);
        }
        if let Some(used) = plan.journal_used.filter(|_| !plan.changes.is_empty()) {
            let size = |events: &[Event]| events.iter().map(|e| comments::encode(e).len()).sum();
            takm::v2_write::check_change_size(used, size(&plan.forward), size(&plan.inverse))
                .map_err(|e| format!("메모 변경과 복구를 모두 기록할 공간이 부족해요. {e}"))?;
        }
        Ok(())
    }

}

pub(super) fn remote(
    file: String, rows: &[Value], take: &Take, parsed: &comments::Parsed,
    kind: Kind, options: AddOptions, types: &TypeList, time: &str, label: String,
) -> Result<(Receipt, Vec<Event>), String> {
    let requests = validate(rows, take, kind, types)?;
    let mut plan = Receipt::plan(file, &requests, parsed, types, options.dry_run)?;
    plan.prepare_events(time, label)?;
    if kind == Kind::Delete && !options.dry_run {
        plan.live_total -= requests.len();
    }
    let events = std::mem::take(&mut plan.forward);
    Ok((plan, events))
}

impl Prepared<'_, Request> {
    /// Append inverse events only for changes that reached disk. Never truncate a journal.
    fn write_changes(&self, plan: &mut Receipt, undo: bool) -> Result<usize, String> {
        let live = self.healthy_journal()?.comments();
        let staged = if undo { &mut plan.inverse } else { &mut plan.forward };
        let mut events = Vec::new();
        for (change, event) in plan.changes.iter().zip(staged.drain(..)) {
            let before = Some(&change.before);
            let after = change.after.as_ref();
            let from = if undo { after } else { before };
            let current = live.get(change.id);
            if undo && current == before {
                continue;
            }
            if live.id_is_ambiguous(change.id) || current != from {
                return Err(format!("Comment {} 내용이 저장 중에 바뀌었어요.", change.id));
            }
            events.push(event);
        }
        if !events.is_empty() {
            let (conflict, _) = takm::append_events_locked(&self.actual, &events, None)
                .map_err(|e| format!("Comment를 저장하지 못했어요. ({e})"))?;
            if let Some(conflict) = conflict {
                return Err(format!("Comment {} 내용이 저장 중에 바뀌었어요.", conflict.id));
            }
        }
        let saved = self.healthy_journal()?.comments();
        for change in &plan.changes {
            let wanted = if undo { Some(&change.before) } else { change.after.as_ref() };
            if saved.id_is_ambiguous(change.id) || saved.get(change.id) != wanted {
                return Err(format!("저장한 Comment {}의 내용이 요청과 달라요.", change.id));
            }
        }
        if takm::verify_fixed_seal(&self.actual).map_err(read_error)? != self.before {
            return Err("저장 뒤 .takm 고정 부분의 SHA-256이 달라요.".into());
        }
        Ok(saved.len())
    }
}

pub(super) fn run(
    rows: BatchRows,
    resolve: impl Fn(&str) -> PathBuf,
    kind: Kind,
    dry_run: bool,
    now: impl FnOnce() -> String,
    types: &TypeList,
) -> (Vec<AddItem>, bool) {
    let locked = match batch::prepare(rows, resolve, dry_run, types, |rows, take| {
        validate(rows, take, kind, types)
    }) {
        Ok(batch) => batch,
        Err(failure) => return failure,
    };
    let mut plans = Vec::new();
    for (i, file) in locked.prepared.iter().enumerate() {
        match file.plan_changes(dry_run) {
            Ok(plan) => plans.push(plan),
            Err(error) => return batch::abandoned(&locked.paths, [(i, error)]),
        }
    }
    if plans.iter().any(|p| !p.changes.is_empty()) {
        let time = if dry_run { "2000-01-01T00:00:00+00:00".into() } else { now() };
        for (i, file) in locked.prepared.iter().enumerate() {
            if let Err(error) = file.prepare_events(&mut plans[i], &time) {
                return batch::abandoned(&locked.paths, [(i, error)]);
            }
        }
    }
    if !dry_run {
        for (i, file) in locked.prepared.iter().enumerate() {
            if plans[i].changes.is_empty() {
                continue;
            }
            match file.write_changes(&mut plans[i], false) {
                Ok(total) => plans[i].live_total = total,
                Err(error) => {
                    let mut results = Vec::new();
                    for (j, path) in locked.paths.iter().enumerate() {
                        let mut reason = (i == j).then(|| error.clone());
                        let status = if j > i || plans[j].changes.is_empty() {
                            "not_written"
                        } else {
                            match locked.prepared[j].write_changes(&mut plans[j], true) {
                                Ok(_) => "restored",
                                Err(e) => {
                                    reason = Some(format!("{} 이전 내용을 복구하지 못했어요. {e}", reason.unwrap_or_default()));
                                    "restore_failed"
                                }
                            }
                        };
                        if let Some(message) = &reason { eprintln!("{}: {message}", path.display()); }
                        results.push(AddItem::Interrupted {
                            file: path.display().to_string(), status, error: reason,
                            changes: std::mem::take(&mut plans[j].changes), version: Version::new(1),
                        });
                    }
                    return (results, true);
                }
            }
        }
    }
    (plans.into_iter().map(AddItem::Changed).collect(), false)
}
