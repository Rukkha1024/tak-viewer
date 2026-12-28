//! Comment commands. The viewer supplies path resolution and its Comment clock.

use crate::cli_args::{self, CommandError};
use crate::cli_json::{pretty_line, Envelope, Version};
use crate::comment_types::TypeList;
use crate::comments::{self, Comment, Event, Kind};
use crate::file_stamp::link_count;
use crate::tak::{fast_read::read_take_fast, is_take_path, MarkerKind, Take};
use crate::takm;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const USAGE: &str = "\
tak_viewer --add-comments <file.takm> --from <rows.json> [--dry-run] [--allow-unknown-markers] [--allow-duplicates]
tak_viewer --add-comments --from <batch.json> [--dry-run] [--allow-unknown-markers] [--allow-duplicates] [--envelope]
tak_viewer --edit-comments <file.takm> --from <rows.json> [--dry-run]
tak_viewer --edit-comments --from <batch.json> [--dry-run] [--envelope]
tak_viewer --delete-comments <file.takm> --from <rows.json> [--dry-run]
tak_viewer --delete-comments --from <batch.json> [--dry-run] [--envelope]
tak_viewer --list-comments <file.takm> [out.json]
tak_viewer --list-comments <file.takm> … [--json out.json] [--by agent|viewer|legacy] [--envelope]
tak_viewer --list-comments --dir <폴더> [--recursive] [--json out.json] [--by agent|viewer|legacy] [--envelope]";

#[derive(Clone, Copy, Debug, Default)]
pub struct AddOptions {
    pub dry_run: bool,
    pub allow_unknown_markers: bool,
    pub allow_duplicates: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    markers: Vec<String>,
    start: i64,
    end: i64,
    #[serde(rename = "type")]
    comment_type: String,
    text: String,
}

impl Row {
    fn from_comment(c: &Comment) -> Self {
        Self {
            markers: c.markers.clone(),
            start: c.start,
            end: c.end,
            comment_type: c.comment_type.clone(),
            text: c.text.clone(),
        }
    }

    fn duplicate_key(&self, types: &TypeList) -> Self {
        let mut key = self.clone();
        key.markers.sort_unstable();
        if let Some((kind, _)) = types.accepted(&key.comment_type) {
            key.comment_type = kind.to_owned();
        }
        key
    }

    fn into_comment(self, id: u64, types: &TypeList) -> Comment {
        let type_meaning = types.accepted(&self.comment_type).and_then(|(_, meaning)| meaning).map(str::to_owned);
        Comment {
            id,
            markers: self.markers,
            start: self.start,
            end: self.end,
            comment_type: self.comment_type,
            type_meaning,
            text: self.text,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Added {
    /// What windows show; `null` until written.
    number: Option<usize>,
    id: Option<u64>,
    #[serde(flatten)]
    content: Row,
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    row: usize,
    number: Option<usize>,
    id: Option<u64>,
    #[serde(flatten)]
    content: Row,
}

#[derive(Debug, Serialize)]
pub struct AddResult {
    file: String,
    added: Vec<Added>,
    skipped_existing: Vec<Skipped>,
    live_total: usize,
    fixed_unchanged: bool,
    dry_run: bool,
    #[serde(flatten)]
    version: Version,
}

#[derive(Debug, Serialize)]
pub struct Listed {
    /// What windows show (`Comments::number_at`), counted before any filter.
    number: usize,
    id: u64,
    #[serde(flatten)]
    content: Row,
    type_meaning: Option<String>,
    time: String,
    /// Writer of the last event that set this Comment: a command, the window (viewer) or an old row (legacy).
    by: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ListResult {
    file: String,
    comments: Vec<Listed>,
    skipped_lines: usize,
    malformed_lines: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    action_rows: Option<usize>,
    cut_tail: bool,
}

fn target(path: &Path, writing: bool) -> Result<PathBuf, String> {
    if crate::c3d::command::is_c3d(path) {
        return Err("C3D에는 Comment가 없어요. 같은 촬영의 TAKM을 열어 주세요.".into());
    }
    if !takm::is_takm_path(path) {
        return Err("기존 .takm 파일을 지정해 주세요.".into());
    }
    if writing {
        takm::check_tail(path)?;
    }
    let actual = takm::canonical_target(path)
        .map_err(|e| format!(".takm 경로를 확인하지 못했어요. ({e})"))?;
    if !takm::is_takm_path(&actual) || !actual.is_file() {
        return Err(format!(
            "기존 .takm 파일을 찾지 못했어요. ({})",
            path.display()
        ));
    }
    if writing {
        check_single_link(&actual)?;
    }
    Ok(actual)
}

// Canonical paths unify symbolic links for the window's lock and ledger.
// Hard links can have unrelated canonical paths, even inside protected input/.
fn check_single_link(path: &Path) -> Result<(), String> {
    let file = fs::File::open(path).map_err(read_error)?;
    if link_count(&file).map_err(read_error)? != 1 {
        return Err("같은 파일에 이름이 여러 개라 Comment를 쓸 수 없어요. 별도 파일로 복사해 주세요.".into());
    }
    Ok(())
}

fn read_input<T: serde::de::DeserializeOwned>(bytes: &[u8], shape: &str) -> Result<T, String> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Comment 목록을 UTF-8로 저장해 주세요.".to_owned())?;
    serde_json::from_str(text).map_err(|e| {
        format!(
            "Comment 목록을 JSON {shape}로 읽지 못했어요. ({}번째 줄, {}번째 칸)",
            e.line(),
            e.column()
        )
    })
}

fn validate_row(
    value: &Value,
    names: &HashSet<&str>,
    first: i64,
    last: i64,
    allow_unknown: bool,
    types: &TypeList,
) -> Result<Row, String> {
    let object = value.as_object().ok_or("각 행을 JSON 객체로 써 주세요.")?;
    let mut reasons = Vec::new();
    let mut markers = Vec::new();
    if let Some(values) = object.get("markers").and_then(Value::as_array) {
        for (index, v) in values.iter().enumerate() {
            match v.as_str() {
                Some(name) if !name.is_empty() && !name.contains(['\r', '\n']) => {
                    if !allow_unknown && !names.contains(name) {
                        reasons.push(format!("파일의 라벨 마커 목록에 {name:?}이 없어요. --dump FILE OUT.json에서 trajectories[].name을 확인해 주세요."));
                    }
                    markers.push(name.to_owned());
                }
                _ => reasons.push(format!(
                    "markers의 {}번째 이름은 비어 있지 않은 한 줄 글이어야 해요.",
                    index + 1
                )),
            }
        }
    } else {
        reasons.push("markers에 마커 이름 목록을 써 주세요. 마커가 없으면 []를 써요.".into());
    }
    let mut frame = |key: &str| match object.get(key).and_then(Value::as_i64) {
        Some(n) => {
            if !(first..=last).contains(&n) {
                reasons.push(format!(
                    "{key} 프레임 {n}은 파일 범위({first}~{last}) 밖이에요."
                ));
            }
            Some(n)
        }
        None => {
            reasons.push(format!("{key} 프레임은 정수로 써 주세요."));
            None
        }
    };
    let start = frame("start");
    let end = frame("end");
    if start.zip(end).is_some_and(|(start, end)| start > end) {
        reasons.push("시작 프레임이 끝 프레임보다 늦어요.".into());
    }
    let comment_type = match object.get("type") {
        None => "",
        Some(v) => match v.as_str() {
            Some("") => "",
            Some(raw) => types.accepted(raw).map(|(name, _)| name).unwrap_or_else(|| {
                let choices = if types.rows().is_empty() {
                    "현재 목록에는 종류가 없어요.".to_owned()
                } else {
                    format!("{} 중 하나를 골라 주세요.", types.names().collect::<Vec<_>>().join(", "))
                };
                reasons.push(format!("type 값 {raw:?}을 쓸 수 없어요. {choices}"));
                ""
            }),
            None => {
                reasons.push("type 값은 글로 써 주세요.".into());
                ""
            }
        },
    };
    let text = match object.get("text").and_then(Value::as_str) {
        Some(text) if !text.contains(['\r', '\n']) => comments::clean_text(text),
        Some(_) => {
            reasons.push("text에 줄바꿈을 넣을 수 없어요.".into());
            String::new()
        }
        None => {
            reasons.push("text에 한 줄 글을 써 주세요. 내용이 없으면 빈 글을 써요.".into());
            String::new()
        }
    };
    if !reasons.is_empty() {
        return Err(reasons.join(" · "));
    }
    Ok(Row {
        markers,
        start: start.expect("validated start"),
        end: end.expect("validated end"),
        comment_type: comment_type.to_owned(),
        text,
    })
}

fn marker_names(take: &Take) -> HashSet<&str> {
    take
        .trajectories
        .iter()
        .filter(|t| {
            matches!(
                t.kind,
                MarkerKind::Template | MarkerKind::SkeletonExtra | MarkerKind::OtherParent
            )
        })
        .map(|t| t.name.as_str())
        .collect()
}

fn validate_rows(rows: &[Value], take: &Take, allow_unknown: bool, types: &TypeList) -> Result<Vec<Row>, String> {
    let names = marker_names(take);
    let mut valid = Vec::with_capacity(rows.len());
    let mut errors = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        match validate_row(
            row,
            &names,
            take.start_frame,
            take.end_frame.max(take.start_frame),
            allow_unknown,
            types,
        ) {
            Ok(row) => valid.push(row),
            Err(reason) => errors.push(format!("{}번째 행: {reason}", index + 1)),
        }
    }
    if errors.is_empty() {
        Ok(valid)
    } else {
        Err(errors.join("\n"))
    }
}

struct Prepared<'a, R> {
    types: &'a TypeList,
    path: PathBuf,
    actual: PathBuf,
    before: (u64, [u8; 32]),
    rows: Vec<R>,
}

fn read_error(e: impl std::fmt::Display) -> String {
    format!(".takm을 읽지 못했어요. ({e})")
}

impl<'a, R> Prepared<'a, R> {
    fn new(path: PathBuf, types: &'a TypeList, validate: impl FnOnce(&Take) -> Result<Vec<R>, String>) -> Result<Self, String> {
        let actual = target(&path, true)?;
        let before = takm::verify_fixed_seal(&actual).map_err(read_error)?;
        let take = read_take_fast(&actual, false).map_err(read_error)?.take;
        let rows = validate(&take)?;
        if !rows.is_empty() {
            OpenOptions::new()
                .read(true)
                .append(true)
                .open(&actual)
                .map_err(|e| format!(".takm에 Comment를 쓸 수 없어요. ({e})"))?;
        }
        Ok(Self {
            types,
            path,
            actual,
            before,
            rows,
        })
    }

    fn lock(&self) -> Result<fs::File, String> {
        takm::lock_path(&self.actual).map_err(|e| format!(".takm을 잠그지 못했어요. ({e})"))
    }

    fn journal(&self) -> Result<(comments::Parsed, Option<&'static str>), String> {
        // Recheck after waiting for the lock, including before each guarded append.
        if target(&self.path, true)? != self.actual {
            return Err("읽는 동안 파일 경로가 바뀌었어요. 다시 확인해 주세요.".into());
        }
        if takm::fixed_seal(&self.actual).map_err(read_error)? != self.before {
            return Err(
                ".takm 고정 부분이 읽는 동안 바뀌었어요. 명령을 다시 실행해 주세요.".into(),
            );
        }
        takm::read_comments_with_health(&self.actual).map(|(p, note, _)| (p, note)).map_err(read_error)
    }

    fn healthy_journal(&self) -> Result<comments::Parsed, String> {
        let (parsed, damage) = self.journal()?;
        if let Some(reason) = damage {
            return Err(reason.to_owned());
        }
        check_journal(&parsed)?;
        Ok(parsed)
    }
}

fn check_journal(parsed: &comments::Parsed) -> Result<(), String> {
    if parsed.cut {
        return Err("마지막 Comment 기록이 잘렸거나 손상되어 수정하거나 지울 수 없어요.".into());
    }
    if parsed.skipped != 0 {
        return Err(format!("읽지 못한 Comment 기록이 {}개라 수정하거나 지울 수 없어요.", parsed.skipped));
    }
    Ok(())
}

impl AddResult {
    fn plan(file: String, rows: Vec<Row>, current: &comments::Comments, options: AddOptions, types: &TypeList) -> Self {
        let mut result = AddResult {
            file,
            added: Vec::new(),
            skipped_existing: Vec::new(),
            live_total: current.len(),
            fixed_unchanged: true,
            dry_run: options.dry_run,
            version: Version::new(1),
        };
        let mut seen = HashMap::new();
        if !options.allow_duplicates {
            for (index, c) in current.list().iter().enumerate() {
                seen.entry(Row::from_comment(c).duplicate_key(types))
                    .or_insert(Some((current.number_at(index), c.id)));
            }
        }
        for (index, content) in rows.into_iter().enumerate() {
            if !options.allow_duplicates {
                match seen.entry(content.duplicate_key(types)) {
                    std::collections::hash_map::Entry::Occupied(previous) => {
                        result.skipped_existing.push(Skipped {
                            row: index + 1,
                            number: previous.get().map(|(number, _)| number),
                            id: previous.get().map(|(_, id)| id),
                            content,
                        });
                        continue;
                    }
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(None);
                    }
                }
            }
            result.added.push(Added { number: None, id: None, content });
        }
        result
    }

    fn events(&self, types: &TypeList, time: &str, label: &str) -> Vec<Event> {
        self.added.iter().map(|added| {
            let id = added.id.expect("reserved ID");
            let mut event = Event::of(
                Kind::Add,
                &added.content.clone().into_comment(id, types),
                time.to_owned(),
                label.to_owned(),
            );
            // Keep agent notes separate from user intervals.
            if let Some(operation) = &mut event.operation {
                operation.insert_str(0, comments::AGENT_OPERATION_PREFIX);
            }
            event
        }).collect()
    }
}

impl Prepared<'_, Row> {
    fn plan(&mut self, options: AddOptions) -> Result<AddResult, String> {
        let current = self.journal()?.0.comments();
        Ok(AddResult::plan(self.path.display().to_string(), std::mem::take(&mut self.rows), &current, options, self.types))
    }

    fn reserve(&self, result: &mut AddResult) -> Result<(), String> {
        if result.dry_run || result.added.is_empty() {
            return Ok(());
        }
        let ids = comments::reserve_takm_ids_locked(&self.actual, result.added.len() as u64)
            .map_err(|e| format!("Comment 번호를 확보하지 못했어요. ({e})"))?;
        for (row, id) in result.added.iter_mut().zip(ids) {
            row.id = Some(id);
        }
        Ok(())
    }

    fn append(&self, result: &mut AddResult, time: &str) -> Result<(), String> {
        check_single_link(&self.actual)?;
        let label = comments::file_label(&self.path, self.before.0);
        let events = result.events(self.types, time, &label);
        let (conflict, _) = takm::append_events_locked(&self.actual, &events, None)
            .map_err(|e| format!("Comment를 저장하지 못했어요. ({e})"))?;
        if conflict.is_some() {
            return Err("다른 창에서 Comment가 바뀌었어요. 명령을 다시 실행해 주세요.".into());
        }

        let saved = takm::read_comments(&self.actual)
            .map_err(|e| format!("저장한 Comment를 다시 읽지 못했어요. ({e})"))?
            .comments();
        for added in &mut result.added {
            let id = added.id.expect("reserved ID");
            if saved.id_is_ambiguous(id)
                || saved.get(id) != Some(&added.content.clone().into_comment(id, self.types))
            {
                return Err(format!("저장한 Comment {id}의 내용이 요청과 달라요."));
            }
            added.number = Some(saved.number(id));
        }
        let after = takm::verify_fixed_seal(&self.actual)
            .map_err(|e| format!("저장 뒤 .takm 고정 부분을 확인하지 못했어요. ({e})"))?;
        if after != self.before {
            return Err("저장 뒤 .takm 고정 부분의 SHA-256이 달라요.".into());
        }
        result.live_total = saved.len();
        Ok(())
    }
}

/// Validate and append one batch, using the same lock, ID ledger, and events as a window.
pub fn add(
    path: &Path,
    json: &[u8],
    options: AddOptions,
    now: impl FnOnce() -> String,
) -> Result<AddResult, String> {
    add_with_types(path, json, options, now, &TypeList::default())
}

pub fn add_with_types(
    path: &Path,
    json: &[u8],
    options: AddOptions,
    now: impl FnOnce() -> String,
    types: &TypeList,
) -> Result<AddResult, String> {
    let rows: Vec<Value> = read_input(json, "배열")?;
    let mut prepared = Prepared::new(path.to_path_buf(), types, |take| {
        validate_rows(&rows, take, options.allow_unknown_markers, types)
    })?;
    // Dry runs never create a lock. Real adds keep lookup and append under the same lock.
    let _lock = (!options.dry_run && !prepared.rows.is_empty())
        .then(|| prepared.lock())
        .transpose()?;
    let mut result = prepared.plan(options)?;
    prepared.reserve(&mut result)?;
    if !result.dry_run && !result.added.is_empty() {
        prepared.append(&mut result, &now())?;
    }
    Ok(result)
}

mod batch;
mod change;
pub mod remote;

/// Read live rows with timestamps, including legacy rows with duplicate IDs.
pub fn list(path: &Path) -> Result<ListResult, String> {
    list_by(path, None).map(|(result, _, _)| result)
}

fn list_by(
    path: &Path,
    by: Option<&str>,
) -> Result<(ListResult, usize, Option<&'static str>), String> {
    let actual = target(path, false)?;
    let read_error = |e| format!(".takm을 읽지 못했어요. ({e})");
    takm::verify_fixed(&actual).map_err(read_error)?;
    let (parsed, note, count) = takm::read_comments_with_health(&actual).map_err(read_error)?;
    let (result, total) = list_parsed(path.display().to_string(), by, &parsed, count);
    Ok((result, total, note))
}

fn list_parsed(file: String, by: Option<&str>, parsed: &comments::Parsed, count: usize) -> (ListResult, usize) {
    let (live, sources) = parsed.comments_with_sources();
    let comments = live
        .list()
        .iter()
        .zip(sources)
        .enumerate()
        .filter_map(|(index, (c, source))| {
            let writer = comments::writer_of(source);
            if by.is_some_and(|by| by != writer) {
                return None;
            }
            Some(Listed {
                number: live.number_at(index),
                id: c.id,
                content: Row::from_comment(c),
                type_meaning: c.type_meaning.clone(),
                time: source.time.clone(),
                by: writer,
            })
        })
        .collect();
    (
        ListResult {
            file,
            comments,
            skipped_lines: parsed.skipped + usize::from(parsed.cut),
            malformed_lines: parsed.skipped,
            action_rows: (count > 0).then_some(count),
            cut_tail: parsed.cut,
        },
        live.len(),
    )
}

pub fn check_output(path: &Path) -> Result<PathBuf, String> {
    let actual = takm::canonical_target(path)
        .map_err(|e| format!("JSON을 저장할 경로를 확인하지 못했어요. ({e})"))?;
    if [path, &actual]
        .iter()
        .any(|p| is_take_path(p) || takm::is_takm_path(p) || crate::c3d::command::is_c3d(p))
    {
        return Err("JSON을 .tak, .takm 또는 .c3d 파일에 저장할 수 없어요.".into());
    }
    if takm::in_input(path) || takm::in_input(&actual) {
        return Err("input/ 폴더에는 JSON을 저장하지 않아요.".into());
    }
    Ok(actual)
}

#[derive(Debug)]
enum Command<'a> {
    Write {
        kind: Kind,
        file: Option<&'a str>,
        from: &'a str,
        options: AddOptions,
        envelope: bool,
    },
    List(ListArgs<'a>),
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(Command<'_>) = |action| match action {
    Command::Write { .. } | Command::List { .. } => (),
};

#[derive(Debug, Default)]
struct ListArgs<'a> {
    files: Vec<&'a str>,
    dir: Option<&'a str>,
    recursive: bool,
    output: Option<&'a str>,
    by: Option<&'a str>,
    envelope: bool,
}

fn is_arg_path(s: &&str) -> bool {
    !s.starts_with('-') && !s.trim().is_empty()
}

pub const JSON_OUTPUT: crate::cli_args::OutputPath = crate::cli_args::OutputPath {
    flag: "--json", optional: false, replace: true,
};

pub fn validate_args(args: &[String]) -> Result<(), String> {
    parse_args(args).map(|_| ()).map_err(|e| format!("{e:?}"))
}

fn parse_args(args: &[String]) -> Result<Command<'_>, String> {
    parse_for_target(args, false)
}

fn parse_for_target(args: &[String], remote: bool) -> Result<Command<'_>, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    match args.next() {
        Some("--list-comments") => {
            let mut list = ListArgs::default();
            // The first positional argument keeps the old single-file error contract.
            if let Some(file) = args.next_if(is_arg_path) {
                list.files.push(file);
            }
            while let Some(file) = args.next_if(|p| {
                is_arg_path(p)
                    && takm::is_takm_path(Path::new(p.trim().trim_matches(['"', '\'']).trim()))
            }) {
                list.files.push(file);
            }
            if list.files.len() == 1 {
                list.output = args.next_if(is_arg_path);
            }
            while let Some(arg) = args.next() {
                match arg {
                    "--dir" if list.dir.is_none() && list.files.is_empty() => {
                        list.dir = Some(
                            args.next()
                                .filter(is_arg_path)
                                .ok_or("--dir 뒤에 폴더를 지정해 주세요.")?,
                        );
                    }
                    flag if flag == JSON_OUTPUT.flag && list.output.is_none() => {
                        list.output = Some(
                            args.next()
                                .filter(is_arg_path)
                                .ok_or("--json 뒤에 저장할 경로를 지정해 주세요.")?,
                        );
                    }
                    "--by" if list.by.is_none() => {
                        list.by = Some(
                            args.next()
                                .filter(|by| matches!(*by, "agent" | "viewer" | "legacy"))
                                .ok_or("--by 뒤에 agent, viewer, legacy 중 하나를 써 주세요.")?,
                        );
                    }
                    "--recursive" if !list.recursive => list.recursive = true,
                    "--envelope" if !list.envelope => list.envelope = true,
                    _ => return Err(format!("이 옵션은 쓸 수 없어요. ({arg})")),
                }
            }
            if remote {
                if list.dir.is_some() || list.recursive || !list.files.is_empty() || list.output.is_some() || list.envelope {
                    return Err("서버 파일 한 개만 지정해 주세요. 결과는 화면에 써요.".into());
                }
            } else if list.dir.is_none() && (list.recursive || list.files.is_empty()) {
                return Err(
                    "--recursive는 --dir과 함께 써 주세요. 파일이나 폴더를 지정해 주세요.".into(),
                );
            }
            Ok(Command::List(list))
        }
        Some(flag @ ("--add-comments" | "--edit-comments" | "--delete-comments")) => {
            let kind = match flag {
                "--edit-comments" => Kind::Edit,
                "--delete-comments" => Kind::Delete,
                _ => Kind::Add,
            };
            let file = args.next_if(is_arg_path);
            if remote && file.is_some() {
                return Err("서버 파일은 --ssh-path에만 지정해 주세요.".into());
            }
            let mut options = AddOptions::default();
            let mut from = None;
            let mut envelope = false;
            while let Some(arg) = args.next() {
                match arg {
                    "--from" if from.is_none() => {
                        from = Some(
                            args.next()
                                .filter(is_arg_path)
                                .ok_or("--from 뒤에 JSON 파일을 지정해 주세요.")?,
                        );
                    }
                    "--dry-run" if !options.dry_run => options.dry_run = true,
                    "--allow-unknown-markers" if kind == Kind::Add && !options.allow_unknown_markers => {
                        options.allow_unknown_markers = true
                    }
                    "--allow-duplicates" if kind == Kind::Add && !options.allow_duplicates => {
                        options.allow_duplicates = true
                    }
                    "--envelope" if !remote && !envelope && file.is_none() => envelope = true,
                    _ => return Err(format!("이 옵션은 쓸 수 없어요. ({arg})")),
                }
            }
            let from = from.ok_or("--from으로 Comment 목록 JSON을 지정해 주세요.")?;
            Ok(Command::Write {
                kind,
                file,
                from,
                options,
                envelope,
            })
        }
        _ => Err("Comment 명령을 확인해 주세요.".into()),
    }
}

pub fn json_output(value: &impl Serialize, output: Option<&Path>) -> Result<(), String> {
    let json = pretty_line(value).map_err(|e| format!("JSON을 만들지 못했어요. ({e})"))?;
    match output {
        Some(path) => crate::cli_json::replace_file(path, &json),
        None => io::stdout().lock().write_all(&json),
    }
    .map_err(|e| format!("JSON을 쓰지 못했어요. ({e})"))
}

pub fn run(args: &[String], resolve: impl Fn(&str) -> PathBuf, now: impl FnOnce() -> String) -> i32 {
    run_with_types(args, resolve, now, &TypeList::default())
}

pub fn run_with_types(
    args: &[String],
    resolve: impl Fn(&str) -> PathBuf,
    now: impl FnOnce() -> String,
    types: &TypeList,
) -> i32 {
    let command = match parse_args(args) {
        Ok(command) => command,
        Err(reason) => return cli_args::finish(Err(CommandError::Argument(reason)), USAGE),
    };
    if let Command::List(list) = &command {
        if list.files.iter().any(|file| crate::c3d::command::is_c3d(&resolve(file))) {
            return cli_args::finish(Err(CommandError::Argument("C3D에는 Comment가 없어요. 같은 촬영의 TAKM을 열어 주세요.".into())), USAGE);
        }
    }
    let result = match command {
        Command::Write {
            kind,
            file,
            from,
            options,
            envelope,
        } => fs::read(resolve(from))
            .map_err(|e| format!("Comment 목록 JSON을 읽지 못했어요. ({e})"))
            .and_then(|rows| match file {
                _ if kind != Kind::Add => {
                    let input = match file {
                        Some(file) => batch::BatchRows([(file.to_owned(), read_input(&rows, "배열")?)].into()),
                        None => read_input(&rows, "파일별 객체")?,
                    };
                    let (report, failed) = change::run(input, &resolve, kind, options.dry_run, now, types);
                    if file.is_some() {
                        json_output(&report[0], None)?;
                    } else {
                        batch_output(&report, envelope, None)?;
                    }
                    Ok(failed)
                }
                Some(file) => {
                    json_output(&add_with_types(&resolve(file), &rows, options, now, types)?, None).map(|()| false)
                }
                None => {
                    let rows: batch::BatchRows = read_input(&rows, "파일별 객체")?;
                    let (report, failed) = batch::add(rows, &resolve, options, now, types);
                    batch_output(&report, envelope, None).map(|()| failed)
                }
            }),
        Command::List(list) => (|| {
            let output = list
                .output
                .map(&resolve)
                .as_deref()
                .map(check_output)
                .transpose()?;
            if list.dir.is_none() && !list.envelope && list.files.len() == 1 {
                let (report, _, _) = list_by(&resolve(list.files[0]), list.by)?;
                return json_output(&report, output.as_deref()).map(|()| false);
            }
            let paths = match list.dir {
                Some(dir) => batch::discover(&resolve(dir), list.recursive)?,
                None => list.files.into_iter().map(&resolve).collect(),
            };
            let (report, failed) = batch::list(paths, list.by);
            batch_output(&report, list.envelope, output.as_deref()).map(|()| failed)
        })(),
    };
    cli_args::finish(result.map(i32::from).map_err(CommandError::Failure), USAGE)
}

fn batch_output(
    items: &[impl Serialize],
    envelope: bool,
    out: Option<&Path>,
) -> Result<(), String> {
    if envelope {
        json_output(&Envelope::new(1, items), out)
    } else {
        json_output(&items, out)
    }
}

#[cfg(test)]
mod tests;
