use super::commands::parse_example;
use serde_json::Value;

fn samples(flag: &str, opt: &Value) -> Vec<String> {
    let mut out = vec![];
    for item in opt["allowed"].as_array().unwrap() {
        let s = item.as_str().unwrap();
        if let Some((lo,hi)) = s.split_once("..=") {
            if let Some(min) = lo.strip_prefix("WxH, each ") {
                out.extend([min,hi].map(|n| format!("{n}x{n}")));
            } else {
                out.extend([lo.to_owned(),hi.to_owned()]);
            }
            continue;
        }
        let v = match (flag,s) {
            (_,_) if opt["type"]=="boolean" => "",
            (_,_) if opt["type"]=="enum" => s,
            (_, "START:END (number, take or working)") => {
                out.extend(["1:2","1:take","1:working","take:2","take:take","take:working",
                    "working:90","working:take","working:working"].map(str::to_owned));
                continue;
            }
            (_, "WxH") => { out.extend(["400x300","8000x8000"].map(str::to_owned)); continue; }
            (_, "WIDTHxHEIGHT[@SCALE]") => "800x600@1",
            (_, "N[:POINTS]") => {out.extend(["0","30"].map(str::to_owned)); "2:10"},
            (_, "ROW[,ROW]") => "1,2",
            (_, "workspace:ROW") => "workspace:1",
            (_, "editors:ROW") => "editors:1",
            (_, "ssh:ROW") => "ssh:1",
            (_, "ID:markers") => "1:markers",
            (_, "ID:frames") => "1:frames",
            (_, "ID:comment") => "1:comment",
            (_, "ID:type") => "1:type",
            (_, "A:B[:STEP]") => {out.push("1:2".into()); "1:2:1"},
            (_, "even:N") => "even:2", (_, "auto:N") => "auto:2",
            (_, "A:B"|"START:END") => "1:2",
            (_, "INDEX") => "0", (_, "UID") => "1",
            (_, "id:ID") => "id:1", (_, "uid:HEX") => "uid:1", (_, "name:TEXT") => "name:LKNE",
            (_, "AXES") => "+X,-Z,+Y",
            (_, "positive"|"N"|"ID") => "1",
            (_, "0..1000") => { out.extend(["0".into(), "1000".into()]); "0.25" },
            (_, "NUMBER>=0") => { out.push("0".into()); "0.25" },
            (_, "FIRST LAST") => "1 2",
            (_, "role per file") => "raw,copy",
            (_, "x,y,w,h") => "0,0,10,10",
            (_, "x,y FILE...") => "1,2 FILE2",
            (_, "ID[,ID...]") => "cop",
            (_, "A,B") if flag=="--frames" => "1,2",
            (_, "ROLE=NAME[,ROLE=NAME...]") => "ROLE=NAME",
            (_, "NAME=SEGMENT") => "LKNE=left_thigh",
            ("--picture"|"--picture-view", "OUT.png") => "fresh.png",
            ("--bench-screenshot", "path") => "out.png",
            ("--bench-overlay", "FILE") => "FILE2",
            (_, "NAME=VALUE (see controls)") => "speed=2",
            (_, "NAME[,NAME...]") => "LKNE",
            (_, "[PREFIX:]NAME[,NAME...]") => "menu:LKNE",
            (_, "OLD NEW") => "old.takm new.takm",
            (_, "COMMAND") => "python3",
            (_, "NAMES") => "0:0=New",
            (_, "DEVICE=CHAIN") => "0=raw",
            (_, "DEVICE:CELL") => "0:0",
            (_, "CELLS") => "empty",
            (_, "ROWSxCOLS:CELL,…") => "1x1:sel",
            (_, "PLATE,PLATE") => "1,2",
            (_, "ID1,ID2") => "IDS",
            (_, "REFERENCE,MOVING") => "pelvis,femur",
            (_, "SOURCE=TARGET") => "A=B",
            (_, "TOKEN") => "abc",
            (_, "path") => "FILE2",
            _ => s,
        };
        out.push(v.to_owned());
    }
    if opt["value_optional"]==true { out.push(String::new()); }
    out
}

fn call(cmd:&str, flag:&str, v:&str, example:&str) -> String {
    let arg = format!("{flag} {v}");
    let base = match cmd {
        "--add-comments"|"--edit-comments"|"--delete-comments" if flag=="--envelope" =>
            return format!("tak_viewer {cmd} --from ROWS.json {arg}"),
        "--summary" => "--summary FILE",
        "--biomech" => "--biomech FILE",
        "--list-windows" => "--list-windows",
        "--read-actions" => "--read-actions LOG",
        "--comment-types" => "--comment-types --from types.json",
        "--check-update" => "--check-update",
        "--install-update" => "--install-update --dry-run",
        "--bench-paging" => "--bench-paging 8 FILE",
        "--bench-edit" if matches!(flag,"--most-gaps"|"--set-markers") => "--bench-edit pattern FILE",
        "--bench-edit" => "--bench-edit pattern FILE --markers LKNE",
        "--only" if flag=="--from" => "--only",
        "--only" if flag=="--name" => "--only --span all --tab",
        "--only" if flag=="--tab" => "--only --span all",
        "--only" if flag=="--span" => "--only FILE",
        "--send" => "--send 1",
        "--list-comments" if matches!(flag,"--dir"|"--recursive") => "--list-comments",
        "--settings" => "--settings remove order",
        "--export-c3d" => "--headless --export-c3d OUT.c3d FILE",
        "--export-c3d-batch" => "--headless --export-c3d-batch DIR FILE",
        "--capture" => "--headless --capture FILE",
        "--screenshot" if flag.starts_with("--shot-help") => "--headless --screenshot out.png",
        "--anatomy-probe" if flag!="--headless" => return format!("tak_viewer --headless --anatomy-probe probe motion FILE FILE2 1:2 {flag}={v}"),
        _ => example.strip_prefix("tak_viewer ").unwrap(),
    };
    if flag.starts_with("--ssh-") && !cmd.starts_with("--ssh-") && cmd!="--screenshot" {
        let rows = match cmd {
            "--edit" => "--from EDITS.json",
            "--list-comments"|"--to-takm" => "",
            _ => "--from ROWS.json",
        };
        let mut line = format!("tak_viewer {cmd} --ssh-open lab --ssh-path FILE {rows}");
        if !matches!(flag,"--ssh-open"|"--ssh-path") { line.push_str(&format!(" {arg}")); }
        return line;
    }
    if base.split_whitespace().any(|s|s==flag) {
        if flag=="--ssh-platform" {
            let folder = if v=="windows" { r"X:\tak_viewer_agent_test_example" } else { "/tak_viewer_agent_test_example" };
            return format!("tak_viewer {}",base.replace("--ssh-platform linux",&arg)
                .replace("/tak_viewer_agent_test_example",folder));
        }
        return format!("tak_viewer {base}");
    }
    let arg = match (cmd,flag) {
        ("--send","--from") => "--from REQUESTS.json",
        ("--send","--edit") => "--edit EDITS.json",
        ("--send","--save-as") => "--save-as new.takm",
        ("--send","--export-c3d") => "--export-c3d OUT.c3d FILE",
        ("--send","--export-c3d-batch") => "--export-c3d-batch DIR FILE",
        ("--only","--from") => "--from TABS.json",
        ("--only","--tab") => "--tab FILE",
        ("--only","--name") => "--name test FILE",
        ("--list-comments","--dir") => "--dir DIR",
        (_,"--crop-panel") => "--crop-panel COMMENTS",
        (_,"--graph-enlarge") => "--graph-enlarge 0",
        (_,"--source-dir") => "--source-dir DIR",
        (_,"--source") => "--source source.tak",
        _ => &arg,
    };
    format!("tak_viewer {base} {arg}")
}

#[test]
fn generated_calls() {
    if std::env::var_os("VIEWER_CATALOGUE_CHILD").is_none() {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["generated_calls","--nocapture"]).env("VIEWER_CATALOGUE_CHILD","1").output().unwrap();
        assert!(run.status.success(), "{run:?}");
        return;
    }
    let start = std::time::Instant::now();
    let list = super::super::catalogue::list(&crate::usage());
    let mut count = 0;
    let mut errors = vec![];
    let mut check = |line:&str, ok:bool| {
        count+=1;
        let result = parse_example(line);
        if result.is_ok()!=ok { errors.push(format!("expected {ok}: {line} => {result:?}")); }
    };
    for entry in list["commands"].as_array().unwrap() {
        let cmd = entry["name"].as_str().unwrap();
        let example = entry["example"].as_str().unwrap();
        check(example,true);
        for pointer in ["/all_gaps/command", "/picture_retry/command", "/groups/channel/source"] {
            if let Some(command) = entry.pointer(pointer).and_then(Value::as_str) {
                check(&format!("tak_viewer {command}"), true);
            }
        }
        if let Some(rows) = entry["request_examples"].as_array() {
            for row in rows { check(&format!("tak_viewer {}", row["command"].as_str().unwrap()), true); }
        }
        for opt in entry["options"].as_array().unwrap() {
            let flag = opt["name"].as_str().unwrap();
            let values = samples(flag,opt);
            assert!(!values.is_empty(),"{cmd} {flag}");
            for value in values {
                let v = value.as_str();
                let mut line = call(cmd,flag,v,example);
                let mut required = vec![];
                if let Some(req) = opt["requires_example"].as_array() {
                    for part in req { required.push(part.as_str().unwrap()); }
                }
                if flag=="--frames" && v.contains("working") && opt["condition"].as_str().unwrap().contains("--working-range") {
                    required.push("--working-range 10-90");
                }
                if cmd=="--summary" && flag=="--frames" && !v.contains(':') && opt["condition"].as_str().unwrap().contains("--xyz") {
                    required.push("--xyz LKNE");
                }
                for part in &required {
                    if cmd=="--send" || flag=="--timeout" || cmd=="--settings" {
                        line = line.replacen(flag,&format!("{part} {flag}"),1);
                    } else { line.push(' '); line.push_str(part); }
                }
                check(&line,true);
                match (cmd,flag) {
                    ("--ssh-test-progress","--ssh-platform") => {
                        check(&line.replace(&format!("--ssh-platform {v}"),""),false);
                        check(&line.replace("--ssh-python python3",""),false);
                        check(&line.replace("tak_viewer_agent_test_example","other"),false);
                    }
                    ("--screenshot","--shot-marker-menu"|"--shot-tabs"|"--shot-help"|"--shot-help-size"|"--shot-help-bottom") =>
                        check(&line.replace("--headless ",""),false),
                    ("--bench-edit","--prepared"|"--support-reference"|"--successive"|"--set-markers") =>
                        check(&line.replace(" pattern "," cubic "),false),
                    ("--bench-edit","--inject-at") =>
                        check(&line.replace("--markers LKNE","--most-gaps 1"),false),
                    ("--settings","--dry-run") => check(&line.replace("remove order","get order"),false),
                    ("--only","--name") => check(&line.replace("--tab ",""),false),
                    ("--only","--span") => {
                        check("tak_viewer --only FILE",false);
                        check("tak_viewer --only --span 20-10 FILE",false);
                    }
                    ("--add-comments"|"--edit-comments"|"--delete-comments","--envelope") =>
                        check(&line.replace("--from","FILE --from"),false),
                    ("--edit-recording","--if-edit") => check(&format!("{line} --dry-run"),false),
                    ("--verify-takm","--source") => {
                        check(&format!("{line} --source-dir DIR"),false);
                        check(&line.replace("example.takm","FILE FILE2"),false);
                    }
                    ("--summary","--xyz") => {
                        check(&format!("{line} --frames 1:500"),true);
                        check(&format!("{line} --frames 1:501"),false);
                        check(&line.replace("A,B","A,B,C,D,E,F,G,H"),true);
                        check(&line.replace("A,B","A,B,C,D,E,F,G,H,I"),false);
                        check(&line.replace("FILE","FILE FILE2"),false);
                    }
                    (_, "--bench-overlay") => {
                        check(&format!("{line} --bench-overlay FILE3"),true);
                        check(&format!("{line} --bench-overlay FILE3 --bench-overlay FILE4"),false);
                        check(&line.replace("FILE2","missing.takm"),false);
                    }
                    (_, "--graph-enlarge") => check(&line.replace("--graph-enlarge 0","--graph-enlarge 1"),false),
                    (_, "--device-grid") => check(&line.replace(v,"2x1"),false),
                    (_, "--ssh-open"|"--ssh-path"|"--ssh-platform"|"--ssh-python"|"--ssh-save") if !cmd.starts_with("--ssh-") => {
                        if flag!="--ssh-path" { check(&line.replace("--ssh-path FILE",""),false); }
                        if flag!="--ssh-open" { check(&line.replace("--ssh-open lab",""),false); }
                    }
                    _ => {}
                }
                for part in required {
                    let missing = line.replace(&format!(" {part} "), " ");
                    let missing = missing.strip_suffix(&format!(" {part}")).unwrap_or(&missing);
                    assert_ne!(missing,line);
                    check(missing,false);
                }
            }
        }
    }
    let entries = list["commands"].as_array().unwrap();
    let options: usize = entries.iter().map(|e|e["options"].as_array().unwrap().len()).sum();
    eprintln!("catalogue commands={} options={options} calls={count} elapsed={:?} bytes={}",entries.len(),start.elapsed(),list.to_string().len()+1);
    assert!(errors.is_empty(),"{}",errors.join("\n"));
    assert!(start.elapsed().as_secs()<30);
}
