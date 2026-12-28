//! One replay session. Source links belong to this invocation only.
use crate::{app::history::watch::batch, storage::workspace::resolve_path};
use std::{collections::BTreeMap, path::PathBuf};
use tak_core::cli_args::{self, CommandError::{Argument, Failure}, ValuePolicy};

pub(crate) const USAGE: &str = "tak_viewer --watch-actions LOG_OR_TAKM [--recording N] [--relink OLD NEW]
tak_viewer --edit-recording LOG_OR_TAKM [--recording N] [--relink OLD NEW] [--from EDITS.json [--dry-run | --if-edit TOKEN]]
Save requires --recording N and --if-edit TOKEN from state or preview.
Wait for recording to end before saving. You can preview while recording.
The token checks the state before editing. It does not check your list of changes.
Check the saved length (output_ms) and pieces (state.clips) in the reply.
tak_viewer --send PID [--start-recording | --stop-recording | --restore-recording N]
--stop-recording은 명령으로 시작한 녹화만 멈춰요.
--restore-recording은 녹화를 삭제한 창에서만 쓸 수 있어요.";

pub(crate) struct Options {
    pub path: PathBuf,
    pub choice: Option<String>,
    pub links: BTreeMap<String, PathBuf>,
    rows: Option<PathBuf>,
    dry: bool,
    token: Option<String>,
}

pub(crate) fn parse(args: &[String], edit: bool) -> Result<Options, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let path = resolve_path(cli_args::next_value(&mut args, "녹화", ValuePolicy::NonEmpty)?);
    let mut opt = Options { path, choice: None, links: BTreeMap::new(), rows: None, dry: false, token: None };
    while let Some(flag) = args.next() {
        let mut value = || cli_args::next_value(&mut args, flag, ValuePolicy::NonEmpty);
        match flag {
            "--recording" if opt.choice.is_none() => opt.choice = Some(value()?.to_owned()),
            "--relink" => {
                let old = value()?;
                if opt.links.insert(old.to_owned(), resolve_path(value()?)).is_some() {
                    return Err(format!("경로를 한 번만 지정해 주세요. {old}"));
                }
            }
            "--from" if edit && opt.rows.is_none() => opt.rows = Some(resolve_path(value()?)),
            "--dry-run" if edit && !opt.dry => opt.dry = true,
            "--if-edit" if edit && opt.token.is_none() => opt.token = Some(value()?.to_owned()),
            _ => return Err(format!("이 자리에 {flag}을(를) 쓸 수 없어요.")),
        }
    }
    if opt.dry && opt.rows.is_none() { return Err("--dry-run에는 --from이 필요해요.".into()); }
    if opt.token.is_some() && (opt.dry || opt.rows.is_none()) {
        return Err("--if-edit은 저장할 때만 쓸 수 있어요.".into());
    }
    Ok(opt)
}

pub(crate) fn run(args: &[String]) -> i32 {
    cli_args::run_with_help(args, USAGE, || {
        let opt = parse(args, true).map_err(Argument)?;
        let rows = opt.rows.map(|p| std::fs::read(&p)
            .map_err(|e| Failure(format!("{} 경로와 읽기 권한을 확인해 주세요. {e}", p.display())))).transpose()?;
        let result = batch::execute(&opt.path, opt.choice.as_deref(), opt.links, rows.as_deref(), opt.dry, opt.token.as_deref())
            .map_err(Failure)?;
        println!("{result}");
        Ok(0)
    })
}
