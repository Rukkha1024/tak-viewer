//! Offline discovery. No parser execution or filesystem access.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const TABLE: &str = include_str!("../../../docs/cli-coverage.csv");
const OUTPUTS: &str = include_str!("../../../docs/cli-outputs.md");
pub(super) const WINDOW_GUIDE: &str = include_str!("../../../docs/agent-windows.md");

// One record per line. Quoted cells may contain commas and doubled quotes.
pub(super) fn cells(line: &str) -> Vec<String> {
    let mut quoted = false;
    let mut row = vec![String::new()];
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.next_if_eq(&'"').is_some() => row.last_mut().unwrap().push('"'),
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(String::new()),
            _ => row.last_mut().unwrap().push(c),
        }
    }
    assert!(!quoted, "unclosed quote in {line}");
    row
}

pub(super) fn flags(line: &str) -> impl Iterator<Item=&str> {
    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|s| s.strip_prefix("--").is_some_and(|n| n.starts_with(|c: char| c.is_ascii_lowercase())))
}

fn primary(line: &str) -> Option<&str> {
    let first = line.split_once("tak_viewer ")?.1.split_whitespace()
        .map(|s| s.trim_matches(['[', ']'])).find(|s| *s != "--headless")?;
    first.starts_with("--").then_some(first)
}

fn option(cmd: &str, name: &str) -> Value {
    use super::headless::graph_gesture as gesture;
    let graph = gesture::Gesture::parse(cmd).is_some();
    let output = match cmd {
        "--activity-numbers" => Some(super::activity::OUTPUT_PATH),
        "--body-numbers" | "--overlay-numbers" => Some(super::frames::OUTPUT_PATH),
        "--edit" => Some(super::edit::OUTPUT_PATH),
        "--reconstruct" => Some(super::reconstruct::OUTPUT_PATH),
        "--send" => [super::send::OUTPUT_PATH, super::send::EXPORT, super::send::BATCH,
            super::send::PICTURE, super::send::PICTURE_VIEW]
            .into_iter().find(|p| p.flag == name),
        "--ssh-open" | "--ssh-workspace" => [crate::shot::OUTPUT_PATH, super::ssh_probe::DUMP,
            super::ssh_probe::TIMELINE, super::ssh_probe::SHOTS].into_iter().find(|p| p.flag == name),
        "--to-takm" => Some(tak_core::takm::OUTPUT_PATH),
        "--check" => Some(super::check::OUTPUT_PATH),
        "--capture" => Some(crate::capture::OUTPUT_PATH),
        _ if graph => Some(gesture::OUTPUT_PATH),
        "--summary" => Some(tak_core::summary_command::JSON_OUTPUT),
        "--biomech" => Some(tak_core::biomech_command::JSON_OUTPUT),
        "--list-comments" => Some(tak_core::comment_command::JSON_OUTPUT),
        "--verify-takm" => Some(tak_core::takm::verify::JSON_OUTPUT),
        "--list-comment-types" => Some(crate::comment_types::JSON_OUTPUT),
        _ => None,
    }.filter(|path| path.flag == name);
    let choices;
    let bounds;
    let (kind, domain) = match name {
        "--picture" | "--picture-view" => ("path","OUT.png"),
        "--json" if output.is_some() => ("path","OUT.json"),
        "--graph-layout" if graph => { choices=gesture::LAYOUTS.map(|p| p.0).join("|"); ("enum",choices.as_str()) },
        "--bench-size" if graph => { bounds=format!("WxH, each {:?}",gesture::DIMENSION); ("dimensions",bounds.as_str()) },
        "--bench-select" if graph => { bounds=format!("{:?}",gesture::SELECT); ("integer",bounds.as_str()) },
        "--bench-play" if graph => { bounds=format!("{:?}",gesture::PLAY); ("number",bounds.as_str()) },
        "--bench-window" if graph => { bounds=format!("{:?}",gesture::WINDOW); ("integer",bounds.as_str()) },
        "--graph-y-zoom" => ("number","positive"),
        "--joint-bar-scale" => {
            choices = crate::anatomy::panel::JOINT_SCALES.map(crate::anatomy::driver::scale_name).join("|");
            ("enum", choices.as_str())
        }
        "--view" | "--views" if matches!(cmd,"--capture"|"--check") => {
            choices=crate::capture::VIEWS.iter().map(|p|p.0).chain(["all"]).collect::<Vec<_>>().join("|");
            ("list",choices.as_str())
        }
        "--frames" if cmd=="--capture" => ("string","N|A,B|A:B[:STEP]|even:N"),
        "--frames" if cmd=="--check" => ("string","N|A,B|A:B[:STEP]|even:N|auto|auto:N"),
        "--frames" if cmd=="--summary" => ("string","A:B|N|A,B"),
        "--frames" if matches!(cmd,"--export-c3d"|"--export-c3d-batch"|"--send") =>
            ("range","START:END (number, take or working)"),
        "--frames" => ("range","START:END"),
        "--roles" => ("list","role per file"),
        "--names" => { choices=tak_core::c3d::command::NAMES.map(|p|p.0).join("|"); ("enum",choices.as_str()) },
        "--anatomy-layers" => ("list","muscles|bones|connective|head|none"),
        "--context-menu" => ("string","ROW[,ROW]|workspace:ROW|editors:ROW|ssh:ROW"),
        "--crop" => ("rectangle","x,y,w,h"),
        "--drop-preview" => ("string","x,y FILE..."),
        "--device-list" => ("enum","folded"),
        "--graph-list" => ("enum","open"),
        "--ssh-label" => ("enum","unlabel"),
        "--bench-screenshot" | "--source-dir" | "--source" | "--anatomy-static" => ("path","path"),
        "--relink" => ("path pair","OLD NEW"),
        "--shot-tabs" => ("optional integer pair","N[:POINTS]"),
        "--shot-marker-order" => ("list","[PREFIX:]NAME[,NAME]"),
        "--shot-c3d-sample" => ("enum","one|several|more|not-writable|not-readable|empty|hard|search|new-folder|start-list"),
        "--shot-help-size" => ("dimensions","WIDTHxHEIGHT[@SCALE]"),
        "--plate" => ("string","INDEX|NAME"),
        "--plates" | "--plate-light" | "--force-arrow" | "--plate-numbers" => ("enum","on|off"),
        "--arrow-size" => ("string","0..1000|file"),
        "--minimum-force" if cmd == "--numbers" => ("number","NUMBER>=0"),
        "--minimum-force" => ("string","NUMBER>=0|file"),
        "--plate-settings" => ("boolean","flag"),
        "--timeout" | "--bench-window" | "--bench-select" | "--inject" | "--inject-at"
        | "--max-gap" | "--at" => ("integer","N"),
        "--set-markers" => ("string","N|all"),
        "--bench-play" | "--mass" | "--height" | "--scale" | "--ankle-width-l" | "--ankle-width-r"
        | "--knee-width-l" | "--knee-width-r" => ("number","positive"),
        "--bench-prepare-pattern" | "--headless" | "--list-settings" => ("boolean","flag"),
        "--json" => ("boolean","flag"),
        "--tab" if cmd == "--only" => ("boolean","new tab"),
        "--tab" => ("string","N|id:ID"),
        "--frame" | "--if-tab" | "--if-target" | "--if-file" | "--wait" | "--restore-recording"
        | "--view" | "--trail" | "--top" | "--pick-comment" => ("integer","N"),
        "--range" if cmd == "--send" => ("integer pair","FIRST LAST"),
        "--range" | "--working-range" => ("range","A-B"),
        "--span" => ("range or word","A-B|all"),
        "--from" | "--edit" | "--save-as" | "--open" | "--overlay" | "--out" | "--dir" | "--out-dir"
        | "--static" | "--ssh-path" | "--screenshot" => ("path","path"),
        "--set" => ("string","NAME=VALUE (see controls)"),
        "--select" if cmd == "--send" => ("list","NAME|uid:HEX|name:TEXT"),
        "--select" | "--markers" => ("list","A,B"),
        "--if-window" | "--discard" | "--id" | "--lookup" | "--name" => ("string","text"),
        "--vars" => ("group or list","ID[,ID...]|cop|grf|com|angles|center_of_pressure|ground_reaction_force|free_moment|center_of_mass|segment_centroid|virtual_medial|joint_angle|joint_center|segment_pose"),
        "--skeleton" => ("string","NAME|UID"),
        "--axis" => ("string","visual3d|motionbuilder|AXES"),
        "--edit-comment" => ("string","ID|ID:markers|ID:frames|ID:comment|ID:type"),
        "--graph-lock" => ("list","NAME[,NAME...]"),
        "--marker" => ("list","ROLE=NAME[,ROLE=NAME...]"),
        "--rate" => ("enum","point|analog"),
        "--ssh-platform" => ("enum","linux|windows"),
        "--scene-view" => ("enum","perspective|front|back|left|right|top|bottom"),
        "--size" | "--bench-size" => ("dimensions","WxH"),
        "--control" | "--exchange" => ("string","A=B"),
        "--emg-map" => ("path","MAP"),
        "--ssh-open" => ("string","ALIAS"),
        "--ssh-python" => ("string","COMMAND"),
        "--bench-workspace" => ("path","DIR"),
        "--channel-names" => ("string","NAMES"),
        "--device-cells" => ("string","CELLS"),
        "--device-chain" => ("string","DEVICE=CHAIN"),
        "--device-drag" => ("string","DEVICE:CELL"),
        "--device-fill" => ("string","DEVICE"),
        "--device-grid" => { choices=crate::model::graph_cells::DEVICE_GRIDS.join("|"); ("enum",choices.as_str()) },
        "--device-open" => ("string","DEVICE"),
        "--device-pane-size" => ("dimensions","WxH, each 100..=4096"),
        "--graph-cells" => ("string","ROWSxCOLS:CELL,…"),
        "--graph-enlarge" => ("integer","zero-based cell index"),
        "--combine" => ("list","PLATE,PLATE"),
        "--graph-layout" => { choices=crate::ui::graph::tracks::LAYOUTS.map(|p|p.0).join("|"); ("enum",choices.as_str()) },
        "--graph-open" => ("enum","shape|save|filter"),
        "--graph-zoom" => ("string","A-B"),
        "--most-gaps" => ("integer","N"),
        "--repeat" => ("integer","N"),
        "--bench-overlay" => ("path","FILE"),
        "--extra-segment" => ("string","NAME=SEGMENT"),
        "--fit" => { choices=crate::capture::FITS.iter().map(|p|p.0).collect::<Vec<_>>().join("|"); ("enum",choices.as_str()) },
        "--if-edit" => ("string","TOKEN"),
        "--recording" => ("integer","N"),
        "--units" => { choices=tak_core::c3d::command::UNITS.map(|p|p.0).join("|"); ("enum",choices.as_str()) },
        "--by" => ("enum","agent|viewer|legacy"),
        "--find" => ("string","TEXT"),
        "--angle" => ("string","A,B,C"),
        "--distance" => ("string","A,B"),
        "--gap-from" => ("integer","N"),
        "--anatomy-expand" => ("string","GROUP"),
        "--anatomy-hide" => ("string","ID1,ID2"),
        "--anatomy-joint" => ("string","REFERENCE,MOVING"),
        "--anatomy-pick" => ("string","IDS"),
        "--anatomy-search" => ("string","TEXT"),
        "--anatomy-skeleton" => ("string","NAME_OR_UID"),
        "--crop-panel" => ("string","NAME"),
        "--hide" => ("enum","1|2|3"),
        "--hover" => ("string","NAME"),
        "--progress-menu" => ("string","NAME"),
        "--settings-file" => ("path","COPY.ron"),
        "--shot-label" => ("string","SOURCE=TARGET"),
        "--shot-marker-menu" => ("enum","menu|info|label"),
        "--shot-update" => ("enum","menu|ready|progress|restart|download|offline|missing|damaged|swap|readonly|renamed|recovery|busy|log|current"),
        "--ssh-demo" => ("enum","off|connecting|connected|markers_ready|lost|top_windows|top_linux|progress"),
        "--type-strip" => ("string","ID"),
        "--export-c3d" => ("path","OUT.c3d"),
        "--export-c3d-batch" => ("path","DIR"),
        "--ssh-cancel-after-ms" => ("integer","N"),
        "--ssh-comment" => ("string","TEXT"),
        "--ssh-dump" => ("path","OUT.json"),
        "--ssh-milestone-shots" => ("path","NEW_DIR"),
        "--ssh-stall-cancel-after-ms" => ("integer","N"),
        "--ssh-timeline" => ("path","OUT.json"),
        "--xyz" => ("string","A,B"),
        _ => ("boolean","flag"),
    };
    let condition = match (cmd, name) {
        (_, "--graph-enlarge") => "requires --graph-cells containing zero-based cell N",
        (_, "--shot-marker-menu") => "requires --headless and --select",
        (_, "--frames") if matches!(cmd,"--export-c3d"|"--export-c3d-batch"|"--send") =>
            "C3D export only. Either endpoint working requires --working-range",
        ("--summary", "--frames") => tak_core::summary_command::FRAME_LIST_CONDITION,
        ("--add-comments"|"--edit-comments"|"--delete-comments","--envelope") => "batch only, omit positional file",
        ("--bench-edit","--prepared"|"--support-reference"|"--successive"|"--set-markers") => "pattern only",
        (c,"--ssh-open"|"--ssh-path"|"--ssh-platform"|"--ssh-python"|"--ssh-save") if !c.starts_with("--ssh-") =>
            "remote only, use --ssh-open and --ssh-path instead of local file",
        ("--bench-edit","--inject-at") => "requires --markers and --inject",
        ("--only","--name") => "after --tab",
        ("--only","--span") => "required for every tab, before the first --tab for all of them",
        ("--ssh-test-progress","--ssh-platform"|"--ssh-python") =>
            "both required, folder tak_viewer_agent_test_* directly under platform root",
        ("--send","--discard") => "close, exit or supported setting",
        ("--screenshot","--anatomy-static"|"--anatomy-skeleton") => "enable anatomy display",
        ("--screenshot","--shot-help"|"--shot-help-bottom"|"--shot-help-size") => "headless help screenshot without input files",
        ("--screenshot","--shot-tabs") => "headless, N from 0 to 30",
        ("--send","--dry-run") => "edit, save or export only",
        ("--screenshot","--scale"|"--crop-only") => "requires --crop or --crop-panel",
        ("--summary", "--xyz") => "one file, up to 8 names and 500 frames",
        ("--summary", "--envelope") => "requires --json",
        ("--list-comments", "--json") => "local only",
        ("--settings", "--dry-run") => "set or remove only",
        ("--settings", "--from") => "required except list",
        ("--send", "--units" | "--names" | "--axis" | "--scale" | "--working-range" | "--zero-based" | "--one-based" | "--unlabeled" | "--no-unlabeled" | "--rename-unlabeled") => "C3D export only",
        ("--verify-takm", "--source") => "single input, excludes --source-dir",
        ("--verify-takm", "--source-dir") => "excludes --source",
        ("--edit-recording", "--if-edit") => "requires --from without --dry-run",
        ("--edit-recording", "--dry-run") => "requires --from",
        ("--numbers", "--skeleton") => "requires --display-com",
        ("--numbers", "--minimum-force") => "requires --combine",
        ("--biomech", "--combine") => "two or more numbers on the floor",
        ("--numbers", "--combine") => "numbers on the floor, also one",
        ("--screenshot" | "--bench", "--combine") => "numbers on the floor, for plates and cop cells of --graph-cells",
        (_, "--graph-y-zoom" | "--graph-lock" | "--graph-fit-range" | "--graph-zoom") => "requires --graph-layout or --graph-cells",
        (_, "--bench-overlay") => "up to two existing files",
        (_, "--bench-play" | "--bench-window") if graph => "used by --bench-paging",
        (_, "--fit") => "selected uses --select when supplied",
        _ => "",
    };
    let writes = output.is_some();
    let replace = output.is_some_and(|p| p.replace);
    let mut option = json!({"name":name,"type":kind,"allowed":domain.split('|').collect::<Vec<_>>(),
           "value_optional":output.is_some_and(|p| p.optional) || matches!(name,"--shot-tabs"|"--discard"),
           "writes_path":writes,"creates":writes,"replaces":replace,"condition":condition,
           "development_only":name=="--bench-prepare-pattern"});
    if writes { option["folder_must_exist"] = json!(name=="--export-c3d-batch"); }
    let required: &[&str] = match (cmd,name) {
        (_, "--graph-enlarge") => &["--graph-cells 1x1:sel"],
        (_, "--shot-marker-menu") => &["--select LKNE"],
        (_, "--graph-y-zoom" | "--graph-lock" | "--graph-fit-range" | "--graph-zoom") => &["--graph-layout channels"],
        (_, "--shot-help-size"|"--shot-help-bottom") => &["--shot-help"],
        (_, "--anatomy-static"|"--anatomy-skeleton") => &["--anatomy"],
        ("--screenshot","--emg-colors") => &["--emg-map MAP"],
        ("--screenshot","--emg-map") => &["--emg-colors"],
        ("--screenshot","--crop-only"|"--scale") => &["--crop 0,0,10,10"],
        ("--send","--dry-run") => &["--save"],
        (_, "--timeout") => &["--wait 1"],
        ("--summary","--envelope") => &["--json"],
        ("--numbers","--skeleton") => &["--display-com"],
        ("--numbers","--minimum-force") => &["--combine 1"],
        ("--list-comments","--recursive") => &["--dir DIR"],
        ("--settings","--dry-run") => &["--from row.json"],
        ("--edit-recording","--dry-run"|"--if-edit") => &["--from rows.json"],
        ("--bench-edit","--set-markers"|"--inject-at") => &["--inject 2"],
        ("--send","--frames"|"--axis"|"--scale"|"--names"|"--units"|"--working-range"|"--zero-based"|"--one-based"|"--unlabeled"|"--no-unlabeled"|"--rename-unlabeled") => &["--export-c3d OUT.c3d FILE"],
        ("--send","--discard") => &["--close"],
        ("--ssh-open","--ssh-comment"|"--ssh-label") => &["--ssh-save"],
        ("--ssh-open","--ssh-milestone-shots") => &["--ssh-timeline time.json"],
        _ => &[],
    };
    if !required.is_empty() { option["requires_example"] = json!(required); }
    compact(option)
}

// Only omit metadata defaults. Preserve literal false values in request examples.
fn compact(mut fields: Value) -> Value {
    fields.as_object_mut().unwrap().retain(|_, v| v.as_bool() != Some(false) && v.as_str() != Some(""));
    fields
}

fn destination(name: &str) -> Option<Value> {
    let (position, replaces, folder) = match name {
        "--dump" | "--dump-fast" => (2,true,false),
        "--list-comments" => (2,tak_core::comment_command::JSON_OUTPUT.replace,false),
        "--dump-device-signal" => (5,true,false),
        "--screenshot" => (1,crate::shot::OUTPUT_PATH.replace,false),
        "--export-c3d" | "--save-c3d" => (1,false,false),
        "--export-c3d-batch" => (1,false,true),
        "--action-log-demo" => (2,false,false),
        "--anatomy-probe" | "--anatomy-window" => (1,true,false),
        _ => return None,
    };
    let mut dest = json!({"position":position,"type":"path","value_optional":name=="--list-comments",
        "writes_path":true,"creates":true,"replaces":replaces,"folder_must_exist":folder});
    if name=="--list-comments" { dest["condition"]=json!("one local file, non-TAKM output instead of --json"); }
    Some(compact(dest))
}

fn effects(name: &str, options: &[Value]) -> Vec<&'static str> {
    let mut effects = vec!["read"];
    if matches!(name,"--send"|"--watch-actions"|"--only"|"--anatomy-window"|"open") {
        effects.push("window");
    }
    let read_only = matches!(name,
        "--help" | "--commands" | "--version" | "--list-windows" | "--list-takes"
        | "--numbers" | "--read-actions"
        | "--bench-load" | "--bench-progress" | "--summary" | "--biomech"
        | "--list-comment-types" | "--list-comments" | "--verify-takm");
    if !read_only || options.iter().any(|o| o["writes_path"] == true) {
        effects.push("write");
    }
    effects
}

#[cfg(test)]
pub(crate) fn list(usage: &str) -> Value {
    query(usage, &["all".into()]).unwrap()
}

fn purpose<'a>(name: &str, action: &'a str) -> &'a str {
    match name {
        "open" => "Open files in the viewer",
        "--only" => "Start an isolated viewer window",
        "--send" => "Inspect or control an open window. Only --list-settings runs offline",
        "--settings" => "Read or change personal settings",
        "--edit" => "Apply marker edits to a new file",
        "--update-takm" => "Update ordinary TAKM files to the compact form",
        "--reconstruct" => "Replace markers with saved compact first points",
        "--summary" => "Summarize takes, markers and devices",
        "--dump" => "Export take data to JSON",
        "--numbers" => "Measure marker gaps and motion",
        "--capture" => "Capture several frames and views",
        "--check" => "Compare takes with numbers and pictures",
        "--screenshot" => "Save a picture of the viewer",
        "--dump-device-signal" => "Export a device channel signal",
        "--biomech" => "Calculate biomechanical measures",
        "--body-numbers" => "Measure body and muscle motion",
        "--edit-recording" => "Inspect or edit a recording",
        "--read-actions" => "Read recorded actions and counts",
        "--bench" => "Measure viewer performance",
        _ => action,
    }
}

fn unknown<'a>(input: &str, names: impl Iterator<Item=&'a str>) -> String {
    // Edit distance to each short ASCII command. Keep one row per comparison.
    let mut scores = Vec::new();
    for command in names {
        let name = command.trim_start_matches("--");
        let mut row: Vec<_> = (0..=name.len()).collect();
        for a in input.trim_start_matches("--").bytes() {
            let mut diagonal = row[0];
            row[0] += 1;
            for (i, b) in name.bytes().enumerate() {
                let cost = (diagonal + usize::from(a != b)).min(1 + row[i].min(row[i+1]));
                diagonal = std::mem::replace(&mut row[i+1], cost);
            }
        }
        scores.push((row[name.len()], command));
    }
    scores.sort();
    let near = scores.into_iter().take(3).map(|(_, n)| n).collect::<Vec<_>>();
    format!("Unknown command {input:?}. Try {}", near.join(", "))
}

fn request_details(name: &str, entry: &mut Value) {
    match name {
        "--summary" => {
            entry["gap_scope"] = json!("Default lists cover template and extra markers. Unlabeled tracks are omitted unless requested by name.");
            entry["gap_exclusions"] = json!("See gaps.excluded_by_kind before top limits. Unknown and unlabeled tracks are omitted unless requested by name.");
            entry["all_gaps"] = json!(tak_core::summary::ALL_GAPS);
        }
        "--settings" => {
            super::settings::describe(entry);
            entry["groups"]["hotkey"]["editable"] = json!("Only editable=true rows accept set and remove.");
            let mut emg = entry["groups"]["emg"]["example"].clone();
            emg["value"] = json!([{"channel":0,"structure_id":"soleus_r"}]);
            let channel = entry["groups"]["channel"]["set"].clone();
            entry["request_examples"] = json!([{"task":"layout","command":"--settings set layout --from row.json",
                "request":{"key":"pair","value":{"name":"pair","rows":1,"cols":2,"chosen":true,"cells":["Combined","Tracks"]}}},
                {"task":"channel","command":"--settings set channel --from row.json","request":channel},
                {"task":"emg","command":"--settings set emg --from row.json","request":emg}]);
            entry["groups"]["layout"]["save"] = json!("Copy result from get start with key graph. Match name to key. Saving pins the shape (chosen=true).");
        }
        "--only" => entry["guide"] = json!(WINDOW_GUIDE),
        "--edit-recording" => {
            entry["retry"] = json!("Wait for recording to end. Read the recording again. Check clips, repeat --dry-run and verify output_ms. Only then replace --dry-run with --if-edit and the preview token.");
            entry["request_examples"] = json!([{"task":"recording",
                "command":"--edit-recording example.takm --recording 1 --from rows.json --dry-run",
                "requires":"Recording 1 with one original clip longer than 400 ms. Cut at 400 ms, double speed of piece 1 before removing piece 0. Indices change after removal.",
                "request":[{"cut":400},{"speed":[1,2]},{"remove":0}]},
                {"task":"extract","command":"--edit-recording example.takm --recording 1 --from rows.json --dry-run",
                "requires":"Recording 1 with one original clip longer than 2400 ms. Takes out 1000 to 2000 ms in one step. {\"restore\":1} brings it back.",
                "request":[{"extract":[1000,2000]}]}]);
        }
        "--action-log-demo" => entry["requires"] = json!("Use a copy with a labeled point present at the demo frame and a second distinct label. For unlabeled data use start and stop recording in an isolated window."),
        "--send" | "--edit" => {
            entry["markers"] = json!({"command":"--dump FILE OUT.json","field":"trajectories[].name, uid_hex, viewer_kind",
                "reference":"Use a unique name or an object with uid (32 hex digits). Live --select also accepts uid:HEX.",
                "unlabeled":"Display names do not create labels. Rename requires a marker set definition. An unlabeled track can be an assign source but cannot be its target. Use an existing label or empty declaration."});
            if name == "--send" {
                entry["picture_retry"] = json!({"after":"Graph preparation failed. Wait for edits to finish, then wait one second. Use a new ID.",
                    "command":"--send PID --id new-picture --picture OUT.png"});
                entry["edit_rows"] = json!("--commands edit");
                return;
            }
            let edit = |task: &str, requires: &str, request: Value| json!({
                "task":task,"requires":requires,"request":request,
                "command":"--edit example.takm --from EDITS.json --out NEW.takm"
            });
            entry["request_examples"] = json!([
                edit("delete","LSHO with samples at 100–102",json!([{"op":"delete","tracks":["LSHO"],"range":[100,102]}])),
                edit("fill","RKNE absent at 100–139 with samples on both sides",json!([
                    {"op":"fill","tracks":["RKNE"],"range":[100,139],"method":"cubic"}])),
                edit("assign","LSHO and STRN labeled at 400–402. Displaces STRN points.",json!([
                    {"op":"assign","source":"LSHO","target":"STRN","range":[400,402]}])),
                edit("rename","Replace uid with the track number of a marker set label. Knee must be free.",json!([
                    {"op":"rename","target":{"uid":"01010101010101010101010101010101"},"name":"Knee"}])),
                edit("merge","STRN above LSHO, both labeled at 420–422. Upper track keeps overlaps.",json!([
                    {"op":"merge","tracks":["LSHO","STRN"],"direction":"up","range":[420,422]}])),
                edit("smooth","LSHO with continuous moving samples at 300–340, 100 Hz",json!([
                    {"op":"smooth","tracks":["LSHO"],"range":[300,340]}]))
            ]);
        }
        _ => {}
    }
}

pub(crate) fn query(usage: &str, args: &[String]) -> Result<Value, String> {
    let rows: Vec<_> = TABLE.lines().skip(1).map(cells).collect();
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for line in usage.lines() {
        if let Some(name) = primary(line) {
            groups.entry(name).or_default().push(line.split_once("tak_viewer ").unwrap().1);
        }
    }
    groups.insert("open", vec!["[file.tak|file.takm|file.c3d …]"]);
    let all = args == ["all"];
    let index = args.is_empty();
    let mut selected = Vec::new();
    if all || index {
        selected.extend(groups.keys().copied());
    } else {
        for arg in args {
            if arg == "all" { return Err("Use tak_viewer --commands all on its own".into()); }
            let bare = arg.strip_prefix("--").unwrap_or(arg);
            let Some(name) = groups.keys().copied().find(|n| n.trim_start_matches("--") == bare) else {
                return Err(unknown(arg, groups.keys().copied()));
            };
            selected.push(name);
        }
    }
    let mut commands = vec![];
    let mut by_name = BTreeMap::new();
    for (&name, syntax) in &groups {
        let mut names: BTreeSet<_> = syntax.iter().flat_map(|s| flags(s)).collect();
        let mut extra = |s: &'static str| names.extend(s.split_whitespace());
        match name {
            "--only" => extra("--overlay"),
            "--send" => extra("--start-recording --stop-recording --restore-recording"),
            "--capture" => extra("--frames --views --view --size --trail --select --fit --ui --no-names --out --no-sheet --headless --com --joint-bars --joint-bar-scale"),
            "--check" => extra("--roles --frames --views --select --top --no-pictures --size --fit --trail --no-names --no-sheet --ui"),
            "--bench-pan" | "--bench-value-zoom" | "--bench-time-zoom" | "--bench-paging" =>
                super::headless::graph_gesture::OPTIONS.iter().for_each(|flag| extra(flag)),
            "--bench" => extra("--static --com --com-auto-dir --graph-layout --graph-zoom --graph-cells --combine --graph-list --graph-enlarge --graph-open --bench-c3d-export"),
            "--screenshot" => extra("--frame --plate --overlay --pick-comment --static --select --comments --range --size --scale --headless --com --com-auto-dir --graph-layout --graph-zoom --graph-cells --combine --graph-list --graph-enlarge --graph-open"),
            "--ssh-open" => extra("--ssh-timeline --ssh-milestone-shots --ssh-cancel-after-ms --ssh-stall-cancel-after-ms --ssh-dump --ssh-markers-only --ssh-comment --ssh-label --ssh-save"),
            _ => {}
        }
        if matches!(name,"--export-c3d"|"--export-c3d-batch"|"--send") {
            extra("--frames --working-range --names --units --axis --scale --zero-based --one-based --unlabeled --no-unlabeled --rename-unlabeled");
        }
        if matches!(name,"--edit"|"--add-comments"|"--edit-comments"|"--delete-comments"|"--list-comments"|"--to-takm") {
            extra("--ssh-open --ssh-path --ssh-platform --ssh-python");
            if name!="--list-comments" { extra("--ssh-save"); }
        }
        if matches!(name,"--screenshot"|"--bench") {
            extra("--device-bypass --device-cells --device-chain --device-drag --device-fill --device-grid --device-list --device-open --device-pane-size --channel-names");
        }
        if matches!(name, "--screenshot" | "--capture") {
            extra("--plates --plate-light --force-arrow --plate-numbers --arrow-size --minimum-force");
        }
        if name=="--screenshot" {
            extra("--plate-settings");
            extra("--anatomy --anatomy-about --anatomy-expand --anatomy-hide --anatomy-joint --anatomy-layers
                --anatomy-panel --anatomy-pick --anatomy-search --anatomy-skeleton --anatomy-static --anatomy-stretch
                --anatomy-view-menu --anatomy-xray --context-menu --crop --crop-only --crop-panel --drop-preview
                --edit-bottom --edit-comment --edit-pattern --edit-split --edit-tools --emg-colors --emg-map
                --graph-fit-range --graph-lock --graph-y-zoom --hide --hover --joint-bars --joint-bar-scale --labeling-link --menu-capture
                --progress-menu --regions --reverse-playing --scene-follow --scene-view --select-visible --settings-file
                --shot-c3d-export --shot-c3d-sample --shot-comment-types --shot-help --shot-help-bottom --shot-help-size
                --shot-label --shot-marker-menu --shot-marker-order --shot-overlay-picks --shot-tabs --shot-update
                --ssh-demo --type-strip --working-range");
        }
        names.remove(name);
        if name == "--bench" { names.insert("--bench-prepare-pattern"); }
        by_name.insert(name,names);
    }
    for &name in &selected {
        let syntax = &groups[name];
        let related: Vec<_> = rows.iter().filter(|r| if name == "open" { r[0]=="B01" || r[0]=="B14" }
            else { primary(&r[2]) == Some(name) }).collect();
        let options: Vec<_> = by_name[name].iter().map(|f| option(name,f)).collect();
        if index {
            let action = related.first().map_or("", |r| r[1].as_str());
            commands.push(compact(json!({"name":name,"purpose":purpose(name,action),
                "effects":effects(name,&options),"needs_window":name=="--send",
                "details":format!("tak_viewer --commands {name}")})));
            continue;
        }
        let example = match name {
            "open" => "tak_viewer example.takm",
            "--send" => "tak_viewer --send 1234 --state",
            "--only" => "tak_viewer --only --span 100-200 example.takm",
            "--settings" => "tak_viewer --settings list order",
            "--to-takm" => "tak_viewer --to-takm example.c3d --out-dir output --verify",
            "--screenshot" => "tak_viewer --headless --screenshot shot.png example.takm",
            "--anatomy-probe" => "tak_viewer --headless --anatomy-probe probe",
            _ => related.first().map_or("", |r| r[2].as_str()),
        };
        let example = example.split_whitespace().map(|s| match s {
            "FILE" => "example.takm", "FILE2" => "second.takm", "FRAMES" => "300",
            "FOLDER" => "/tak_viewer_agent_test_example", "STATIC" => "static.takm", "DEVICE" | "CHANNEL" => "0", "IDS" => "external_oblique", "NAME" => "LKNE", "DIR" => "output", other => other,
        }).collect::<Vec<_>>().join(" ");
        let fields = OUTPUTS.lines().filter(|l| l.starts_with("| ")).map(|l|
            l.trim_matches('|').split('|').map(str::trim).collect::<Vec<_>>())
            .find(|cols| cols.len() == 4 && flags(cols[0]).filter(|f| *f!="--headless")
                .any(|f| f==name) && (!cols[0].contains("--send PID") || name=="--send"))
            .unwrap_or_else(|| vec!["","Desktop window","—","0 closed, 1 failure, 2 arguments"]);
        let systems = ["Linux","macOS","Windows"];
        let limits = match name {
            "--check-update" | "--install-update" => "source checks may update Git metadata via fetch",
            "--anatomy-probe" => "motion requires macOS",
            "--send" => "changes require --only. Poll --lookup ID while pending, then --state until not busy",
            _ => "",
        };
        let aliases: &[&str] = match name {
            "--help" => &["-h"], "--version" => &["-V"], _ => &[],
        };
        let codes: &[u8] = match name {
            "--help" | "--version" => &[0],
            "--watch-actions" | "--commands" => &[0,2],
            "--dump-device-signal" | "--anatomy-probe" => &[0,1],
            _ => &[0,1,2],
        };
        commands.push(json!({"name":name,"syntax":syntax,"options":options,"systems":systems,
            "aliases":aliases,"codes":codes,
            "limits":limits,
            "effects":effects(name,&options),"output":{"shape":fields[1],"schema":fields[2]},
            "exit_codes":fields[3],"example":example,"rows":related.iter().map(|r| &r[0]).collect::<Vec<_>>()}));
        let entry = commands.last_mut().unwrap();
        if let Some(path) = destination(name) { entry["destination"] = path; }
        request_details(name, entry);
    }
    let mut result = json!({"producer":tak_core::cli_json::PRODUCER,"schema":1,"commands":commands,
        "defaults":"Missing boolean means no. Missing condition means no extra requirement."});
    if !index && (selected.contains(&"--edit") || selected.contains(&"--send")) {
        result["edit_example"] = json!([{"op":"delete","tracks":["LKNE"],"range":[4,6]}]);
    }
    if !index && selected.contains(&"--send") {
        result["controls"] = json!(crate::app::layout::control_catalog());
    }
    if all { result["help"] = json!(usage); }
    Ok(result)
}
