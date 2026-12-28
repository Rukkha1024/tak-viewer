//! Single-file SSH commands. Never resolve a remote filename on this computer.
use serde_json::{json, Value};
use tak_core::cli_args::{self, CommandError, ValuePolicy};
use tak_core::cli_json;
use tak_core::remote::{CancelToken, RemoteConfig, RemoteSession, RemoteWriteOutcome};
use CommandError::{Argument, Failure};

pub(crate) const USAGE: &str = "\
tak_viewer --edit --ssh-open ALIAS --ssh-path FILE --from EDITS.json [--ssh-save]
tak_viewer --add-comments --ssh-open ALIAS --ssh-path FILE --from ROWS.json [--ssh-save]
tak_viewer --edit-comments --ssh-open ALIAS --ssh-path FILE --from ROWS.json [--ssh-save]
tak_viewer --delete-comments --ssh-open ALIAS --ssh-path FILE --from ROWS.json [--ssh-save]
tak_viewer --list-comments --ssh-open ALIAS --ssh-path FILE [--by agent|viewer|legacy]
tak_viewer --to-takm --ssh-open ALIAS --ssh-path FILE.tak [--ssh-save]
Use --ssh-platform linux|windows and --ssh-python COMMAND if needed.
Preview by default. Use --ssh-save to update TAKM or create it next to TAK.";

pub(crate) fn matches(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("--edit" | "--add-comments" |
        "--edit-comments" | "--delete-comments" | "--list-comments" | "--to-takm"))
        && args.iter().any(|s| s.starts_with("--ssh-"))
}

#[derive(Debug)]
pub(super) struct Target {
    host: String,
    pub(super) path: String,
    pub(super) output: String,
    pub(super) save: bool,
    platform: String,
    config: RemoteConfig,
}

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn parse(args: &[String]) -> Result<(Target, Vec<String>), String> {
    let mut rest = vec![args[0].clone()];
    let mut iter = args[1..].iter().map(String::as_str).peekable();
    let (mut host, mut path, mut python, mut platform) = (None, None, None, None);
    let (mut save, mut dry) = (false, false);
    while let Some(flag) = iter.next() {
        let slot = match flag {
            "--ssh-open" => &mut host,
            "--ssh-path" => &mut path,
            "--ssh-platform" => &mut platform,
            "--ssh-python" => &mut python,
            "--ssh-save" if !save => { save = true; continue; }
            "--dry-run" if !dry => { dry = true; continue; }
            "--dry-run" => return Err("--dry-run은 한 번만 써 주세요.".into()),
            _ if flag.starts_with("--ssh-") => return Err(format!("서버 옵션을 확인해 주세요. ({flag})")),
            _ => { rest.push(flag.to_owned()); continue; }
        };
        if slot.is_some() { return Err(format!("{flag}는 한 번만 써 주세요.")); }
        *slot = Some(cli_args::next_value(&mut iter, flag, ValuePolicy::NonEmpty)?.to_owned());
    }
    if (dry && save) || ((dry || save) && args[0] == "--list-comments") {
        return Err("--ssh-save와 --dry-run 중 하나만 쓰고 목록을 볼 때는 둘 다 빼 주세요.".into());
    }
    let host = host.ok_or("--ssh-open 뒤에 서버 별칭을 써 주세요.")?;
    let path = path.ok_or("--ssh-path 뒤에 서버 파일 이름을 써 주세요.")?;
    let platform = platform.unwrap_or_else(|| "linux".into());
    let mut config = RemoteConfig::default();
    let command = match platform.as_str() {
        "windows" => &mut config.windows_python,
        "linux" => &mut config.linux_python,
        _ => return Err(format!("--ssh-platform은 linux 또는 windows예요. ({platform})")),
    };
    if let Some(python) = python { *command = python; }
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit(['/', '\\']).next().unwrap();
    if !(name.ends_with(".tak") && name.len() > 4
        || name.ends_with(".takm") && name.len() > 5 && args[0] != "--to-takm") {
        return Err(format!("서버의 TAK 또는 TAKM 파일을 지정해 주세요. 변환은 TAK만 돼요. ({path})"));
    }
    match args[0].as_str() {
        "--edit" => { super::edit::remote_from(&rest[1..])?; }
        "--to-takm" if rest.len() != 1 => return Err(format!("변환 옵션을 확인해 주세요. ({})", rest[1])),
        "--to-takm" => {}
        _ => super::ssh_comments::validate(&rest)?,
    }
    Ok((Target { host, path, output:String::new(), save, platform, config }, rest))
}

fn finish(target: &Target, mut receipt: Value, result: Result<RemoteWriteOutcome, String>) -> (Value, i32) {
    match result {
        Ok(saved) => {
            receipt["out"] = json!(saved.path);
            receipt["existing"] = json!(saved.existing);
            receipt["output_bytes"] = json!(saved.output_bytes);
            receipt["imported_comments"] = json!(saved.imported_comments);
            if saved.existing {
                receipt["error"] = json!("이미 있는 TAKM은 덮어쓰지 않았어요. 그 파일을 열어 확인해 주세요.");
                return (receipt, 1);
            }
            receipt["saved"] = json!(true);
            receipt["verified"] = json!(true);
            receipt["source_unchanged"] = json!(target.path != target.output);
            (receipt, 0)
        }
        Err(error) => {
            let append = receipt.get("file").is_some() && target.path == target.output;
            let kind = error.split_once(": ").map(|pair| pair.0);
            // An in-place append can fail during flush, verification or reopen.
            if (append && !matches!(kind, Some("invalid_request" | "comment_conflict"))) || !matches!(kind,
                Some("invalid_request" | "invalid_file" | "payload_too_large" |
                     "comment_conflict" | "verification_failed" | "codec_unavailable" | "source_changed"))
            {
                receipt["saved"] = Value::Null;
                receipt["source_unchanged"] = Value::Null;
                receipt["recovery"] = json!(format!(
                    "저장 여부를 알 수 없어요. 다시 시도하기 전에 {} 서버의 {} 파일을 다시 열어 마커와 Comment를 확인해 주세요.",
                    target.host, target.output));
            }
            receipt["error"] = json!(error);
            (receipt, 1)
        }
    }
}

fn execute(target: &mut Target, args: &[String]) -> Result<(Value, i32), CommandError> {
    let mut session = RemoteSession::connect(&target.host, &target.platform, target.config.clone()).map_err(Failure)?;
    let cancel = CancelToken::default();
    let command = args[0].as_str();
    let plan = session.edit_target(&target.path, command == "--list-comments", command == "--add-comments", &cancel)
        .map_err(Failure)?;
    target.path.clone_from(&plan.source.path);
    target.output = plan.destination;
    let mut receipt = json!({"producer":cli_json::PRODUCER, "schema":1, "host":target.host,
        "source":target.path, "out":target.output, "dry_run":!target.save,
        "saved":false, "verified":false, "source_unchanged":true});
    if plan.existing {
        receipt["existing"] = json!(true);
        receipt["error"] = json!("이미 있는 TAKM은 덮어쓰지 않아요. 그 파일을 열어 확인해 주세요.");
        return Ok((receipt, 1));
    }
    if !target.save {
        receipt["checked"] = json!(["path", "container", "destination"]);
        receipt["save_only"] = json!(["lock", "write_access", "source_recheck", "publication", "verification"]);
    }
    if command == "--to-takm" {
        receipt["source_bytes"] = json!(plan.source.file_size());
        if !target.save { return Ok((receipt, 0)); }
        return Ok(finish(target, receipt, session.convert(&plan.source, &cancel)));
    }
    let mut loaded = session.open(&target.path, &cancel).map_err(Failure)?;
    if loaded.source != plan.source {
        return Err(Failure("서버 파일이 바뀌었어요. 다시 열어 주세요.".into()));
    }
    if let Some((tail, floor)) = plan.imported {
        loaded.comments = tail;
        loaded.next_comment_id = floor;
    }
    let (plan, parts, events) = if command == "--edit" {
        let (plan, snapshot) = super::edit::remote(&args[1..], target, &loaded)?;
        let parts = loaded.edit_streams.serialize(&snapshot).map_err(Failure)?;
        (plan, Some(parts), Vec::new())
    } else {
        let (mut plan, events) = super::ssh_comments::remote(args, target, &loaded)?;
        if command == "--list-comments" {
            plan["producer"] = json!(cli_json::PRODUCER);
            plan["schema"] = json!(1);
            plan["host"] = json!(target.host);
            return Ok((plan, 0));
        }
        (plan, None, events)
    };
    receipt.as_object_mut().unwrap().extend(plan.as_object().unwrap().clone());
    if !target.save {
        receipt["checked"].as_array_mut().unwrap().push(json!("rows"));
    }
    let import_only = command == "--add-comments" && target.path != target.output
        && receipt["skipped_existing"].as_array().is_some_and(|rows| !rows.is_empty());
    if !target.save || (parts.is_none() && events.is_empty() && !import_only) {
        return Ok((receipt, 0));
    }
    let streams = match &parts {
        Some((nodes, channels)) => Some((nodes.as_slice(), channels.as_slice())),
        None if target.path != target.output => Some((&[][..], &[][..])),
        None => None,
    };
    let (mut receipt, code) = match session.submit_patch(&loaded.source, streams, &events, &cancel) {
        Err(message) => {
            receipt["error"] = json!(message);
            (receipt, 1)
        }
        Ok(result) => finish(target, receipt, result),
    };
    if code != 0 && command != "--edit" {
        super::ssh_comments::mark_unsaved(&mut receipt);
    } else if command == "--add-comments" && receipt["imported_comments"].as_u64().unwrap_or(0) > 0 {
        match session.open(receipt["out"].as_str().unwrap(), &cancel) {
            Ok(saved) => super::ssh_comments::refresh_added(&mut receipt, &saved.comments),
            Err(message) => {
                super::ssh_comments::mark_unsaved(&mut receipt);
                receipt["warning"] = json!(format!("저장했지만 Comment 순서를 확인하지 못했어요. {message}"));
            }
        }
    }
    Ok((receipt, code))
}

pub(crate) fn run(args: &[String]) -> i32 {
    let (mut target, args) = match parse(args) {
        Ok(value) => value,
        Err(message) => return cli_args::finish(Err(Argument(message)), USAGE),
    };
    let (receipt, code) = match execute(&mut target, &args) {
        Ok(value) => value,
        Err(Argument(message)) => return cli_args::finish(Err(Argument(message)), USAGE),
        Err(Failure(message)) => (json!({"producer":cli_json::PRODUCER,"schema":1,
            "host":target.host,"source":target.path,"out":(!target.output.is_empty()).then_some(&target.output),
            "saved":false,"error":message}), 1),
    };
    println!("{receipt}");
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn only_explicit_save_can_publish() {
        for cmd in ["--edit", "--add-comments", "--delete-comments", "--edit-comments"] {
            let base = format!("{cmd} --ssh-open lab --ssh-path /dir/run.TAK --from rows.json");
            let (target, rest) = parse(&args(&base)).unwrap();
            assert_eq!(rest, args(&format!("{cmd} --from rows.json")));
            assert_eq!(target.path, "/dir/run.TAK");
            assert!(target.output.is_empty()); // Only the server can supply it.
            assert!(!target.save);
            assert!(parse(&args(&format!("{base} --ssh-save"))).unwrap().0.save);
            for extra in ["--ssh-save --dry-run", "--ssh-save --ssh-save", "--out a.takm",
                          "--ssh-open other", "--ssh-path a.takm", "--unknown"] {
                assert!(parse(&args(&format!("{base} {extra}"))).is_err(), "{cmd} {extra}");
            }
        }
        assert!(parse(&args("--to-takm --ssh-open lab --ssh-path test.takm")).is_err());
        assert!(parse(&args("--list-comments --ssh-open lab --ssh-path test.takm --ssh-save")).is_err());
        assert!(!matches(&args("--edit local.takm --from rows.json --out new.takm")));
    }

    #[test]
    fn lost_reply_names_destination_and_rejection_does_not_claim_save() {
        let (mut target, _) = parse(&args("--to-takm --ssh-open lab --ssh-path /a/..tak --ssh-save")).unwrap();
        target.output = "/a/..tak.takm".into();
        let receipt = json!({"saved":false});
        let (lost, code) = finish(&target, receipt.clone(), Err("connection lost".into()));
        assert_eq!(code, 1);
        assert_eq!(lost.get("saved"), Some(&Value::Null));
        assert!(lost["recovery"].as_str().unwrap().contains("/a/..tak.takm"));
        let (refused, code) = finish(&target, receipt, Err("source_changed: replaced".into()));
        assert_eq!(code, 1);
        assert_eq!(refused["saved"], false);
        target.path.clone_from(&target.output);
        let (uncertain, _) = finish(&target, json!({"file":target.path,"saved":false}),
                                    Err("verification_failed: append".into()));
        assert_eq!(uncertain.get("saved"), Some(&Value::Null));
        assert!(uncertain["recovery"].is_string());
    }
}
