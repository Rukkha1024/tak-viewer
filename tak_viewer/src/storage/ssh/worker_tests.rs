//! The worker of a connected host with the real server helper on this computer. No SSH, no network.
use super::*;
use crate::platform::work_queue::TestWatchdog;
use std::path::Path;
use tak_core::edit::EditDocument;
use tak_core::test_support::TempDir;

/// A connected host. `setup` is Python that the helper runs before it answers.
fn local_host(setup: &str, folder: &Path) -> SshManager {
    let ctx = egui::Context::default();
    let mut manager = SshManager::new(&ctx, HashMap::new());
    let id = manager.id();
    let mut host = Host::new("lab".into());
    let (tx, commands) = mpsc::channel();
    let cancel = CancelToken::default();
    host.state = HostState::Connecting;
    host.worker = Some(WorkerHandle { tx, operations: HashMap::from([(id, Operation { cancel: cancel.clone(), kind: OperationKind::Connect })]) });
    manager.hosts.push(host);
    let out = Outgoing { alias: "lab".into(), generation: 0, events: manager.tx.clone(), ctx };
    let (session, folder) = (RemoteSession::local_for_test(setup), folder.to_str().unwrap().to_owned());
    std::thread::spawn(move || serve_host(session, &out, folder, id, cancel, commands));
    until(&mut manager, |manager, _| manager.is_connected("lab") && !manager.is_busy());
    manager
}

/// What the window hears until `done`.
fn until(manager: &mut SshManager, done: impl Fn(&SshManager, &[SshEvent]) -> bool) -> Vec<SshEvent> {
    let watchdog = TestWatchdog::new();
    let mut heard = Vec::new();
    loop {
        heard.extend(manager.drain_events());
        if done(manager, &heard) { return heard; }
        watchdog.pause(|| format!("host is {:?}, note {:?}", manager.hosts[0].state, manager.hosts[0].note));
    }
}

fn at(path: &Path) -> RemoteLocation { RemoteLocation { host: "lab".into(), path: path.to_str().unwrap().into() } }

/// Open a file and wait for its markers, or for the reason why not.
fn open(manager: &mut SshManager, path: &Path) -> Result<Arc<ViewData>, (SshErrorKind, String)> {
    let wanted = manager.open_at(at(path), None).unwrap();
    let ends = |event: &SshEvent| match event {
        SshEvent::ExactMarkers { request_id, .. } | SshEvent::Error { request_id: Some(request_id), .. } => *request_id == wanted,
        SshEvent::Markers { request_id, data, .. } => *request_id == wanted && !data.is_preview(),
        _ => false,
    };
    let last = until(manager, |_, heard| heard.iter().any(ends)).into_iter().find(ends);
    match last.unwrap() {
        SshEvent::ExactMarkers { data, .. } | SshEvent::Markers { data, .. } => Ok(data),
        SshEvent::Error { kind, message, .. } => Err((kind, message)),
        _ => unreachable!(),
    }
}

/// The idle check of a worker comes every 250 ms.
fn still_connected(manager: &mut SshManager) {
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert!(manager.drain_events().is_empty(), "{:?}", manager.hosts[0].note);
    assert_eq!(manager.hosts[0].state, HostState::Connected);
}

/// `<dir>/<name>`: a synthetic recording without devices, layout 1 as `.takm`.
fn recording(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let take = tak_core::sample_tak::sample_tak_for_label_assignments();
    if name.ends_with(".tak") { std::fs::write(&path, take).unwrap(); }
    else { tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(), &take, "synthetic.tak", "").unwrap(); }
    path
}

#[test]
fn a_damaged_server_file_is_refused_alone_and_the_other_files_stay_connected() {
    let dir = TempDir::new("ssh_damaged_file");
    let good = recording(&dir, "good.tak");
    // Layout 2: the server sends its parts unread, the damage shows on this computer.
    let packed = tak_core::takm::convert(&good, None).unwrap().out;
    let mut bytes = std::fs::read(&packed).unwrap();
    let file = std::fs::File::open(&packed).unwrap();
    let part = tak_core::takm::v2::Archive::open(&file, bytes.len() as u64).unwrap().member("exact.pco.parts").unwrap();
    let place = bytes.windows(part.len()).position(|bytes| bytes == part).unwrap();
    bytes[place + part.len() / 2] ^= 0xff;
    let (cut, damaged) = (dir.join("cut.tak"), dir.join("damaged.takm"));
    std::fs::write(&damaged, bytes).unwrap();
    std::fs::write(&cut, &std::fs::read(&good).unwrap()[..2_000]).unwrap();
    // A name with SSH in it says nothing about the connection.
    let ssh = dir.join("SSH_transport");
    std::fs::create_dir(&ssh).unwrap();
    let gone = ssh.join("EOF.tak");

    let mut manager = local_host("", &dir);
    open(&mut manager, &good).unwrap();
    let unreadable = "원격 파일을 읽을 수 없어요. TAK · TAKM 파일인지 확인해 주세요.";
    let missing = "서버의 파일이나 폴더를 읽을 수 없어요. 경로와 읽기 권한을 확인해 주세요.";
    for (path, words) in [(&cut, unreadable), (&damaged, unreadable), (&gone, missing)] {
        assert_eq!(open(&mut manager, path).map(drop), Err((SshErrorKind::Failed, words.into())), "{}", path.display());
        still_connected(&mut manager);
        open(&mut manager, &good).unwrap();
    }
}

/// After the first save the helper cannot open the file once, with this line of Python.
fn no_reading_after_a_save(line: &str) -> String {
    format!("answer = Server.dispatch
def once(self, request, send_first=None):
    if request.get('op') == 'open' and getattr(self, 'saves', 0) == 1:
        self.saves += 1
        {line}
    result = answer(self, request, send_first)
    if request.get('op') in ('takm_append', 'takm_save_patch'):
        self.saves = getattr(self, 'saves', 0) + 1
    return result
Server.dispatch = once")
}

fn comment(id: u64) -> comments::Event {
    let comment = comments::Comment { id, markers: vec!["A".into()], start: 0, end: 1,
        comment_type: String::new(), type_meaning: None, text: "look".into() };
    comments::Event::of(comments::Kind::Add, &comment, String::new(), "a.takm|1".into())
}

#[test]
fn a_save_that_does_not_come_back_is_told_as_saved_and_can_be_sent_again() {
    for (line, lost) in [("raise OSError(13, 'Permission denied', request['path'])", false),
        ("raise Failure('source_changed', 'Source changed since open')", true), ("os._exit(1)", true)] {
        let dir = TempDir::new("ssh_save_unread");
        let path = recording(&dir, "a.takm");
        let mut manager = local_host(&no_reading_after_a_save(line), &dir);
        let data = open(&mut manager, &path).unwrap();
        // One marker moved and one Comment.
        let document = &manager.documents[&at(&path)];
        let mut edited = EditDocument::unloaded(path.clone());
        let (input, _) = document.streams.prepare(&path, document.file_size).unwrap();
        edited.install_prepared(edited.revision(), input).unwrap();
        let before = edited.snapshot();
        let patch = tak_core::edit::delete::delete_samples(&before, &tak_core::edit::delete::DeleteRequest {
            selection: tak_core::edit::EditSelection { selected: [before.track_order()[0]].into(), ..Default::default() },
            range: None, current_frame: 0,
        }).unwrap().patch.unwrap();
        edited.apply(&patch, true).unwrap();
        let (edited, events) = (edited.snapshot(), vec![comment(1)]);
        let save = |manager: &mut SshManager| manager.write(at(&path), Some(edited.clone()), events.clone(), data.clone()).unwrap()
            .recv_timeout(std::time::Duration::from_secs(60)).unwrap();

        let failure = save(&mut manager).err().expect("the file did not come back");
        assert!(matches!(failure, WriteFailure::NotShown(_)), "{line}: {failure:?}");
        let written = std::fs::read(&path).unwrap();
        assert_eq!(tak_core::takm::read_comments(&path).unwrap().comments().len(), 1, "{line}: it is on the server");
        if lost {
            until(&mut manager, |manager, _| manager.hosts[0].state == HostState::Lost);
            let documents = std::mem::take(&mut manager.documents);
            manager = local_host("", &dir);
            manager.documents = documents;
        }
        let shown = save(&mut manager).unwrap_or_else(|failure| panic!("{line}: {failure:?}"));
        assert_eq!(std::fs::read(&path).unwrap(), written, "{line}: sent again, nothing new to write");
        assert_eq!(shown.comments.len(), 1);
        let samples = |view: &ViewData| view.markers.iter().map(|marker| marker.n_samples).sum::<usize>();
        assert_eq!(samples(&shown.view) + 1, samples(&data));
    }
}

/// A `.takm` of the same name is never written over. If it cannot be read either, nothing was saved.
#[test]
fn a_taken_name_that_cannot_be_read_is_not_told_as_saved() {
    let dir = TempDir::new("ssh_save_taken");
    let (path, taken) = (recording(&dir, "a.tak"), recording(&dir, "a.takm"));
    let before = std::fs::read(&taken).unwrap();
    let mut manager = local_host(&no_reading_after_a_save("raise OSError(13, 'Permission denied', request['path'])"), &dir);
    let data = open(&mut manager, &path).unwrap();
    let answer = manager.write(at(&path), None, vec![comment(1)], data).unwrap();
    let failure = answer.recv_timeout(std::time::Duration::from_secs(60)).unwrap().err().unwrap();
    let WriteFailure::NotSaved { words, .. } = failure else { panic!("{failure:?}") };
    assert_eq!(words, "같은 이름의 .takm이 이미 있고, 그 파일을 읽지 못했어요.");
    assert!(std::fs::read(&taken).unwrap() == before);
}

#[test]
fn a_refused_conversion_uses_the_server_save_words() {
    let dir = TempDir::new("ssh_convert_refused");
    let path = recording(&dir, "a.tak");
    for code in ["io_error", "codec_unavailable", "source_changed", "verification_failed", "invalid_request", "busy"] {
        let detail = if code == "busy" { "English server detail /한글" } else { "English server detail" };
        let mut manager = local_host(&format!("answer = Server.dispatch
def refuse(self, request, send_first=None):
    if request.get('op') == 'takm_convert':
        raise Failure('{code}', '{detail}')
    return answer(self, request, send_first)
Server.dispatch = refuse"), &dir);
        let answer = manager.convert(at(&path)).unwrap();
        let message = answer.recv_timeout(std::time::Duration::from_secs(60)).unwrap().err().unwrap();
        if matches!(code, "invalid_request" | "busy") {
            assert_eq!(message, "서버에서 저장을 마치지 못했어요.");
        } else {
            assert_eq!(message, write_refusal(&format!("{code}: {detail}"), &CancelToken::default(), true));
        }
        assert!(!message.contains("English server detail"));
        assert!(!dir.join("a.takm").exists());
    }
    let local = "저장할 위치를 정해 주세요.";
    assert_eq!(write_refusal(local, &CancelToken::default(), true), local);
}

#[test]
fn a_save_that_was_refused_gives_its_reason_in_plain_words() {
    let dir = TempDir::new("ssh_save_refused");
    let path = recording(&dir, "a.takm");
    let whole = std::fs::read(&path).unwrap();
    let refuse = |line: &str| {
        let mut manager = local_host(&format!("answer = Server.dispatch
def refuse(self, request, send_first=None):
    if request.get('op') == 'takm_append':
        {line}
    return answer(self, request, send_first)
Server.dispatch = refuse"), &dir);
        let data = open(&mut manager, &path).unwrap();
        let answer = manager.write(at(&path), None, vec![comment(1)], data).unwrap();
        let failure = answer.recv_timeout(std::time::Duration::from_secs(60)).unwrap().err().unwrap();
        let WriteFailure::NotSaved { words, .. } = failure else { panic!("{line}: {failure:?}") };
        words
    };
    for (line, words) in [
        ("raise OSError(13, 'Permission denied', '/data/SSH/a.takm')", "서버의 파일이나 폴더에 쓸 수 없어요. 쓰기 권한과 남은 공간을 확인해 주세요."),
        ("raise Failure('source_changed', 'Source changed since open')", "파일을 연 뒤 서버의 원본이 바뀌었어요. 다시 열어 주세요."),
        ("raise Failure('codec_unavailable', 'TAKM v2 server writes need Python zstandard')", "서버에 TAKM 압축 패키지가 없어요."),
        ("raise Failure('comment_conflict', 'Comment number is already in use')", "서버 파일의 Comment가 화면과 달라요. 다시 열어 주세요."),
        ("raise Failure('payload_too_large', 'Selected payload exceeds max_bytes')", "저장할 내용이 너무 커요."),
        ("raise Failure('verification_failed', 'Written TAKM seal does not match')", "서버에 쓴 내용이 보낸 것과 달라요. 서버의 파일을 확인해 주세요."),
        ("raise Failure('invalid_request', 'Invalid patch lengths')", "서버에서 저장을 마치지 못했어요. (invalid_request: Invalid patch lengths)"),
        ("os._exit(1)", LOST_NOTE),
    ] {
        assert_eq!(refuse(line), words, "{line}");
        assert!(std::fs::read(&path).unwrap() == whole, "{line}: the file is as it was");
    }
}

/// The same refusal, whether the file is on the server or on this computer.
#[test]
fn a_server_edit_is_refused_in_the_words_of_a_local_edit() {
    let dir = TempDir::new("ssh_edit_words");
    let path = recording(&dir, "a.takm");
    let mut manager = local_host("", &dir);
    let data = open(&mut manager, &path).unwrap();
    let nothing = EditDocument::unloaded(path.clone()).snapshot();
    let answer = manager.write(at(&path), Some(nothing), Vec::new(), data).unwrap();
    let failure = answer.recv_timeout(std::time::Duration::from_secs(60)).unwrap().err().unwrap();
    let WriteFailure::NotSaved { words, .. } = failure else { panic!("{failure:?}") };
    assert_eq!(words, "파일을 먼저 열어 주세요.");
}
