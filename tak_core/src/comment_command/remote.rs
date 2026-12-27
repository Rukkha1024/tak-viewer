//! Plan a single SSH command in memory. Only --from points to a local file.
use super::*;
use crate::cli_args::CommandError::{Argument, Failure};

pub fn validate(args: &[String]) -> Result<(), String> {
    parse_for_target(args, true).map(|_| ())
}

pub struct Snapshot<'a> {
    pub path: &'a str,
    pub take: &'a Take,
    pub tail: &'a [u8],
    pub next_id: u64,
    pub label: String,
}

fn report(result: impl Serialize, events: Vec<Event>) -> Result<(Value, Vec<Event>), CommandError> {
    let json = serde_json::to_value(result).map_err(|e| Failure(format!("JSON을 만들지 못했어요. ({e})")))?;
    Ok((json, events))
}

pub fn plan(
    args: &[String], source: Snapshot<'_>, save: bool, types: &TypeList,
    read_rows: impl FnOnce(&str) -> Result<Vec<u8>, String>, now: impl FnOnce() -> String,
) -> Result<(Value, Vec<Event>), CommandError> {
    let command = parse_for_target(args, true).map_err(Argument)?;
    let (parsed, count) = comments::parse_counted(&String::from_utf8_lossy(source.tail));
    let file = source.path.to_owned();
    let (kind, from, mut options) = match command {
        Command::List(list) => {
            return report(list_parsed(file, list.by, &parsed, count).0, Vec::new());
        }
        Command::Write { kind, from, options, .. } => (kind, from, options),
    };
    options.dry_run |= !save;
    let rows: Vec<Value> = read_input(&read_rows(from).map_err(Failure)?, "배열").map_err(Failure)?;
    check_journal(&parsed).map_err(Failure)?;
    if kind != Kind::Add {
        let (receipt, events) = change::remote(
            file, &rows, source.take, &parsed, kind, options, types, &now(), source.label,
        ).map_err(Failure)?;
        return report(receipt, if options.dry_run { Vec::new() } else { events });
    }
    let rows = validate_rows(&rows, source.take, options.allow_unknown_markers, types).map_err(Failure)?;
    let live = parsed.comments();
    let mut result = AddResult::plan(file, rows, &live, options, types);
    if options.dry_run || result.added.is_empty() {
        return report(result, Vec::new());
    }
    // The helper's floor includes legacy TAK sidecar IDs. TAKM may contain deleted IDs.
    let exhausted = || Failure("Comment 번호가 더 없어요.".into());
    let max = parsed.events.iter().map(|e| e.id).max().unwrap_or(0);
    let first = source.next_id.max(max.checked_add(1).ok_or_else(exhausted)?);
    first.checked_add(result.added.len() as u64).ok_or_else(exhausted)?;
    for (i, added) in result.added.iter_mut().enumerate() {
        added.id = Some(first + i as u64);
        added.number = Some(live.len() + i + 1);
    }
    result.live_total += result.added.len();
    let events = result.events(types, &now(), &source.label);
    report(result, events)
}
