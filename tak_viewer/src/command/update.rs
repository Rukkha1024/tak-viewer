//! Windowless update commands only check for an update.
use crate::platform::update::cli::{run_update, Outcome};
use serde_json::json;

pub(crate) const USAGE: &str =
    "tak_viewer --check-update [--json]\ntak_viewer --install-update --dry-run [--json]";

pub(crate) fn run(args: &[String]) -> Option<i32> {
    run_with(args, run_update)
}

fn run_with(args: &[String], check: impl FnOnce() -> Outcome) -> Option<i32> {
    let json = match parse(args)? { Ok(json) => json, Err(code) => return Some(code) };
    let report = check();
    println!("{}", render(&report, json));
    Some(i32::from(report.error.is_some()))
}

pub(super) fn parse(args: &[String]) -> Option<Result<bool, i32>> {
    let apply = match args.first()?.as_str() {
        "--check-update" => false,
        "--install-update" => true,
        _ => return None,
    };
    let mut json = false;
    let mut dry = false;
    for flag in &args[1..] {
        match flag.as_str() {
            "--json" if !json => json = true,
            "--dry-run" if apply && !dry => dry = true,
            _ => {
                eprintln!("옵션을 확인해 주세요. ({flag})\n{USAGE}");
                return Some(Err(2));
            }
        }
    }
    if apply && !dry {
        eprintln!("실행 중인 모든 뷰어를 확인할 수 없어 명령으로 설치할 수 없어요. 뷰어 도움말에서 설치해 주세요.");
        return Some(Err(2));
    }
    Some(Ok(json))
}

fn render(out: &Outcome, as_json: bool) -> String {
    let log = out.log.as_ref().map(|path| path.to_string_lossy());
    if as_json {
        let steps: Vec<_> = out
            .times
            .iter()
            .map(|(name, time)| json!({"name": name, "ms": time.as_secs_f64() * 1000.0}))
            .collect();
        return json!({
            "producer": {"name": "tak_viewer", "version": out.running}, "schema": 1,
            "running": out.running, "newest": out.newest, "ready": out.ready,
            "installed": out.installed, "log": log, "steps": steps, "error": out.error
        })
        .to_string();
    }
    let mut lines = vec![format!("Running: {}", out.running)];
    if let Some(version) = &out.newest {
        lines.push(format!("Newest: {version}"));
    }
    if let Some(ready) = out.ready {
        lines.push(format!("Update ready: {ready}"));
    }
    for (name, time) in &out.times {
        lines.push(format!("{name}: {:.3} ms", time.as_secs_f64() * 1000.0));
    }
    if let Some(version) = &out.installed {
        lines.push(format!("Installed: {version}"));
    }
    if let Some(path) = log {
        lines.push(format!("Update log: {path}"));
    }
    if let Some(reason) = out.error {
        lines.push(format!("Error: {reason}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_refused_before_any_lookup() {
        assert_eq!(run_with(&["--install-update".into(), "--json".into()], || panic!()), Some(2));
        assert!(USAGE.contains("--install-update --dry-run"));
    }

    #[test]
    fn update_arguments_and_formats() {
        assert_eq!(
            run(&["--install-update".into(), "file.takm".into()]),
            Some(2)
        );
        assert_eq!(
            run(&["--check-update".into(), "--json".into(), "--json".into()]),
            Some(2)
        );
        let out = Outcome {
            running: "1.0.0",
            newest: Some("1.1.0".into()),
            ready: Some(true),
            installed: Some("1.1.0".into()),
            log: Some("update.log".into()),
            times: vec![("check", std::time::Duration::from_millis(12))],
            error: None,
        };
        assert_eq!(run_with(&["--install-update".into(), "--dry-run".into()], || Outcome {
            installed: None, log: None, newest: out.newest.clone(), times: vec![],
            running: out.running, ready: out.ready, error: None,
        }), Some(0));
        assert!(render(&out, false)
            .contains("check: 12.000 ms\nInstalled: 1.1.0\nUpdate log: update.log"));
        let value: serde_json::Value = serde_json::from_str(&render(&out, true)).unwrap();
        assert_eq!(value["steps"][0]["ms"], 12.0);
        assert_eq!(value["producer"]["version"], out.running);
        assert_eq!(value["installed"], "1.1.0");
        assert_eq!(value["ready"], true);
    }
}
