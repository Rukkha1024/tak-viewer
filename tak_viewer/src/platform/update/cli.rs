//! Only inspect the fetched upstream. Installation belongs to the interactive updater.
use super::{check, Duration, Instant, PathBuf, Plan};
use crate::platform::version::VERSION;

pub(crate) struct Outcome {
    pub running: &'static str,
    pub newest: Option<String>,
    pub ready: Option<bool>,
    pub installed: Option<String>,
    pub log: Option<PathBuf>,
    pub times: Vec<(&'static str, Duration)>,
    pub error: Option<&'static str>,
}

pub(crate) fn run_update() -> Outcome {
    inspect(check)
}

pub(super) fn inspect(lookup: impl FnOnce(&mut String) -> Result<Option<Plan>, &'static str>) -> Outcome {
    let start = Instant::now();
    let mut newest = String::new();
    let result = lookup(&mut newest);
    Outcome {
        running: VERSION,
        newest: (!newest.is_empty()).then_some(newest),
        ready: result.as_ref().ok().map(Option::is_some),
        installed: None,
        log: None,
        times: vec![("check", start.elapsed())],
        error: result.err(),
    }
}

#[test]
fn equal_heads_still_read_the_upstream_version() {
    let simulate = |manifest: &str| {
        inspect(|newest| super::check_git(|args| {
            let text = match args {
                ["rev-parse", "HEAD", "@{u}"] => "one\none",
                ["show", "one:Cargo.toml"] => manifest,
                ["rev-parse", "--show-prefix"] | ["status", ..] | ["fetch", ..] => "",
                ["rev-parse", "--symbolic-full-name", "@{u}"] => "refs/remotes/origin/main",
                _ => panic!("unexpected Git command {args:?}"),
            };
            Ok(Some(text.to_owned()))
        }, newest).map(|_| None))
    };
    let latest = simulate(&format!("[workspace.package]\nversion = \"{VERSION}\""));
    assert_eq!(latest.newest.as_deref(), Some(VERSION));
    assert_eq!(latest.ready, Some(false));
    assert!(latest.installed.is_none());
    let unknown = simulate("");
    assert!(unknown.newest.is_none());
    assert_eq!(unknown.error, Some(super::BAD_VERSION));
}
