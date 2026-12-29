//! Same-day static discovery. Run only on explicit worker demand.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::file_stamp::{self, FileStamp};
use crate::tak::{self, Take};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticSearch {
    /// Canonical paths, in choice order.
    pub candidates: Vec<PathBuf>,
    pub chosen: Option<PathBuf>,
    pub reason: String,
    /// Directory or candidate I/O failures encountered during the search.
    pub warnings: Vec<String>,
}

/// Subject/day are read from the filename, independently of Progress.
pub fn session_key(path: &Path) -> Option<(&str, String)> {
    let mut parts = path.file_name()?.to_str()?.splitn(3, '_');
    let (day, code, _) = (parts.next()?, parts.next()?, parts.next()?);
    (matches!(day.len(), 6 | 8)
        && day.bytes().all(|byte| byte.is_ascii_digit())
        && (2..=4).contains(&code.len())
        && code.bytes().all(|byte| byte.is_ascii_alphabetic()))
    .then(|| (day, code.to_ascii_uppercase()))
}

pub(crate) fn alternate_a(name: &str) -> bool {
    name.match_indices("static").any(|(start, word)| {
        let rest = name[start + word.len()..]
            .trim_start_matches(|c: char| c == '_' || c == '-' || c.is_whitespace());
        rest.strip_prefix('a').is_some_and(|suffix| {
            suffix.chars().next().is_none_or(|c| {
                matches!(c, '_' | '.' | '-') || c.is_ascii_digit() || c.is_whitespace()
            })
        })
    })
}

pub fn find_static(path: &Path) -> StaticSearch {
    let mut result = StaticSearch {
        candidates: Vec::new(),
        chosen: None,
        reason: String::new(),
        warnings: Vec::new(),
    };
    let Some(key) = session_key(path) else {
        result.reason = format!(
            "Cannot read subject and day from filename: {}",
            path.display()
        );
        return result;
    };
    let absolute = match std::path::absolute(path) {
        Ok(absolute) => absolute,
        Err(error) => {
            result.reason = format!("Cannot resolve walking path: {error}");
            return result;
        }
    };
    let motion = absolute.canonicalize().unwrap_or(absolute);
    // Only the walking file's own folder. A static elsewhere is typed.
    let here = motion.parent().unwrap_or(Path::new("."));
    // One entry per name. A TAKM stands for the TAK it was made from.
    let mut found = BTreeMap::new();
    for folder in [here] {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                result
                    .warnings
                    .push(format!("{}: {error}", folder.display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    result
                        .warnings
                        .push(format!("{}: {error}", folder.display()));
                    continue;
                }
            };
            let candidate = entry.path();
            let takm = crate::takm::is_takm_path(&candidate);
            if !(takm || crate::tak::is_take_path(&candidate))
                || session_key(&candidate).as_ref() != Some(&key)
                || !candidate
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.to_ascii_lowercase().contains("static"))
            {
                continue;
            }
            match candidate.canonicalize() {
                Ok(canonical) if canonical != motion && canonical.is_file() => {
                    let choice = (!takm, canonical);
                    let name = candidate.file_stem().unwrap_or_default().to_owned();
                    let kept = found.entry(name).or_insert_with(|| choice.clone());
                    if choice < *kept {
                        *kept = choice;
                    }
                }
                Ok(_) => {}
                Err(error) => result
                    .warnings
                    .push(format!("{}: {error}", candidate.display())),
            }
        }
    }
    // Two links to one file are one candidate.
    let distinct: std::collections::BTreeSet<_> = found.into_values().map(|(_, path)| path).collect();
    result.candidates = distinct.into_iter().collect();
    result.candidates.sort_by_cached_key(|path| {
        let name = path.file_name().unwrap_or_default();
        (
            alternate_a(&name.to_string_lossy().to_ascii_lowercase()),
            name.to_owned(),
        )
    });
    result.chosen = result.candidates.first().cloned();
    result.reason = match &result.chosen {
        Some(_) => {
            "Same subject and day. Ordinary static before static_A variants, then filename.".into()
        }
        None => format!(
            "No same-subject same-day static found for {} on {}.",
            key.1, key.0
        ),
    };
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CaptureDay([i64; 3]);

impl fmt::Display for CaptureDay {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [year, month, day] = self.0;
        write!(output, "{year:04}-{month:02}-{day:02}")
    }
}

fn capture_day(properties: &[(String, String)]) -> Option<CaptureDay> {
    const KOREA_OFFSET_SECONDS: i64 = 9 * 3600;
    ["CaptureStart", "CaptureStartTime"].into_iter().find_map(|name| {
        let value = properties.iter().find(|(key, _)| key == name)?.1.trim();
        let millis: i64 = value.parse().ok()?;
        if millis <= 0 {
            return None;
        }
        let [year, month, day, ..] = crate::comments::civil_from_unix(millis / 1000 + KOREA_OFFSET_SECONDS);
        (year <= 9999).then_some(CaptureDay([year, month, day]))
    })
}

fn capture_day_at(path: &Path) -> Option<CaptureDay> {
    let file = fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    match tak::progress::read_metadata(&file, size) {
        Ok(raw) => capture_day(&tak::metadata::parse_properties(&raw).ok()?),
        // Some layouts exceed the bounded metadata reader's limits.
        Err(_) => {
            let take = tak::fast_read::read_take_fast_with_fallback(path, false, |_| {}).ok()?.take;
            capture_day(&take.metadata)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureDayMismatch {
    take: CaptureDay,
    still: CaptureDay,
}

impl fmt::Display for CaptureDayMismatch {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "촬영 날짜가 달라요. 이 파일 {}, static {}.", self.take, self.still)
    }
}

fn compare_days(take: Option<CaptureDay>, still: Option<CaptureDay>) -> Result<(), CaptureDayMismatch> {
    match (take, still) {
        (Some(take), Some(still)) if take != still => Err(CaptureDayMismatch { take, still }),
        _ => Ok(()),
    }
}

/// Check again on the loaded static in case the file was replaced after discovery.
pub fn validate_capture_days(take: &Take, still: &Take) -> Result<(), CaptureDayMismatch> {
    compare_days(capture_day(&take.metadata), capture_day(&still.metadata))
}

/// One short note when an explicit static has another person or day. `None` when they agree.
pub fn manual_difference(take: &Take, still: &Path) -> Option<&'static str> {
    const DIFFERENT: &str = "걷기 파일과 사람이나 날짜가 다른 static이에요.";
    if let (Some(walk), Some(still_key)) = (session_key(&take.path), session_key(still)) {
        if walk != still_key {
            return Some(DIFFERENT);
        }
    }
    compare_days(capture_day(&take.metadata), capture_day_at(still))
        .err()
        .map(|_| DIFFERENT)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaticUnavailable {
    NoStatic,
    UnnamedTake,
    RemoteTake,
    CaptureDayMismatch(CaptureDayMismatch),
}

impl fmt::Display for StaticUnavailable {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoStatic => output.write_str("같은 날 static 파일이 없어요."),
            Self::UnnamedTake => output.write_str("두 파일 이름 모두 날짜_사람_ 형식으로 시작해야 해요. 예를 들어 261231_abc_처럼 써 주세요."),
            Self::RemoteTake => output.write_str("원격 파일은 static 파일을 직접 골라 주세요."),
            Self::CaptureDayMismatch(dates) => write!(output, "{dates}"),
        }
    }
}

type Choice = Result<PathBuf, StaticUnavailable>;
/// A file that is not there is remembered as such.
fn stamp(path: &Path) -> Option<FileStamp> { file_stamp::at(path).ok() }

/// Keep the ranked search and its I/O warnings for the command report.
pub(super) fn choose_local(
    path: &Path,
    metadata: Option<&[(String, String)]>,
    explicit: Option<&Path>,
) -> (Choice, Option<StaticSearch>) {
    let day = match metadata {
        Some(properties) => capture_day(properties),
        None => capture_day_at(path),
    };
    let (choice, search) = choose(path, day, explicit, false, |_| {});
    // Research keeps its capture-day check for a typed static.
    let choice = match (explicit, choice) {
        (Some(explicit), Ok(_)) => check_day(day, explicit).map(|()| explicit.to_owned()),
        (_, choice) => choice,
    };
    (choice, search)
}

fn check_day(day: Option<CaptureDay>, path: &Path) -> Result<(), StaticUnavailable> {
    compare_days(day, day.and_then(|_| capture_day_at(path)))
        .map_err(StaticUnavailable::CaptureDayMismatch)
}

fn choose(
    path: &Path,
    day: Option<CaptureDay>,
    explicit: Option<&Path>,
    remote: bool,
    mut observe: impl FnMut(&Path),
) -> (Choice, Option<StaticSearch>) {
    if let Some(path) = explicit {
        observe(path);
        return (Ok(path.to_owned()), None);
    }
    if remote {
        return (Err(StaticUnavailable::RemoteTake), None);
    }
    if session_key(path).is_none() {
        return (Err(StaticUnavailable::UnnamedTake), Some(find_static(path)));
    }
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let folder = canonical.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    observe(folder);
    let mut search = find_static(path);
    let mut reason = StaticUnavailable::NoStatic;
    for candidate in &search.candidates {
        observe(candidate);
        match check_day(day, candidate) {
            Ok(()) => {
                search.chosen = Some(candidate.clone());
                return (Ok(candidate.clone()), Some(search));
            }
            Err(mismatch) if reason == StaticUnavailable::NoStatic => reason = mismatch,
            Err(_) => {}
        }
    }
    search.chosen = None;
    if matches!(reason, StaticUnavailable::CaptureDayMismatch(_)) {
        search.reason = reason.to_string();
    }
    (Err(reason), Some(search))
}

/// Standalone callers have no shared viewer request. An explicit path is used as given.
pub fn resolve_for_take(take: &Take, explicit: Option<&Path>, remote: bool) -> Result<PathBuf, StaticUnavailable> {
    choose(&take.path, capture_day(&take.metadata), explicit, remote, |_| {}).0
}

#[derive(Clone)]
pub struct StaticLookup {
    explicit: Option<Arc<PathBuf>>,
    remote: bool,
    cache: Arc<Mutex<Option<Cached>>>,
}

struct Cached {
    take: PathBuf,
    day: Option<CaptureDay>,
    files: Vec<(PathBuf, Option<FileStamp>)>,
    choice: Choice,
}

impl PartialEq for StaticLookup {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cache, &other.cache)
    }
}

impl StaticLookup {
    /// Create a shared request on the drawing thread without touching the filesystem.
    pub fn new(explicit: Option<Arc<PathBuf>>, remote: bool) -> Self {
        Self { explicit, remote, cache: Arc::new(Mutex::new(None)) }
    }

    pub fn matches(&self, explicit: Option<&Arc<PathBuf>>, remote: bool) -> bool {
        self.explicit.as_ref() == explicit && self.remote == remote
    }

    /// True when the user picked the static by hand.
    pub fn is_manual(&self) -> bool {
        self.explicit.is_some()
    }

    /// Resolve on a worker. Both consumers share the first search and its decision.
    pub fn resolve(&self, take: &Take) -> Result<PathBuf, StaticUnavailable> {
        let day = capture_day(&take.metadata);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(saved) = cache.as_ref().filter(|saved| {
            take.path == saved.take && day == saved.day
                && saved.files.iter().all(|(path, old)| stamp(path) == *old)
        }) {
            return saved.choice.clone();
        }
        let mut files = Vec::new();
        let (choice, _) = choose(&take.path, day, self.explicit.as_deref().map(PathBuf::as_path), self.remote, |p| {
            files.push((p.to_owned(), stamp(p)));
        });
        *cache = Some(Cached { take: take.path.clone(), day, files, choice: choice.clone() });
        choice
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_only_the_walking_folder_and_ranks_alternate_a_last() {
        let dir = crate::test_support::TempDir::new("biomech_static");
        let gait = dir.join("gait");
        let static_dir = dir.join("static");
        fs::create_dir(&gait).unwrap();
        fs::create_dir(&static_dir).unwrap();
        let motion = gait.join("000000_tsta_gait_static_motion.tak");
        fs::write(&motion, []).unwrap();
        for (folder, name) in [
            (&gait, "000000_tsta_00_static-A2.tak"),
            (&gait, "000000_tsta_static_zz.tak"),
            (&gait, "000000_tsta_static_aardvark.tak"),
            (&gait, "000001_tsta_static.tak"),
            (&static_dir, "000000_tstb_static.tak"),
            (&static_dir, "000000_tsta_static.takm"),
            (&static_dir, "000000_tsta_static_aa.tak"),
        ] {
            fs::write(folder.join(name), []).unwrap();
        }
        let result = find_static(&motion);
        let names: Vec<_> = result
            .candidates
            .iter()
            .map(|p| p.file_name().unwrap())
            .collect();
        // The sibling `static/` folder is not searched.
        assert_eq!(
            names,
            [
                "000000_tsta_static_aardvark.tak",
                "000000_tsta_static_zz.tak",
                "000000_tsta_00_static-A2.tak",
            ]
        );
        assert_eq!(
            result.chosen,
            Some(
                gait.join("000000_tsta_static_aardvark.tak")
                    .canonicalize()
                    .unwrap()
            )
        );
        assert!(result.warnings.is_empty());
        for name in ["000000_tsta_static_aardvark.tak", "000000_tsta_static_zz.tak", "000000_tsta_00_static-A2.tak"] {
            fs::remove_file(gait.join(name)).unwrap();
        }
        let none = find_static(&motion);
        assert!(none.chosen.is_none() && none.reason.contains("TSTA on 000000"));
    }

    #[test]
    fn a_takm_static_is_found_and_wins_over_the_tak_of_the_same_name() {
        let dir = crate::test_support::TempDir::new("biomech_static_takm");
        let motion = dir.join("000001_tsta_walk.takm");
        for name in ["000001_tsta_walk.takm", "000001_tsta_walk.tak", "000001_tsta_static_b.tak"] {
            fs::write(dir.join(name), []).unwrap();
        }
        let chosen = |motion: &Path| find_static(motion).chosen.map(|p| p.file_name().unwrap().to_owned());
        assert_eq!(chosen(&motion).unwrap(), "000001_tsta_static_b.tak");
        fs::write(dir.join("000001_tsta_static_b.takm"), []).unwrap();
        assert_eq!(chosen(&motion).unwrap(), "000001_tsta_static_b.takm");
        assert_eq!(find_static(&motion).candidates.len(), 1);
        // The order of names still decides between two statics.
        fs::write(dir.join("000001_tsta_static_a_first.takm"), []).unwrap();
        fs::write(dir.join("000001_tsta_static.tak"), []).unwrap();
        assert_eq!(chosen(&motion).unwrap(), "000001_tsta_static.tak");
    }

    #[test]
    fn missing_or_unparseable_session_has_a_reason() {
        let dir = crate::test_support::TempDir::new("biomech_missing_static");
        let result = find_static(&dir.join("00000000_ts_gait.tak"));
        assert!(result.candidates.is_empty() && result.chosen.is_none());
        assert!(result.reason.contains("TS on 00000000"));
        assert_eq!(
            session_key(Path::new("000000_TsTa_x.tak")),
            Some(("000000", "TSTA".into()))
        );
        assert!(find_static(Path::new("gait.tak"))
            .reason
            .contains("filename"));
        assert!(session_key(Path::new("000000_Subject_gait.tak")).is_none());
    }

    fn write_capture(path: &Path, timestamp: Option<i64>) {
        let property = timestamp.map_or_else(String::new, |time| {
            format!("<property name=\"CaptureStart\" value=\"{time}\"/>")
        });
        let meta = format!("<properties>{property}</properties>").into_bytes();
        let raw = crate::sample_tak::cfb(&[("MetaData.dat", meta)]);
        if crate::takm::is_takm_path(path) {
            let mut converted = Vec::new();
            crate::takm::write(&mut converted, &raw, "fixture.tak", "2031-01-02").unwrap();
            fs::write(path, converted).unwrap();
        } else {
            fs::write(path, raw).unwrap();
        }
    }

    #[test]
    fn shared_discovery_skips_a_mismatched_capture_day_and_keeps_missing_time_fallback() {
        let dir = crate::test_support::TempDir::new("biomech_capture_day");
        let fixture = |kind| dir.join(format!("{}_{}_{}", "310102", "TEST", kind));
        let walking = fixture("walk.tak");
        let first = fixture("static.tak");
        let alternate = fixture("static_A.takm");
        let midnight = crate::comments::unix_from_civil([2031, 1, 1, 15, 0, 0]) * 1000;
        fs::write(&walking, crate::sample_tak::sample_tak()).unwrap();
        let mut take = tak::read_take(&walking).unwrap();
        take.metadata.push(("CaptureStartTime".into(), midnight.to_string()));

        write_capture(&first, Some(midnight - 1));
        write_capture(&alternate, Some(midnight + 1000));
        let lookup = StaticLookup::new(None, false);
        let other_overlay = lookup.clone();
        let wanted = alternate.canonicalize().unwrap();
        assert_eq!(lookup.resolve(&take), Ok(wanted.clone()));
        assert_eq!(other_overlay.resolve(&take), Ok(wanted));

        fs::remove_file(alternate).unwrap();
        let wrong = other_overlay.resolve(&take).unwrap_err();
        assert!(matches!(wrong, StaticUnavailable::CaptureDayMismatch(_)));
        let note = wrong.to_string();
        assert!(note.contains("이 파일 2031-01-02") && note.contains("static 2031-01-01"));
        assert_eq!(resolve_for_take(&take, Some(&first), false), Ok(first.clone()));

        write_capture(&first, None);
        assert_eq!(lookup.resolve(&take), Ok(first.canonicalize().unwrap()));
        write_capture(&first, Some(midnight - 1));
        take.metadata.retain(|(key, _)| key != "CaptureStartTime");
        assert_eq!(lookup.resolve(&take), Ok(first.canonicalize().unwrap()));
    }

    #[test]
    fn already_loaded_captures_are_checked_again_after_discovery() {
        let dir = crate::test_support::TempDir::new("biomech_loaded_capture_day");
        let path = dir.join("fixture.tak");
        fs::write(&path, crate::sample_tak::sample_tak()).unwrap();
        let mut take = tak::read_take(&path).unwrap();
        let mut still = take.clone();
        let noon = crate::comments::unix_from_civil([2031, 1, 1, 12, 0, 0]) * 1000;
        take.metadata.push(("CaptureStart".into(), noon.to_string()));
        assert!(validate_capture_days(&take, &still).is_ok());
        still.metadata.push(("CaptureStart".into(), (noon + 86_400_000).to_string()));
        assert!(validate_capture_days(&take, &still).is_err());
    }

    #[test]
    fn manual_difference_names_the_person_and_the_capture_day() {
        let dir = crate::test_support::TempDir::new("biomech_manual_difference");
        let walk_path = dir.join("000001_tsta_walk.tak");
        fs::write(&walk_path, crate::sample_tak::sample_tak()).unwrap();
        let mut take = tak::read_take(&walk_path).unwrap();
        let noon = crate::comments::unix_from_civil([2031, 1, 1, 12, 0, 0]) * 1000;
        take.metadata.push(("CaptureStart".into(), noon.to_string()));
        let different = Some("걷기 파일과 사람이나 날짜가 다른 static이에요.");
        let still = |name: &str, day: i64| {
            let path = dir.join(name);
            write_capture(&path, Some(day));
            path
        };
        let same = still("000001_tsta_static.tak", noon);
        assert_eq!(manual_difference(&take, &same), None);
        let other_person = still("000001_tstb_static.tak", noon);
        assert_eq!(manual_difference(&take, &other_person), different);
        let other_day = still("000002_tsta_static.tak", noon);
        assert_eq!(manual_difference(&take, &other_day), different);
        let other_capture = still("000001_tsta_static_b.tak", noon + 86_400_000);
        assert_eq!(manual_difference(&take, &other_capture), different);
        // A name without a session key is judged by capture day alone.
        let unnamed = still("still.tak", noon);
        assert_eq!(manual_difference(&take, &unnamed), None);
        let unnamed_other = still("other.tak", noon + 86_400_000);
        assert_eq!(manual_difference(&take, &unnamed_other), different);
        take.path = "walk.tak".into();
        let other_person_same_day = still("000001_tstb_static_2.tak", noon);
        assert_eq!(manual_difference(&take, &other_person_same_day), None);
    }

    #[test]
    fn search_without_a_pick_still_refuses_another_day() {
        let dir = crate::test_support::TempDir::new("biomech_search_other_day");
        let walk = dir.join("000001_tsta_walk.tak");
        fs::write(&walk, crate::sample_tak::sample_tak()).unwrap();
        fs::write(dir.join("000002_tsta_static.tak"), crate::sample_tak::sample_tak()).unwrap();
        let take = tak::read_take(&walk).unwrap();
        assert!(matches!(resolve_for_take(&take, None, false), Err(StaticUnavailable::NoStatic)));
        assert!(matches!(
            StaticLookup::new(None, false).resolve(&take),
            Err(StaticUnavailable::NoStatic)
        ));
    }

    #[test]
    fn choose_local_checks_the_capture_day_of_an_explicit_static() {
        let dir = crate::test_support::TempDir::new("biomech_local_capture_day");
        let walk = dir.join("000001_tsta_walk.tak");
        let still = dir.join("000002_tstb_static.tak");
        let noon = crate::comments::unix_from_civil([2031, 1, 1, 12, 0, 0]) * 1000;
        fs::write(&walk, crate::sample_tak::sample_tak()).unwrap();
        let mut take = tak::read_take(&walk).unwrap();
        take.metadata.push(("CaptureStart".into(), noon.to_string()));
        write_capture(&still, Some(noon - 86_400_000));
        let (choice, search) = choose_local(&take.path, Some(&take.metadata), Some(&still));
        assert!(matches!(choice, Err(StaticUnavailable::CaptureDayMismatch(_))));
        assert!(search.is_none());
        assert_eq!(resolve_for_take(&take, Some(&still), false), Ok(still));
    }
}
