//! Take recordings out of a TAKM for good. Nothing brings them back after the command ends.
use crate::storage::{recordings, workspace};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use tak_core::cli_args::{self, CommandError::{Argument, Failure}, ValuePolicy};
use tak_core::cli_json::PRODUCER;
use tak_core::edit::save::{remove_recordings, Refused};
use tak_core::takm::actions;

pub(crate) const USAGE: &str = "tak_viewer --remove-recording FILE.takm N[,N…] [--dry-run] [--json]
명령으로 녹화를 지우면 되돌릴 수 없어요.";
const WARNING: &str = "명령으로 녹화를 지우면 되돌릴 수 없어요.";

struct Options { path: String, numbers: BTreeSet<usize>, dry_run: bool, json: bool }

#[cfg(test)]
pub(super) fn validate_args(args: &[String]) -> Result<(), String> {
    parse(args).map(|_| ())
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let path = cli_args::next_value(&mut args, "--remove-recording", ValuePolicy::NonEmpty)?.to_owned();
    let list = cli_args::next_value(&mut args, "파일 이름", ValuePolicy::NonEmpty)?;
    let numbers = list.split(',').map(|n| n.trim().parse().ok().filter(|&n| n > 0)).collect::<Option<_>>()
        .ok_or_else(|| format!("녹화 번호를 1,3처럼 써 주세요. 입력값 {list}"))?;
    let mut opt = Options { path, numbers, dry_run: false, json: false };
    for arg in args {
        match arg {
            "--dry-run" if !opt.dry_run => opt.dry_run = true,
            "--json" if !opt.json => opt.json = true,
            _ => return Err(format!("이 자리에 {arg}을(를) 쓸 수 없어요.")),
        }
    }
    Ok(opt)
}

pub(crate) fn run(args: &[String]) -> i32 { run_to(args, std::io::stdout().lock()) }

pub(crate) fn run_to(args: &[String], mut out: impl Write) -> i32 {
    if args.last().is_some_and(|arg| matches!(arg.as_str(), "--help" | "-h")) {
        return writeln!(out, "{USAGE}").map_or(1, |_| 0);
    }
    cli_args::run_with_help(args, USAGE, || {
        let opt = parse(args).map_err(Argument)?;
        match remove(&workspace::resolve_path(&opt.path), &opt) {
            Ok(text) => writeln!(out, "{text}").map(|()| 0).map_err(|e| Failure(e.to_string())),
            Err((refused, message)) => {
                if opt.json {
                    let _ = writeln!(out, "{}", json!({"producer":PRODUCER,"schema":1,"file":opt.path,"dry_run":opt.dry_run,
                        "removed":[],"refused":refused,"message":message}));
                }
                Err(Failure(message))
            }
        }
    })
}

/// The name of a refusal for scripts, without its number or text.
fn name(why: &Refused) -> String { format!("{why:?}").split('(').next().unwrap_or_default().to_owned() }

fn remove(path: &Path, opt: &Options) -> Result<String, (String, String)> {
    let refuse = |why: Refused| (name(&why), why.to_string());
    let list = match actions::list(path) {
        Ok(list) => list,
        // Not a file to list. The removal itself knows the best reason.
        Err(e) => return Err(refuse(remove_recordings(path, &[], None, true).err().unwrap_or(Refused::Damaged(e.to_string())))),
    };
    let ids: Vec<_> = list.iter().filter(|r| opt.numbers.contains(&r.number)).map(|r| r.id.clone()).collect();
    if ids.len() != opt.numbers.len() {
        return Err((name(&Refused::NoSuchRecording), recordings::missing(&list)));
    }
    let done = remove_recordings(path, &ids, None, opt.dry_run).map_err(refuse)?;
    let (before, after) = (done.swap.before.0, done.swap.saved.stamp.0);
    if opt.json {
        let removed: Vec<_> = done.recordings.iter().map(|r| json!({"number":r.number,"id":r.id,
            "start_ms":r.start_ms,"elapsed_ms":r.elapsed_ms,"complete":r.complete})).collect();
        return Ok(json!({"producer":PRODUCER,"schema":1,"file":opt.path,"dry_run":opt.dry_run,"removed":removed,
            "warning":opt.dry_run.then_some(WARNING),"size_before":before,"size_after":after}).to_string());
    }
    let word = if opt.dry_run { "Can remove" } else { "Removed" };
    let mut text: String = done.recordings.iter().map(|r|
        format!("{word} recording {} ({}.{} s)\n", r.number, r.elapsed_ms / 1000, r.elapsed_ms / 100 % 10)).collect();
    text += &format!("File size {before} -> {after} bytes");
    if opt.dry_run { text += "\nNothing was changed.\n"; text += WARNING; }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use tak_core::test_support::{args, TempDir};

    fn call(words: &[&str]) -> (i32, String) {
        let mut out = Vec::new();
        let code = run_to(&args(words), &mut out);
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn remove_recording_command() {
        let dir = TempDir::new("remove_command");
        let source = dir.join("walk.tak");
        std::fs::write(&source, tak_core::sample_tak::sample_tak()).unwrap();
        let path = tak_core::takm::convert(&source, None).unwrap().out;
        let file = path.to_str().unwrap();
        for ms in [1200, 2500, 3900] {
            actions::Recording::open(&path).unwrap().finish(0, ms, b"{}\n").unwrap();
        }
        let numbers = || actions::list(&path).unwrap().iter().map(|r| r.number).collect::<Vec<_>>();
        let old = std::fs::read(&path).unwrap();

        for wrong in [&[][..], &[file], &[file, "0"], &[file, "1,x"], &[file, ""], &[file, "1,"], &[file, "1", "2"],
            &[file, "1", "--dry-run", "--dry-run"], &[file, "1", "--force"]] {
            assert_eq!(call(wrong), (2, String::new()), "{wrong:?}");
        }
        assert_eq!(call(&["--help"]).0, 0);
        let (code, text) = call(&[file, "3,1", "--dry-run"]);
        assert_eq!(code, 0);
        println!("{text}");
        assert!(text.contains("되돌릴 수 없어요"));
        assert!(call(&[file, "1", "--help"]).1.contains("되돌릴 수 없어요"));
        assert!(super::super::recording::USAGE.contains("삭제한 창"));
        assert!(call(&[file, "1", "--dry-run", "--json"]).1.contains("되돌릴 수 없어요"));
        assert!(text.starts_with("Can remove recording 3 (3.9 s)\nCan remove recording 1 (1.2 s)\nFile size "), "{text}");
        assert!(std::fs::read(&path).unwrap() == old);

        let refused = |words: &[&str]| {
            let (code, text) = call(words);
            let row: Value = serde_json::from_str(&text).unwrap();
            println!("{row}");
            assert_eq!(code, 1);
            row["refused"].as_str().unwrap().to_owned()
        };
        assert_eq!(refused(&[file, "1,4", "--json"]), "NoSuchRecording");
        assert_eq!(refused(&[source.to_str().unwrap(), "1", "--json"]), "NotTakm");
        assert_eq!(refused(&[dir.join("no.takm").to_str().unwrap(), "1", "--json"]), "Missing");
        assert_eq!(refused(&["ssh://host/walk.takm", "1", "--json"]), "Server");
        let window = actions::playing(&path, &actions::list(&path).unwrap()[2].id).unwrap();
        assert_eq!(refused(&[file, "1,2", "--json"]), "BeingPlayed");
        assert_eq!(call(&[file, "1"]), (1, String::new()));
        drop(window);
        assert!(std::fs::read(&path).unwrap() == old);

        let (code, text) = call(&[file, " 1, 3,1", "--json"]);
        let row: Value = serde_json::from_str(&text).unwrap();
        println!("{row}");
        assert_eq!((code, row["removed"].as_array().unwrap().len(), row["dry_run"].as_bool()), (0, 2, Some(false)));
        assert_eq!(row["size_after"], std::fs::metadata(&path).unwrap().len());
        assert_eq!(numbers(), [2]);
        assert_eq!(recordings::open(&path, Some("1")).err().unwrap(), "선택한 녹화가 없어요. 이 파일에 있는 녹화 번호 2");
    }
}
