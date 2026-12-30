#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::io::Write;
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Fixture(std::path::PathBuf, crate::test_support::TempDir);
    impl Fixture {
        fn new(takm: bool) -> Self {
            let directory = if let Some(parent) = std::env::var_os("TAK_SSH_TEST_DIR") {
                let parent = std::path::PathBuf::from(parent);
                std::fs::create_dir_all(&parent).unwrap();
                crate::test_support::TempDir::new_in(&parent, "tak_ssh")
            } else {
                crate::test_support::TempDir::new("tak_ssh")
            };
            let p = directory.join(format!(
                "ssh_한글_{}_{}.{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
                if takm { "takm" } else { "tak" }
            ));
            let data = crate::sample_tak::sample_tak_with_devices();
            if takm {
                let mut out = Vec::new();
                crate::takm::write(&mut out, &data, "sample.tak", "test").unwrap();
                std::fs::write(&p, out).unwrap();
            } else {
                std::fs::write(&p, data).unwrap();
            }
            Self(p, directory)
        }
    }
    fn session() -> RemoteSession {
        let config = RemoteConfig::default();
        RemoteSession {
            host: "test".into(),
            python_command: "python3".into(),
            progressive: false,
            first_pose: false,
            motion_codecs: false,
            archive_writes: false,
            archive_ranges: 3,
            read_observer: None,
            transport: Box::new(
                transport::Transport::local_python(
                    test_python(),
                    HELPER,
                    Duration::from_secs(10),
                    config.maximum_payload_bytes,
                )
                .unwrap(),
            ),
            config,
        }
    }

    #[test]
    fn server_plan_supplies_dot_stem_destination_and_imported_comments() {
        let fixture = Fixture::new(false);
        let name = fixture.1.join("..tak");
        std::fs::copy(&fixture.0, &name).unwrap();
        let csv = fixture.1.join("..tak.comments.csv");
        let tail = crate::comments::header_line() + "t,add,9,M,0,1,,old,1,,file,,operation=one\r\n";
        std::fs::write(csv, &tail).unwrap();
        let mut remote = session();
        let cancel = CancelToken::default();
        let plan = remote.edit_target(name.to_str().unwrap(), false, true, &cancel).unwrap();
        assert!(plan.destination.ends_with("..tak.takm"));
        assert_eq!(plan.imported, Some((tail.as_bytes().to_vec(), 10)));
        let saved = remote.submit_patch(&plan.source, Some((&[], &[])), &[], &cancel).unwrap().unwrap();
        assert_eq!(saved.path, plan.destination);
        assert_eq!(remote.open(&saved.path, &cancel).unwrap().comments, tail.as_bytes());
    }

    #[test]
    fn progressive_helper_matches_old_open_and_analog_bytes_with_takm_comments() {
        let fixture = Fixture::new(true);
        let path = fixture.0.to_str().unwrap();
        let source_tak = crate::sample_tak::sample_tak_for_ssh_preview();
        let mut takm = Vec::new();
        crate::takm::write(&mut takm, &source_tak, "sample.tak", "test").unwrap();
        std::fs::write(path, takm).unwrap();
        let mut session = session();
        let cancel = CancelToken::default();
        let first = session.open(path, &cancel).unwrap();
        session.append(&first.source, &[write_event(1)], &cancel).unwrap();

        let receipts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let events = receipts.clone();
        session.observe_reads(std::sync::Arc::new(move |moment, receipt| {
            events.lock().unwrap().push((moment, receipt));
        }));
        let mut legacy = session.open(path, &cancel).unwrap();
        let expected = legacy.edit_streams.channels.clone();
        let comments = legacy.comments.clone();
        assert_eq!(crate::comments::parse(&String::from_utf8_lossy(&comments)).comments().list().len(), 1);
        session.read_analog(&mut legacy, &cancel).unwrap();
        let analog = verification_data(&legacy.take)["analog_samples"].clone();

        session.progressive = true;
        session.motion_codecs = true;
        let mut displayed = None;
        let mut loaded = session.open_progressive(path, Some(13), &cancel, |snapshot, motion| {
            assert_eq!(snapshot.comments, comments);
            let data = crate::view_data::ViewData::build_ssh_preview(snapshot.take, None, motion);
            assert_eq!(data.display_frame(13), 13);
            assert_eq!(data.display_frame(14), 13);
            assert_eq!(data.display_frame(16), 16);
            let short = &data.markers[2];
            assert_eq!(short.n_samples, 2);
            assert!(short.present(2) && short.present(3));
            assert!(short.position(0).is_none() && short.position(2).is_none());
            assert_eq!(short.gaps, [(0, 1), (4, 299)]);
            assert!(data.markers[0].position(13).is_some());
            assert!(data.markers.iter().all(|m| m.position(0).is_none()));
            displayed = Some(data);
        }).unwrap();
        assert!(displayed.is_some());
        assert_eq!(loaded.edit_streams.channels.as_ref(), expected.as_ref());
        let proof = loaded.marker_proof.as_ref().unwrap();
        assert_eq!(proof.sha256, progressive::sha256(&expected));
        assert_eq!(proof.samples, progressive::inventory(&expected).unwrap().iter().map(|row| row.n_samples).sum::<usize>());
        assert_eq!(loaded.comments, comments);
        assert_eq!(verification_data(&loaded.take)["marker_samples"], verification_data(&legacy.take)["marker_samples"]);
        assert_eq!(&displayed.unwrap().occlusion[..], &crate::view_data::ViewData::build(loaded.take.clone()).occlusion[..]);
        session.read_analog(&mut loaded, &cancel).unwrap();
        assert_eq!(verification_data(&loaded.take)["analog_samples"], analog);
        if let Some(legacy_proof) = legacy.plate_proof {
            let plate_proof = loaded.plate_proof.expect("analog install proof");
            assert_eq!(plate_proof.sha256, legacy_proof.sha256);
            assert_eq!(plate_proof.samples, legacy_proof.samples);
        }
        let receipts = receipts.lock().unwrap();
        for (_, packet) in receipts.iter().filter(|(_, receipt)| receipt.bytes != 0) {
            assert!(packet.server_wall_ms.is_some() && packet.server_cpu_ms.is_some() && packet.first_byte.is_some());
        }
    }

    #[test]
    fn first_pose_helper_keeps_off_grid_and_empty_frames_then_reconstructs_exact_bytes() {
        let fixture = Fixture::new(false);
        std::fs::write(&fixture.0, crate::sample_tak::sample_tak_for_ssh_preview()).unwrap();
        let path = fixture.0.to_str().unwrap();
        let mut session = session();
        let cancel = CancelToken::default();
        let old = session.open(path, &cancel).unwrap();
        session.progressive = true;
        session.first_pose = true;
        for (requested, expected_frame, has_points) in [(Some(13), 13, true), (None, 0, false)] {
            let mut stage_count = 0;
            let exact = session.open_staged(path, requested, &cancel, |stage| {
                match (stage_count, stage) {
                    (0, RemoteStage::FirstPose(take, at)) => {
                        assert_eq!(at, expected_frame);
                        for (still, full) in take.trajectories.iter().zip(&old.take.trajectories) {
                            assert_eq!(still.uid, full.uid);
                            let expected = full.frames.iter().position(|f| i64::from(*f) == at)
                                .map(|i| full.xyz[i].map(f32::to_bits));
                            assert_eq!(still.xyz.first().map(|p| p.map(f32::to_bits)), expected);
                        }
                        let data = crate::view_data::ViewData::build_ssh_first_pose(take, at);
                        assert!(data.is_first_pose() && data.is_preview());
                        assert_eq!(data.display_frame(17), at);
                        assert!(data.occlusion.is_empty());
                        assert_eq!(data.markers.iter().any(|m| m.position(at).is_some()), has_points);
                    }
                    (1, RemoteStage::Preview(loaded, motion)) => {
                        assert_eq!(motion.requested, expected_frame);
                        let data = crate::view_data::ViewData::build_ssh_preview(loaded.take, None, motion);
                        assert_eq!(data.markers[2].gaps, [(0, 1), (4, 299)]);
                    }
                    _ => panic!("Unexpected stage"),
                }
                stage_count += 1;
            }).unwrap();
            assert_eq!(stage_count, 2);
            assert_eq!(exact.edit_streams.channels.as_ref(), old.edit_streams.channels.as_ref());
        }
        session.first_pose = false;
        let mut previews = 0;
        let old_helper = session.open_staged(path, None, &cancel, |stage| {
            assert!(matches!(stage, RemoteStage::Preview(..)));
            previews += 1;
        }).unwrap();
        assert_eq!(previews, 1);
        assert_eq!(old_helper.edit_streams.channels.as_ref(), old.edit_streams.channels.as_ref());
        session.progressive = false;
        let legacy = session.open_staged(path, None, &cancel, |_| panic!("Legacy open must use one reply")).unwrap();
        assert_eq!(legacy.edit_streams.channels.as_ref(), old.edit_streams.channels.as_ref());
    }

    #[test]
    fn cancelling_after_first_pose_does_not_publish_preview_or_exact() {
        let fixture = Fixture::new(false);
        std::fs::write(&fixture.0, crate::sample_tak::sample_tak_for_ssh_preview()).unwrap();
        let mut session = session();
        session.progressive = true;
        session.first_pose = true;
        let cancel = CancelToken::default();
        let error = session.open_staged(fixture.0.to_str().unwrap(), None, &cancel, |stage| {
            assert!(matches!(stage, RemoteStage::FirstPose(..)));
            cancel.cancel();
        }).err().unwrap();
        assert!(error.contains("cancel"), "{error}");
        assert!(!session.is_alive());
    }

    #[test]
    fn cancelling_after_the_preview_reaps_the_local_helper_and_withholds_exact_samples() {
        let fixture = Fixture::new(false);
        std::fs::write(&fixture.0, crate::sample_tak::sample_tak_for_ssh_preview()).unwrap();
        let mut session = session();
        session.progressive = true;
        let cancel = CancelToken::default();
        let mut preview = false;
        let error = session.open_progressive(fixture.0.to_str().unwrap(), None, &cancel, |_, _| {
            preview = true;
            cancel.cancel();
        }).err().unwrap();
        assert!(preview && error.contains("cancel"), "{error}");
        assert!(!session.is_alive());
    }

    #[test]
    fn progressive_session_keeps_only_the_preview_on_bad_tail() {
        use super::transport::{Connection, Frame, Transport};

        struct BadTail {
            transport: Transport,
            changed: bool,
        }
        impl Connection for BadTail {
            fn request(&mut self, request: Value, cancel: &CancelToken) -> Result<Frame> {
                self.transport.request(request, cancel)
            }
            fn followup(&mut self, source_size: u64, cancel: &CancelToken) -> Result<Frame> {
                let (mut header, mut blocks) = self.transport.followup(source_size, cancel)?;
                if self.changed {
                    header["identity"][3] = json!(0);
                } else {
                    blocks[0].pop().unwrap();
                }
                Ok((header, blocks))
            }
            fn abort(&mut self) { self.transport.abort(); }
            fn is_alive(&mut self) -> bool { self.transport.is_alive() }
        }

        let fixture = Fixture::new(false);
        std::fs::write(&fixture.0, crate::sample_tak::sample_tak_for_ssh_preview()).unwrap();
        for changed in [false, true] {
            let config = RemoteConfig::default();
            let transport = Transport::local_python(test_python(), HELPER, Duration::from_secs(10),
                config.maximum_payload_bytes).unwrap();
            let mut session = RemoteSession {
                transport: Box::new(BadTail { transport, changed }),
                config,
                progressive: true,
                first_pose: false,
                motion_codecs: false,
                archive_writes: false,
            archive_ranges: 3,
                read_observer: None,
                python_command: test_python().into(),
                host: "local-test".into(),
            };
            let mut preview = false;
            let error = session.open_progressive(fixture.0.to_str().unwrap(), None,
                &CancelToken::default(), |_, _| preview = true).err().unwrap();
            let expected = if changed { "source_changed" } else { "compressed SSH block" };
            assert!(preview && error.contains(expected), "{error}");
            assert!(!session.is_alive());
        }
    }

    /// A file the server refuses, and one that turns out to be damaged here, are the trouble of
    /// that file alone. The next answer still belongs to the next request.
    #[test]
    fn a_refused_or_damaged_file_leaves_the_connection_to_the_next_file() {
        let dir = crate::test_support::TempDir::new("ssh_refused");
        let write = |name: &str, bytes: &[u8]| { let path = dir.join(name); std::fs::write(&path, bytes).unwrap(); path };
        let take = crate::sample_tak::sample_tak_for_label_assignments();
        let good = write("good.tak", &take);
        // Ordinary layout 2, not compact: compact files are read-only on servers.
        let mut legacy = Vec::new();
        crate::takm::write(&mut legacy, &take, "good.tak", "test").unwrap();
        let packed = dir.join("good.takm");
        crate::takm::write_v2_from_v1(&mut std::fs::File::create(&packed).unwrap(), &legacy).unwrap();
        let whole = std::fs::read(&packed).unwrap();
        // One byte in the middle of each part of layout 2. The server sends the parts unread.
        let part = |member: &str| {
            let mut bytes = whole.clone();
            let file = std::fs::File::open(&packed).unwrap();
            let packed_part = crate::takm::v2::Archive::open(&file, whole.len() as u64).unwrap().member(member).unwrap();
            let at = bytes.windows(packed_part.len()).position(|bytes| bytes == packed_part).unwrap();
            bytes[at + packed_part.len() / 2] ^= 0xff;
            bytes
        };
        std::fs::create_dir(dir.join("folder.tak")).unwrap();
        let broken = [
            (write("junk.tak", b"This is not a take."), 0),
            (write("empty.tak", b""), 0),
            (write("cut.tak", &take[..take.len() / 2]), 0),
            (dir.join("gone.tak"), 0),
            (dir.join("folder.tak"), 0),
            (write("cut.takm", &whole[..whole.len() / 2]), 0),
            (write("first.takm", &part("first.pco.parts")), 0),
            (write("preview.takm", &part("preview.pco.parts")), 1),
            (write("exact.takm", &part("exact.pco.parts")), 2),
        ];
        let mut session = RemoteSession::local_for_test("");
        for (path, pictures) in &broken {
            let mut shown = 0;
            let error = session.open_staged(path.to_str().unwrap(), None, &CancelToken::default(), |_| shown += 1).err().unwrap();
            assert_eq!(shown, *pictures, "{}: {error}", path.display());
            assert!(session.is_alive(), "{}: {error}", path.display());
            let next = session.open_staged(good.to_str().unwrap(), None, &CancelToken::default(), |_| {}).unwrap();
            assert_eq!(next.source.path, good.to_str().unwrap());
        }
        // Esc while the rest of a damaged file comes in ends the connection, as it does in a good file.
        let cancel = CancelToken::default();
        assert!(session.open_staged(broken[7].0.to_str().unwrap(), None, &cancel, |_| cancel.cancel()).is_err());
        assert!(!session.is_alive());
    }

    #[test]
    fn local_helper_batches_and_atomically_updates_progress_without_touching_tak() {
        let takm = Fixture::new(true);
        let tak = Fixture::new(false);
        let mut session = session();
        let cancel = CancelToken::default();
        let editable = takm.0.to_string_lossy().into_owned();
        let readonly = tak.0.to_string_lossy().into_owned();
        let directory = takm.0.parent().unwrap().to_string_lossy();
        let list_before = session.list(&directory, &cancel).unwrap();
        let original = std::fs::read(&takm.0).unwrap();
        let original_tak = std::fs::read(&tak.0).unwrap();
        let request = [editable.clone(), readonly.clone(), format!("{editable}.missing.takm")];
        let rows = session.progress_batch(&request, &cancel).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].as_ref().unwrap().value, None);
        assert_eq!(rows[1].as_ref().unwrap().value, None);
        assert!(rows[2].is_none());
        assert_eq!(session.list(&directory, &cancel).unwrap(), list_before);
        assert!(session.write_progress(&rows[1].as_ref().unwrap().source, None, Some(1), &cancel).is_err());

        let saved = session.write_progress(&rows[0].as_ref().unwrap().source, None, Some(2), &cancel).unwrap();
        assert_eq!(crate::tak::read_take(&takm.0).unwrap().meta("Progress"), Some("2"));
        crate::takm::verify_fixed(&takm.0).unwrap();
        let reviewed = std::fs::read(&takm.0).unwrap();
        let index = crate::takm::read_index_path(&takm.0).unwrap();
        assert!(session.write_progress(&rows[0].as_ref().unwrap().source, None, Some(3), &cancel).is_err());
        let cleaned = session.write_progress(&saved.source, Some(2), Some(3), &cancel).unwrap();
        let edited = std::fs::read(&takm.0).unwrap();
        let fixed = index.fixed_len as usize;
        let changes: Vec<_> = reviewed[..fixed].iter().zip(&edited[..fixed])
            .filter(|(a, b)| a != b).collect();
        assert_eq!(changes, vec![(&b'2', &b'3')]);
        assert_eq!(&reviewed[index.tail_start() as usize..], &edited[index.tail_start() as usize..]);
        session.write_progress(&cleaned.source, Some(3), None, &cancel).unwrap();
        let undone = crate::takm::read_take(&takm.0).unwrap();
        assert_eq!(undone.meta("Progress"), None);
        crate::takm::verify_fixed(&takm.0).unwrap();
        assert_eq!(std::fs::read(&tak.0).unwrap(), original_tak);
        assert_eq!(std::fs::read(&takm.0).unwrap(), original);
    }

    fn helper_with_setup(setup: &str) -> transport::Transport {
        transport::Transport::local_python(test_python(), &test_helper(setup), Duration::from_secs(10), 1 << 20).unwrap()
    }

    #[test]
    fn helper_windows_top_uses_drive_enumeration_and_keeps_list_budgets() {
        let mut helper = helper_with_setup(r#"
os.name = 'nt'
os.listdrives = lambda: ['C:\\', 'E:\\']
def forbidden(*args):
    raise AssertionError('drive enumeration must not probe roots')
os.scandir = os.path.exists = forbidden
"#);
        let cancel = CancelToken::default();
        let request = json!({"op":"list","path":"","limit":100,"max_bytes":1<<20});
        let (header, blocks) = helper.request(request.clone(), &cancel).unwrap();
        assert!(blocks.is_empty());
        assert_eq!(header["path"], "");
        assert_eq!(header["drive_source"], "os.listdrives");
        assert_eq!(header["entries"], json!([
            {"directory":true,"name":"C:\\","path":"C:\\","size":0},
            {"directory":true,"name":"E:\\","path":"E:\\","size":0}]));
        let mut bounded = request.clone();
        bounded["limit"] = json!(1);
        let (header, _) = helper.request(bounded, &cancel).unwrap();
        assert_eq!(header["entries"].as_array().unwrap().len(), 1);
        assert_eq!(header["truncated"], true);
        let mut bounded = request;
        bounded["max_bytes"] = json!(1);
        assert!(helper.request(bounded, &cancel).unwrap_err().contains("payload_too_large"));
    }

    #[test]
    fn helper_drive_fallback_handles_old_python_failure_and_a_stalled_root() {
        for enumeration in [
            "if hasattr(os, 'listdrives'): del os.listdrives",
            "def unavailable(): raise OSError('sandbox unavailable')\nos.listdrives = unavailable",
        ] {
            let setup = format!(r#"
import queue, threading, time
os.name = 'nt'
{enumeration}
def exists(root):
    if root == 'Z:\\': threading.Event().wait()
    return root in ('C:\\', 'E:\\')
os.path.exists = exists
"#);
            let mut helper = helper_with_setup(&setup);
            let start = std::time::Instant::now();
            let (header, _) = helper.request(json!({"op":"list","path":"","limit":100,"max_bytes":1<<20}), &CancelToken::default()).unwrap();
            assert_eq!(header["drive_source"], "exists (300 ms)");
            assert_eq!(header["entries"].as_array().unwrap().iter().map(|r|r["path"].as_str().unwrap()).collect::<Vec<_>>(), ["C:\\", "E:\\"]);
            assert!(start.elapsed() < Duration::from_secs(5));
            // Closing the helper must not wait for the deliberately stalled daemon.
            drop(helper);
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }

    #[test]
    fn helper_empty_posix_path_lists_slash_and_file_operations_reject_empty_paths() {
        let mut helper = helper_with_setup(r#"
os.name = 'posix'
class Root:
    def __enter__(self): return iter([])
    def __exit__(self, *args): pass
def scan(path):
    assert path == '/', path
    return Root()
os.scandir = scan
"#);
        let cancel = CancelToken::default();
        let (header, _) = helper.request(json!({"op":"list","path":"","limit":100,"max_bytes":1<<20}), &cancel).unwrap();
        assert_eq!(header["path"], "/");
        assert_eq!(header["entries"], json!([]));
        for op in ["open", "analog"] {
            let error = helper.request(json!({"op":op,"path":"","probe_bytes":64,"max_bytes":1<<20,"expected_identity":[1,2,1000,4,5,1,2,1000,4,5]}), &cancel).unwrap_err();
            assert!(error.contains("invalid_request") && error.contains("Invalid path"), "{error}");
        }
        for path in [Value::Null, json!(42), json!("a\u{0}b"), json!("a".repeat(32769))] {
            assert!(helper.request(json!({"op":"list","path":path,"limit":100,"max_bytes":1<<20}), &cancel).unwrap_err().contains("Invalid path"));
        }
    }

    #[test]
    fn stages_match_full_reader_for_tak_and_takm() {
        for takm in [false, true] {
            let f = Fixture::new(takm);
            let mut s = session();
            let mut remote = s
                .open(f.0.to_str().unwrap(), &CancelToken::default())
                .unwrap();
            let mut expected = crate::tak::read_take(&f.0).unwrap();
            let analog = expected.analog.clone();
            if remote.analog_pending() {
                assert!(remote.take.analog.iter().flat_map(|d| &d.channels).all(|c| c.frames.is_empty() && c.values.is_empty()));
                for channel in expected.analog.iter_mut().flat_map(|d| &mut d.channels) {
                    channel.frames.clear();
                    channel.values.clear();
                }
            } else {
                assert!(remote.fallback_reason().is_some(), "synthetic untyped nodes use full fallback");
            }
            assert_eq!(
                verification_data(&remote.take),
                verification_data(&expected)
            );
            s.read_analog(&mut remote, &CancelToken::default()).unwrap();
            expected.analog = analog;
            assert!(!remote.analog_pending());
            assert_eq!(
                verification_data(&remote.take),
                verification_data(&expected)
            );
        }
    }

    #[test]
    #[ignore = "needs TAK_SELECTIVE_TEST_FILE"]
    fn real_helper_full_dump_and_selective_stages_keep_exact_samples() {
        for path in [crate::test_support::recording()] {
            let expected = crate::tak::read_take(&path).unwrap();
            let cancel = CancelToken::default();
            let assert_samples = |loaded: &RemoteTake| {
                assert_eq!(crate::dump::to_json(&loaded.take), crate::dump::to_json(&expected));
                for (actual, reference) in loaded.take.trajectories.iter().zip(&expected.trajectories) {
                    assert_eq!(actual.frames, reference.frames);
                    assert!(actual.xyz.iter().map(|p| p.map(f32::to_bits)).eq(reference.xyz.iter().map(|p| p.map(f32::to_bits))));
                }
                assert_eq!(loaded.take.analog.len(), expected.analog.len());
                for (actual, reference) in loaded.take.analog.iter().zip(&expected.analog) {
                    assert_eq!(actual.channels.len(), reference.channels.len());
                    for (actual, reference) in actual.channels.iter().zip(&reference.channels) {
                        assert_eq!(actual.frames, reference.frames);
                        assert!(actual.values.iter().map(|v| v.to_bits()).eq(reference.values.iter().map(|v| v.to_bits())));
                    }
                }
            };
            let mut session = session();
            let mut loaded = session.open(path.to_str().unwrap(), &cancel).unwrap();
            assert!(loaded.fallback_reason().is_none(), "{}: {:?}", path.display(), loaded.fallback_reason());
            session.read_analog(&mut loaded, &cancel).unwrap();
            assert_samples(&loaded); // --ssh-dump's explicit full branch, with every device.
            let mut loaded = session.open(path.to_str().unwrap(), &cancel).unwrap();
            let lazy = loaded.lazy_device_indices();
            assert!(!lazy.is_empty(), "{}: no deferred device", path.display());
            session.read_initial_analog(&mut loaded, &cancel).unwrap();
            assert!(lazy.iter().all(|i| loaded.take.analog[*i].channels.iter().all(|c| c.frames.is_empty())));
            assert!(loaded.marker_channels.is_empty(), "deferred metadata must release marker sample bytes");
            session.read_lazy_analog(&mut loaded, &cancel).unwrap();
            assert_samples(&loaded);
        }
    }
    #[test]
    fn replacement_rejected_and_loaded_markers_retained() {
        let f = Fixture::new(false);
        let mut s = session();
        let mut remote = s
            .open(f.0.to_str().unwrap(), &CancelToken::default())
            .unwrap();
        remote.analog_pending = true; // Force an identity-checked stage after the full fallback.
        let before = verification_data(&remote.take);
        // Windows read handles may deny deletion. Reconnect after replacement to
        // exercise identity validation without depending on Unix unlink behavior.
        drop(s);
        std::fs::remove_file(&f.0).unwrap();
        std::fs::write(&f.0, crate::sample_tak::sample_tak_with_devices()).unwrap();
        let error = session()
            .read_analog(&mut remote, &CancelToken::default())
            .unwrap_err();
        assert!(error.contains("source_changed"), "{error}");
        assert_eq!(verification_data(&remote.take), before);
        assert!(remote.analog_pending());
    }
    #[test]
    fn new_connection_resumes_same_source_and_other_host_is_rejected() {
        let f = Fixture::new(false);
        let mut remote = session()
            .open(f.0.to_str().unwrap(), &CancelToken::default())
            .unwrap();
        remote.analog_pending = true;
        let mut wrong = session();
        wrong.host = "other".into();
        assert!(wrong
            .read_analog(&mut remote, &CancelToken::default())
            .is_err());
        session()
            .read_analog(&mut remote, &CancelToken::default())
            .unwrap();
        assert!(!remote.analog_pending());
    }
    #[test]
    fn cancelled_request_keeps_markers() {
        let f = Fixture::new(false);
        let mut s = session();
        let mut remote = s
            .open(f.0.to_str().unwrap(), &CancelToken::default())
            .unwrap();
        remote.analog_pending = true;
        let before = verification_data(&remote.take);
        let token = CancelToken::default();
        token.cancel();
        assert!(s.read_analog(&mut remote, &token).is_err());
        assert_eq!(verification_data(&remote.take), before);
    }
    #[test]
    fn malformed_nonanalog_frames_keep_full_reader_warning() {
        for no_analog in [false, true] {
            let f = Fixture::new(true);
            let index = crate::takm::read_index_path(&f.0).unwrap();
            let channel = index.unique("Channels.dat").unwrap();
            let mut bytes = std::fs::read(&f.0).unwrap();
            let start = channel.offset as usize;
            let end = start + channel.size as usize;
            let records = crate::tak::channels::iter_channel_inventory(&bytes[start..end]).unwrap();
            let bad = records.iter().find(|r| r.name == "AnalogChannel1").unwrap();
            let stride = 4 + 4 * bad.dim();
            bytes[start + bad.data_start + stride..start + bad.data_start + stride + 4]
                .copy_from_slice(&0u32.to_le_bytes());
            for r in records.iter().filter(|r| {
                r.name == "AnalogChannel1" || (no_analog && r.name.starts_with("AnalogChannel"))
            }) {
                let a = start + r.default_start - 16 - r.name.encode_utf16().count() * 2;
                let replacement: Vec<u8> = r
                    .name
                    .replacen("AnalogChannel", "ExtraChannel0", 1)
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect();
                bytes[a..a + replacement.len()].copy_from_slice(&replacement);
            }
            std::fs::write(&f.0, bytes).unwrap();
            let expected = crate::tak::read_take(&f.0).unwrap();
            assert!(expected.analog.is_empty());
            assert!(expected
                .warnings
                .iter()
                .any(|w| w.contains("Non-increasing channel frames")));
            let mut s = session();
            let mut loaded = s
                .open(f.0.to_str().unwrap(), &CancelToken::default())
                .unwrap();
            s.read_analog(&mut loaded, &CancelToken::default()).unwrap();
            assert_eq!(
                verification_data(&loaded.take),
                verification_data(&expected)
            );
        }
    }

    #[test]
    fn legacy_request_timeout_is_ignored() {
        let mut v: Value = serde_json::from_str(include_str!("../../../configs/ssh_remote.yaml")).unwrap();
        for old in [json!(120), json!(0), json!("obsolete")] {
            v["request_timeout_seconds"] = old;
            let config = RemoteConfig::from_json(&v.to_string()).unwrap();
            assert_eq!(config.connect_timeout_seconds, 8);
            assert!(config.maximum_payload_bytes >= (500 << 20) + (64 << 10));
        }
    }

    #[test]
    fn configuration_rejects_unbounded_values() {
        assert!(RemoteConfig::from_json("{}").is_err());
        let mut v: Value = serde_json::from_str(
            include_str!("../../../configs/ssh_remote.yaml").trim_start_matches('\u{feff}'),
        )
        .unwrap();
        v["maximum_payload_bytes"] = json!(0);
        assert!(RemoteConfig::from_json(&v.to_string()).is_err());
    }
    fn write_event(id: u64) -> crate::comments::Event {
        use crate::comments::{Comment, Event, Kind};
        let item = Comment { id, markers:vec![], start:1,end:2,comment_type:String::new(),type_meaning:None,text:"remote write".into() };
        let mut event = Event::of(Kind::Add, &item, "2026-11-17T00:00:00+00:00".into(), "test.takm|1".into());
        event.operation = Some(format!("ssh-write-{id}"));
        event
    }

    #[test]
    fn server_conversion_preserves_all_streams_except_camera_and_refuses_changed_source() {
        let fixture = Fixture::new(false);
        // Both independent importers read this same synthetic sibling CSV.
        let csv = crate::comments::path_for(&fixture.0);
        let kept = concat!("t,add,1,M,0,1,,\"first\nsecond\",1,,x.tak|10,\r\n",
                           "@event:61:t,edit,1,M,0,1,,\"한글, note\",1,,x.tak|10,,operation=a\r\n");
        let header = crate::comments::header_line();
        let raw = format!("\u{feff}{header}{kept}@event:62:t,add,2,M,0,1,,bad,1,,x,,operation=a\r\nt,add,3,M,0,1,,\"cut\n");
        std::fs::write(&csv, &raw).unwrap();
        let local = crate::takm::convert(&fixture.0, Some(&fixture.1.join("local"))).unwrap();
        assert_eq!((local.imported, local.import_skipped), (2, 2));
        let expected_tail = header + kept;
        assert_eq!(crate::takm::read_tail_text(&local.out).unwrap(), expected_tail);
        let original = std::fs::read(&fixture.0).unwrap();
        let original_container = crate::tak::container::Container::parse(&original).unwrap();
        let mut remote = session(); let cancel = CancelToken::default();
        let loaded = remote.open(fixture.0.to_str().unwrap(), &cancel).unwrap();
        let outcome = remote.convert(&loaded.source, &cancel).unwrap();
        assert!(!outcome.existing);
        let output = std::path::Path::new(&outcome.path);
        assert_eq!(outcome.imported_comments, 2);
        assert_eq!(crate::takm::read_tail_text(output).unwrap(), expected_tail);
        assert_eq!(std::fs::read_to_string(csv).unwrap(), raw);
        crate::takm::verify_fixed(output).unwrap();
        let index = crate::takm::read_index_path(output).unwrap();
        let raw = std::fs::read(output).unwrap();
        let expected: Vec<_> = original_container.streams().unwrap().into_iter().filter(|(name,_)| name != crate::takm::CAMERA_STREAM).collect();
        assert_eq!(index.streams.len(), expected.len());
        for (written, (name, entry)) in index.streams.iter().zip(expected) {
            assert_eq!(written.name, name);
            assert_eq!(&raw[written.offset as usize..(written.offset+written.size) as usize], original_container.read_stream(entry).unwrap());
        }
        assert!(remote.convert(&loaded.source,&cancel).unwrap().existing);
        assert_eq!(std::fs::read(output).unwrap(), raw);
        assert_eq!(std::fs::read(&fixture.0).unwrap(), original);
        std::fs::OpenOptions::new().append(true).open(&fixture.0).unwrap().write_all(b"changed").unwrap();
        assert!(remote.convert(&loaded.source,&cancel).unwrap_err().contains("source_changed"));
        assert_eq!(std::fs::read(output).unwrap(), raw);
    }

    /// The server has the save, only its answer was not shown: the same save once more changes nothing.
    #[test]
    fn a_save_sent_again_from_its_own_result_adds_nothing() {
        let dir = crate::test_support::TempDir::new("ssh_again");
        let path = dir.join("a.tak");
        std::fs::write(&path, crate::sample_tak::sample_tak()).unwrap();
        let mut remote = session();
        let cancel = CancelToken::default();
        let loaded = remote.open(path.to_str().unwrap(), &cancel).unwrap();
        let mut document = crate::edit::EditDocument::unloaded(path.clone());
        let (prepared, _) = loaded.edit_streams.prepare(&path, loaded.take.file_size as usize).unwrap();
        document.install_prepared(document.revision(), prepared).unwrap();
        crate::edit::shift_first_sample(&mut document, 0.125);
        let (edited, events) = (document.snapshot(), [write_event(1), write_event(2)]);
        let saved = remote.save_patch(&loaded.source, &edited, &loaded.edit_streams, &events, &cancel).unwrap();
        let mut recording = crate::takm::actions::Recording::open(Path::new(&saved.path)).unwrap();
        recording.finish(0, 5, b"{}\n").unwrap();
        let refreshed = remote.open(&saved.path, &cancel).unwrap();
        let once = std::fs::read(&saved.path).unwrap();
        // As the worker goes on after a save: the new source and the streams that were written.
        let (nodes, channels) = loaded.edit_streams.serialize(&edited).unwrap();
        let mut streams = loaded.edit_streams.clone();
        (streams.nodes, streams.channels) = (nodes.into(), channels.into());
        let again = remote.save_patch(&refreshed.source, &edited, &streams, &events, &cancel).unwrap();
        assert!(!again.existing && again.path == saved.path);
        assert_eq!(std::fs::read(&saved.path).unwrap(), once);
        let appended = remote.append(&again.source, &events, &cancel).unwrap();
        assert_eq!(std::fs::read(&appended.path).unwrap(), once);
        assert_eq!(crate::takm::read_comments(Path::new(&saved.path)).unwrap().comments().len(), 2);
    }

    #[test]
    fn server_marker_save_comment_append_and_reopen_keep_analog_byte_exact() {
        use crate::edit::{EditDocument,EditPatch,TrackChange,EditSelection,AffectedFrames,EditResult,RawSample};
        use std::sync::Arc;
        let fixture = Fixture::new(false);
        let original = std::fs::read(&fixture.0).unwrap();
        let mut remote = session(); let cancel=CancelToken::default();
        let loaded = remote.open(fixture.0.to_str().unwrap(),&cancel).unwrap();
        let (prepared,_) = loaded.edit_streams.prepare(&fixture.0, original.len()).unwrap();
        let mut document = EditDocument::unloaded(fixture.0.clone());
        document.install_prepared(document.revision(),prepared).unwrap();
        let before = document.snapshot();
        let track = before.track(&before.track_order()[0]).unwrap().clone();
        let mut after = (*track).clone(); let mut samples = after.samples.to_vec();
        let mut xyz=samples[0].xyz();xyz[0]+=0.125;
        samples[0]=RawSample::new(samples[0].frame(),xyz);after.samples=samples.into();
        let patch=EditPatch::prepare(&before,vec![TrackChange {uid:track.uid,before:Some(track.clone()),after:Some(Arc::new(after))}],EditSelection::default(),EditSelection::default(),AffectedFrames {first:0,last:299},EditResult::default()).unwrap();
        document.apply(&patch,true).unwrap();
        let state=document.snapshot();
        let saved=remote.save_patch(&loaded.source,&state,&loaded.edit_streams,&[write_event(1)],&cancel).unwrap();
        assert!(!saved.existing);
        let mut recording = crate::takm::actions::Recording::open(Path::new(&saved.path)).unwrap();
        recording.finish(0, 5, b"{}\n").unwrap();
        let reopened=remote.open(&saved.path,&cancel).unwrap();
        let (prepared,_)=reopened.edit_streams.prepare(Path::new(&saved.path),saved.output_bytes as usize).unwrap();
        let mut doc=EditDocument::unloaded(saved.path.clone().into());doc.install_prepared(doc.revision(),prepared).unwrap();
        assert_eq!(doc.snapshot().track(&track.uid).unwrap().samples,state.track(&track.uid).unwrap().samples);
        let comments=crate::comments::parse(std::str::from_utf8(&reopened.comments).unwrap());
        assert_eq!(comments.events.len(),1);
        let appended=remote.append(&reopened.source,&[write_event(2)],&cancel).unwrap();
        let prefix=std::fs::read(&saved.path).unwrap();
        assert!(remote.append(&reopened.source,&[write_event(2)],&cancel).unwrap_err().contains("source_changed"));
        let mut remote = session(); // A source-change error retires the stale read transport.
        let refreshed=remote.open(&appended.path,&cancel).unwrap();
        remote.append(&refreshed.source,&[write_event(2)],&cancel).unwrap();
        assert_eq!(std::fs::read(&saved.path).unwrap(),prefix);
        assert_eq!(crate::takm::actions::read(Path::new(&saved.path), recording.id()).unwrap(), b"{}\n");
        assert_eq!(crate::takm::read_comments(Path::new(&saved.path)).unwrap().events.len(),2);
        let original_take=crate::tak::read_take(&fixture.0).unwrap();
        let saved_take=crate::tak::read_take(Path::new(&saved.path)).unwrap();
        assert_eq!(verification_data(&original_take)["analog_samples"],verification_data(&saved_take)["analog_samples"]);
        assert_eq!(std::fs::read(&fixture.0).unwrap(),original);
        crate::takm::verify_fixed(Path::new(&saved.path)).unwrap();
    }

    /// A refusal of an edit reads the same for a server file as for a file on this computer.
    #[test]
    fn a_server_edit_is_refused_in_plain_words() {
        let streams = RemoteEditStreams { nodes: Vec::new().into(), channels: Vec::new().into(), metadata: Vec::new().into() };
        let nothing = crate::edit::EditDocument::unloaded("a.tak".into()).snapshot();
        assert_eq!(streams.serialize(&nothing).unwrap_err(), "파일을 먼저 열어 주세요.");
    }

    #[test]
    fn server_unlabel_created_node_roundtrip_and_undo_save() {
        use crate::edit::{EditDocument, EditSelection};
        use crate::edit::label::{CreationStreams, LabelEditor, LabelScope, UnlabelRequest};
        let fixture=Fixture::new(true);
        // The general display fixture intentionally has an invalid creation envelope.
        // Construct a strict marker suffix with one assigned structural parent/slot.
        let mut original=Vec::new();
        crate::takm::write(&mut original,&crate::sample_tak::sample_tak(),"sample.tak","test").unwrap();
        std::fs::write(&fixture.0,&original).unwrap();
        let index=crate::takm::read_index_path(&fixture.0).unwrap();
        let node=index.streams.iter().find(|row|row.name=="Nodes.dat").unwrap();
        let start=node.offset as usize;let end=(node.offset+node.size) as usize;
        let properties=crate::tak::nodes::property_records(&original[start..end],&crate::tak::nodes::MARKER_SIGNATURES).unwrap();
        let tail=start+properties[0].end;
        original[start]=2;original[start+1..start+5].copy_from_slice(&3u32.to_le_bytes());
        original[tail+48..tail+64].copy_from_slice(&[4u8;16]);
        original[tail+64..tail+68].copy_from_slice(&1i32.to_le_bytes());
        use sha2::{Digest,Sha256};
        let seal=Sha256::digest(&original[..index.fixed_len as usize]);
        original[index.fixed_len as usize..index.fixed_len as usize+32].copy_from_slice(&seal);
        std::fs::write(&fixture.0,&original).unwrap();
        let mut remote=session();let cancel=CancelToken::default();
        let loaded=remote.open(fixture.0.to_str().unwrap(),&cancel).unwrap();
        let (prepared,_)=loaded.edit_streams.prepare(&fixture.0,original.len()).unwrap();
        let mut document=EditDocument::unloaded(fixture.0.clone());document.install_prepared(document.revision(),prepared).unwrap();
        let before=document.snapshot();
        let chosen=before.tracks().find(|t|t.label.is_some() && t.records.serialization_verified && !t.samples.is_empty()).unwrap();
        let frame=chosen.samples[0].frame();
        let streams=CreationStreams::from_streams(loaded.edit_streams.nodes.to_vec(),loaded.edit_streams.channels.to_vec());
        let proof=streams.verify(&before).unwrap();
        let request=UnlabelRequest {tracks:vec![chosen.uid], current_frame:frame,
            scope:LabelScope::SelectedOrAll {range:Some((frame,frame))}, backward:true, forward:true, selection:EditSelection::default()};
        let patch=LabelEditor::with_creation(&proof).unlabel(&before,&request).unwrap().unwrap();
        document.apply(&patch,true).unwrap();
        let edited=document.snapshot();
        assert_eq!(edited.tracks().count(),before.tracks().count()+1);
        let saved=remote.save_patch(&loaded.source,&edited,&loaded.edit_streams,&[],&cancel).unwrap();
        let reopened=remote.open(&saved.path,&cancel).unwrap();
        let (prepared,_)=reopened.edit_streams.prepare(Path::new(&saved.path),saved.output_bytes as usize).unwrap();
        let mut roundtrip=EditDocument::unloaded(saved.path.clone().into());roundtrip.install_prepared(roundtrip.revision(),prepared).unwrap();
        for track in edited.tracks() {assert_eq!(roundtrip.snapshot().track(&track.uid).unwrap().samples,track.samples);}
        // Retain the original PreparedInput while changing the generated track after save.
        use crate::edit::{EditPatch, TrackChange, RawSample, AffectedFrames, EditResult};
        use std::sync::Arc;
        let generated=edited.tracks().find(|track|before.track(&track.uid).is_none()).unwrap().clone();
        let mut changed=(*generated).clone();let mut samples=changed.samples.to_vec();
        let mut xyz=samples[0].xyz();xyz[1]+=0.125;samples[0]=RawSample::new(samples[0].frame(),xyz);changed.samples=samples.into();
        let edit_again=EditPatch::prepare(&edited,vec![TrackChange {uid:generated.uid,before:Some(generated.clone()),after:Some(Arc::new(changed))}],
            EditSelection::default(),EditSelection::default(),AffectedFrames {first:frame,last:frame},EditResult::default()).unwrap();
        document.apply(&edit_again,true).unwrap();
        remote.save_patch(&reopened.source,&document.snapshot(),&reopened.edit_streams,&[],&cancel).unwrap();
        let twice=remote.open(&saved.path,&cancel).unwrap();
        let (prepared,_)=twice.edit_streams.prepare(Path::new(&saved.path),twice.source.file_size() as usize).unwrap();
        let mut roundtrip=EditDocument::unloaded(saved.path.clone().into());roundtrip.install_prepared(roundtrip.revision(),prepared).unwrap();
        for track in document.snapshot().tracks() {assert_eq!(roundtrip.snapshot().track(&track.uid).unwrap().samples,track.samples);}
        document.apply(&edit_again,false).unwrap();
        document.apply(&patch,false).unwrap();
        remote.save_patch(&twice.source,&document.snapshot(),&twice.edit_streams,&[],&cancel).unwrap();
        let undone=remote.open(&saved.path,&cancel).unwrap();
        let (prepared,_)=undone.edit_streams.prepare(Path::new(&saved.path),undone.source.file_size() as usize).unwrap();
        let mut roundtrip=EditDocument::unloaded(saved.path.into());roundtrip.install_prepared(roundtrip.revision(),prepared).unwrap();
        assert_eq!(roundtrip.snapshot().tracks().count(),before.tracks().count());
        for track in before.tracks() {assert_eq!(roundtrip.snapshot().track(&track.uid).unwrap().samples,track.samples);}
        crate::takm::verify_fixed(&fixture.0).unwrap();
        let output=std::fs::read(&fixture.0).unwrap();let output_index=crate::takm::read_index_path(&fixture.0).unwrap();
        for old in &index.streams {
            let restored=output_index.streams.iter().find(|row|row.name==old.name).unwrap();
            assert_eq!(&original[old.offset as usize..(old.offset+old.size) as usize],&output[restored.offset as usize..(restored.offset+restored.size) as usize]);
        }
    }

    fn with_progress(tak: Vec<u8>, value: i64) -> Vec<u8> {
        let container = crate::tak::container::Container::parse(&tak).unwrap();
        let mut streams = Vec::new();
        for (name, entry) in container.streams().unwrap() {
            let mut bytes = container.read_stream(entry).unwrap();
            if name == "MetaData.dat" {
                bytes = crate::tak::metadata::patch_progress(&bytes, None, Some(value)).unwrap();
            }
            streams.push((name, bytes));
        }
        let refs: Vec<(&str, Vec<u8>)> = streams.iter().map(|(name, bytes)| (name.as_str(), bytes.clone())).collect();
        crate::sample_tak::cfb(&refs)
    }

    fn to_compact(raw: &[u8]) -> Vec<u8> {
        let mut legacy = Vec::new();
        crate::takm::write(&mut legacy, raw, "sample.tak", "test").unwrap();
        let mut hybrid = Vec::new();
        crate::takm::write_v2_from_v1(&mut hybrid, &legacy).unwrap();
        crate::takm::v2::compact_from_hybrid(&hybrid, crate::takm::FirstPointsOrigin::Recorded).unwrap()
    }

    fn editable_compact_archive() -> Vec<u8> {
        to_compact(&with_progress(long_tak(30), 7))
    }

    fn device_compact_archive() -> Vec<u8> {
        let pair = crate::takm::v2::compact_pair_take(30);
        let donor = with_progress(long_tak(30), 7);
        let meta = {
            let container = crate::tak::container::Container::parse(&donor).unwrap();
            let entry = container.streams().unwrap().into_iter()
                .find(|(name, _)| name == "MetaData.dat").unwrap().1;
            container.read_stream(entry).unwrap()
        };
        let container = crate::tak::container::Container::parse(&pair).unwrap();
        let mut streams = Vec::new();
        for (name, entry) in container.streams().unwrap() {
            let bytes = if name == "MetaData.dat" { meta.clone() } else { container.read_stream(entry).unwrap() };
            streams.push((name, bytes));
        }
        let refs: Vec<(&str, Vec<u8>)> = streams.iter().map(|(name, bytes)| (name.as_str(), bytes.clone())).collect();
        to_compact(&crate::sample_tak::cfb(&refs))
    }

    fn compact_fixture() -> (Fixture, String) {
        let fixture = Fixture::new(true);
        std::fs::write(&fixture.0, editable_compact_archive()).unwrap();
        let path = fixture.0.to_str().unwrap().to_string();
        (fixture, path)
    }

    fn device_fixture() -> (Fixture, String) {
        let fixture = Fixture::new(true);
        std::fs::write(&fixture.0, device_compact_archive()).unwrap();
        let path = fixture.0.to_str().unwrap().to_string();
        (fixture, path)
    }

    fn session_with_ranges(ranges: u8) -> RemoteSession {
        let config = RemoteConfig::default();
        RemoteSession {
            host: "test".into(),
            python_command: "python3".into(),
            progressive: false,
            first_pose: false,
            motion_codecs: false,
            archive_writes: false,
            archive_ranges: ranges,
            read_observer: None,
            transport: Box::new(
                transport::Transport::local_python(
                    test_python(), HELPER, Duration::from_secs(30), config.maximum_payload_bytes,
                ).unwrap(),
            ),
            config,
        }
    }

    fn session_with_setup(setup: &str) -> RemoteSession {
        let config = RemoteConfig::default();
        RemoteSession {
            host: "test".into(),
            python_command: "python3".into(),
            progressive: false,
            first_pose: false,
            motion_codecs: false,
            archive_writes: false,
            archive_ranges: 3,
            read_observer: None,
            transport: Box::new(
                transport::Transport::local_python(
                    test_python(), &test_helper(setup), Duration::from_secs(30), config.maximum_payload_bytes,
                ).unwrap(),
            ),
            config,
        }
    }

    fn compact_parts_at(path: &std::path::Path) -> (Vec<u8>, bool, Option<crate::takm::FirstPointsOrigin>, Vec<u8>, Vec<u8>) {
        let file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = crate::takm::v2::Archive::open(&file, len).unwrap();
        let parts = archive.compact_source_parts().unwrap().unwrap();
        (parts.first_points, parts.first_points_valid, parts.origin, parts.plates, parts.analog)
    }

    fn compact_first_header(path: &std::path::Path) -> (u8, Vec<u8>, Vec<u8>) {
        let file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = crate::takm::v2::Archive::open(&file, len).unwrap();
        let (packed, origin) = archive.compact_first_points_packed().unwrap().unwrap();
        (origin as u8, packed.get(72..104).unwrap().to_vec(), packed)
    }

    fn local_facts(path: &std::path::Path) -> Option<crate::takm::FirstPoints> {
        let file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        crate::takm::v2::Archive::open(&file, len).unwrap().first_points_facts().unwrap()
    }

    type FirstBits = (u32, u32, Option<u64>, Vec<(Option<String>, Option<[u8; 16]>, Vec<u32>, Vec<[u32; 3]>)>, crate::takm::FirstPointsOrigin);

    fn first_snapshot(path: &std::path::Path) -> FirstBits {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let (input, origin) = crate::takm::first_points(path, &cancel).unwrap().unwrap();
        let tracks = input.tracks.into_iter().map(|track| (
            track.number, track.uid, track.frames,
            track.positions.into_iter().map(|p| p.map(f32::to_bits)).collect(),
        )).collect();
        (input.first_frame, input.last_frame, input.frame_rate.map(f64::to_bits), tracks, origin)
    }

    fn compact_doc(path: &std::path::Path, loaded: &RemoteTake) -> crate::edit::EditDocument {
        let (prepared, _) = loaded.edit_streams.prepare(path, loaded.take.file_size as usize).unwrap();
        let mut doc = crate::edit::EditDocument::unloaded(path.to_path_buf());
        doc.install_prepared(doc.revision(), prepared).unwrap();
        doc
    }

    fn assert_no_parts(dir: &std::path::Path, context: &str) {
        let leftovers: Vec<String> = std::fs::read_dir(dir).unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".part") || name.contains(".part."))
            .collect();
        assert!(leftovers.is_empty(), "{context}: part leftovers {leftovers:?}");
    }

    #[test]
    fn compact_server_staged_open_matches_local_open_and_devices() {
        let (fixture, path) = device_fixture();
        let cancel = CancelToken::default();
        let mut local_full = crate::tak::read_take(&fixture.0).unwrap();
        let mut local_stages = Vec::new();
        let local_fast = crate::tak::fast_read::read_take_staged(&fixture.0, false, |stage| {
            local_stages.push((matches!(stage.kind, crate::tak::fast_read::LocalStageKind::FirstPose), stage.take.clone()));
            Ok(())
        }).unwrap();
        assert_eq!(local_stages.len(), 2);
        let mut remote = RemoteSession::local_for_test("");
        let mut remote_stages = Vec::new();
        let mut loaded = remote.open_staged(&path, None, &cancel, |stage| match stage {
            RemoteStage::ArchiveFirstPose(take, _) => remote_stages.push((true, take.take.clone())),
            RemoteStage::Preview(take, _) => remote_stages.push((false, take.take.clone())),
            _ => panic!("unexpected compact open stage"),
        }).unwrap();
        assert_eq!(remote_stages.len(), 2);
        for (index, ((local_first, local), (remote_first, remote))) in local_stages.iter().zip(&remote_stages).enumerate() {
            assert_eq!(local_first, remote_first, "stage {index}");
            assert_eq!(verification_data(local)["marker_samples"], verification_data(remote)["marker_samples"], "stage {index}");
        }
        assert_eq!(loaded.first_points, local_fast.first_points);
        assert_eq!(loaded.first_points, local_facts(&fixture.0));
        assert!(loaded.source.is_compact());
        assert!(loaded.analog_pending());
        assert_eq!(loaded.comments, crate::comments::header_line().as_bytes());
        remote.read_initial_analog(&mut loaded, &cancel).unwrap();
        assert!(!loaded.take.plates.is_empty());
        assert!(loaded.lazy_analog_pending());
        remote.read_lazy_analog(&mut loaded, &cancel).unwrap();
        local_full.path = loaded.take.path.clone();
        assert_eq!(verification_data(&loaded.take), verification_data(&local_full));
    }

    #[test]
    fn compact_server_archive_ranges_three_and_old_client_refusal() {
        let (fixture, path) = compact_fixture();
        let cancel = CancelToken::default();
        let error = session_with_ranges(2).open(&path, &cancel).err().expect("old client must be refused");
        assert!(error.contains("이 파일은 새 형식이에요"), "{error}");
        let compact = session_with_ranges(3).open(&path, &cancel).unwrap();
        assert!(compact.source.is_compact());
        assert_eq!(compact.first_points, local_facts(&fixture.0));
        let dir = crate::test_support::TempDir::new("compact_ordinary_ranges");
        let ordinary = dir.join("ordinary.takm");
        std::fs::write(&ordinary, crate::takm::v2::compact_pair_hybrid(30)).unwrap();
        let two = session_with_ranges(2).open(ordinary.to_str().unwrap(), &cancel).unwrap();
        let three = session_with_ranges(3).open(ordinary.to_str().unwrap(), &cancel).unwrap();
        assert!(two.first_points.is_none() && three.first_points.is_none());
        assert!(!two.source.is_compact() && !three.source.is_compact());
        assert_eq!(verification_data(&two.take), verification_data(&three.take));
    }

    #[test]
    fn compact_server_first_points_fetch_matches_local_reconstruct_input() {
        let (fixture, path) = compact_fixture();
        let cancel = CancelToken::default();
        let mut remote = session_with_ranges(3);
        let loaded = remote.open(&path, &cancel).unwrap();
        let (input, origin) = remote.first_points(&loaded.source, &cancel).unwrap().unwrap();
        let local = crate::takm::first_points(&fixture.0, &std::sync::atomic::AtomicBool::new(false))
            .unwrap().unwrap();
        assert_eq!(origin, local.1);
        assert_eq!(input, local.0);
        let dir = crate::test_support::TempDir::new("compact_first_points_ordinary");
        let ordinary = dir.join("ordinary.takm");
        std::fs::write(&ordinary, crate::takm::v2::compact_pair_hybrid(30)).unwrap();
        let plain = session_with_ranges(3).open(ordinary.to_str().unwrap(), &cancel).unwrap();
        assert_eq!(remote.first_points(&plain.source, &cancel).unwrap(), None);
    }

    #[test]
    fn compact_server_comments_progress_keep_first_points_and_devices() {
        let (fixture, path) = device_fixture();
        let cancel = CancelToken::default();
        let mut remote = session_with_ranges(3);
        let loaded = remote.open(&path, &cancel).unwrap();
        let raw_before = std::fs::read(&fixture.0).unwrap();
        let fixed_len = {
            let file = std::fs::File::open(&fixture.0).unwrap();
            let len = file.metadata().unwrap().len();
            crate::takm::v2::Archive::open(&file, len).unwrap().fixed_len() as usize
        };
        let before_parts = compact_parts_at(&fixture.0);
        let before_first = first_snapshot(&fixture.0);
        let before_take = crate::tak::read_take(&fixture.0).unwrap();
        let appended = remote.append(&loaded.source, &[write_event(1)], &cancel).unwrap();
        assert!(!appended.existing);
        let raw_after = std::fs::read(&fixture.0).unwrap();
        assert_eq!(&raw_after[..fixed_len], &raw_before[..fixed_len], "append keeps fixed body");
        assert!(raw_after.len() > raw_before.len());
        assert_eq!(compact_parts_at(&fixture.0).0, before_parts.0, "append keeps first points");
        let reopened = session_with_ranges(3).open(&path, &cancel).unwrap();
        assert_eq!(crate::comments::parse(std::str::from_utf8(&reopened.comments).unwrap()).events.len(), 1);
        assert_eq!(remote.comment_id_floor(&reopened.source, &cancel).unwrap(), 2);
        assert_eq!(crate::tak::read_take(&fixture.0).unwrap().meta("Progress"), Some("7"));
        {
            let file = std::fs::File::open(&fixture.0).unwrap();
            let archive = crate::takm::v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap();
            let fixed = archive.restore().unwrap();
            let logical = crate::takm::v2_write::Logical::parse(&fixed).unwrap();
            let row = logical.index.streams.iter().find(|row| row.name == "MetaData.dat").unwrap();
            let meta = logical.stream(row);
            crate::tak::metadata::parse_properties(meta).unwrap();
            let patched = crate::tak::metadata::patch_progress(meta, Some(7), Some(18)).unwrap();
            crate::tak::metadata::parse_properties(&patched).unwrap();
        }
        let outcome = remote.write_progress(&reopened.source, Some(7), Some(18), &cancel).unwrap();
        assert!(!outcome.existing);
        let after_take = crate::tak::read_take(&fixture.0).unwrap();
        assert_eq!(after_take.meta("Progress"), Some("18"));
        let after_parts = compact_parts_at(&fixture.0);
        assert!(after_parts.1);
        assert_eq!(after_parts.2, before_parts.2);
        assert_eq!(after_parts.0, before_parts.0, "progress keeps first-points member");
        assert_eq!(after_parts.3, before_parts.3, "progress keeps plates");
        assert_eq!(after_parts.4, before_parts.4, "progress keeps analog");
        assert_eq!(first_snapshot(&fixture.0), before_first);
        assert_eq!(verification_data(&after_take)["marker_samples"], verification_data(&before_take)["marker_samples"]);
        assert_eq!(verification_data(&after_take)["analog_samples"], verification_data(&before_take)["analog_samples"]);
        let stale = session_with_ranges(3).open(&path, &cancel).unwrap();
        let raw = std::fs::read(&fixture.0).unwrap();
        let error = remote.write_progress(&stale.source, Some(7), Some(20), &cancel).unwrap_err();
        assert!(error.contains("source_changed"), "{error}");
        assert_eq!(std::fs::read(&fixture.0).unwrap(), raw);
        let rows = remote.progress_batch(std::slice::from_ref(&path), &cancel).unwrap();
        let row = rows[0].as_ref().unwrap();
        assert_eq!(row.value, None);
        assert!(row.source.is_compact());
        assert_no_parts(&fixture.1, "comments/progress");
    }

    #[test]
    fn compact_server_marker_save_save_as_and_conflict_keep_first_points() {
        let (fixture, path) = compact_fixture();
        let cancel = CancelToken::default();
        let mut remote = session_with_ranges(3);
        let loaded = remote.open(&path, &cancel).unwrap();
        let before_parts = compact_parts_at(&fixture.0);
        let before_first = first_snapshot(&fixture.0);
        let before_header = compact_first_header(&fixture.0);
        let before_take = crate::tak::read_take(&fixture.0).unwrap();
        let mut doc = compact_doc(&fixture.0, &loaded);
        crate::edit::shift_first_sample(&mut doc, 0.125);
        let state = doc.snapshot();
        let saved = remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[write_event(1)], &cancel).unwrap();
        assert!(!saved.existing && saved.path == path);
        let after_parts = compact_parts_at(&fixture.0);
        assert!(after_parts.1);
        assert_eq!(after_parts.2, before_parts.2, "origin stays");
        assert_eq!(after_parts.3, before_parts.3, "marker save keeps plates bytes");
        assert_eq!(after_parts.4, before_parts.4, "marker save keeps analog bytes");
        let after_header = compact_first_header(&fixture.0);
        assert_eq!(after_header.0, before_header.0, "first-point origin byte stays");
        assert_eq!(after_header.1, before_header.1, "F fingerprint stays");
        assert_ne!(after_header.2, before_header.2, "P fingerprint changes");
        assert_eq!(first_snapshot(&fixture.0), before_first, "first points bits stay");
        let after_take = crate::tak::read_take(&fixture.0).unwrap();
        assert_eq!(verification_data(&after_take)["analog_samples"], verification_data(&before_take)["analog_samples"]);
        let reopened = session_with_ranges(3).open(&path, &cancel).unwrap();
        let comments = crate::comments::parse(std::str::from_utf8(&reopened.comments).unwrap());
        assert_eq!(comments.events.len(), 1);
        let mut reopened_doc = compact_doc(&fixture.0, &reopened);
        let uid = state.track_order()[0];
        assert_eq!(reopened_doc.snapshot().track(&uid).unwrap().samples, state.track(&uid).unwrap().samples);
        crate::edit::shift_first_sample(&mut reopened_doc, 0.25);
        let state2 = reopened_doc.snapshot();
        let (nodes, channels) = reopened.edit_streams.serialize(&state2).unwrap();
        let saved2 = remote.save_patch_parts(&reopened.source, &nodes, &channels, &[], &cancel).unwrap();
        assert!(!saved2.existing);
        assert_eq!(first_snapshot(&fixture.0), before_first);
        assert_eq!(compact_parts_at(&fixture.0).3, before_parts.3);
        let current = session_with_ranges(3).open(&path, &cancel).unwrap();
        let mut copy_doc = compact_doc(&fixture.0, &current);
        crate::edit::shift_first_sample(&mut copy_doc, 0.5);
        let copy_state = copy_doc.snapshot();
        let source_raw = std::fs::read(&fixture.0).unwrap();
        let copy = fixture.1.join("copy.takm");
        let copied = remote.save_patch_as(&current.source, &copy_state, &current.edit_streams, &[write_event(2)], copy.to_str().unwrap(), &cancel).unwrap();
        assert!(!copied.existing);
        assert_eq!(copied.path, copy.to_str().unwrap());
        assert_eq!(std::fs::read(&fixture.0).unwrap(), source_raw, "Save As leaves source unchanged");
        let copy_parts = compact_parts_at(&copy);
        assert!(copy_parts.1);
        assert_eq!(copy_parts.2, before_parts.2);
        assert_eq!(copy_parts.3, before_parts.3);
        assert_eq!(copy_parts.4, before_parts.4);
        assert_eq!(first_snapshot(&copy), before_first);
        let copy_open = session_with_ranges(3).open(copy.to_str().unwrap(), &cancel).unwrap();
        assert_eq!(crate::comments::parse(std::str::from_utf8(&copy_open.comments).unwrap()).events.len(), 2);
        let copy_before = std::fs::read(&copy).unwrap();
        let again = remote.save_patch_as(&current.source, &copy_state, &current.edit_streams, &[], copy.to_str().unwrap(), &cancel).unwrap();
        assert!(again.existing);
        assert_eq!(std::fs::read(&copy).unwrap(), copy_before);
        let stale = session_with_ranges(3).open(&path, &cancel).unwrap();
        let mut stale_doc = compact_doc(&fixture.0, &stale);
        crate::edit::shift_first_sample(&mut stale_doc, 0.75);
        let stale_state = stale_doc.snapshot();
        std::fs::OpenOptions::new().append(true).open(&fixture.0).unwrap().write_all(b"changed").unwrap();
        let changed = std::fs::read(&fixture.0).unwrap();
        let error = remote.save_patch(&stale.source, &stale_state, &stale.edit_streams, &[], &cancel).unwrap_err();
        assert!(error.contains("source_changed"), "{error}");
        assert_eq!(std::fs::read(&fixture.0).unwrap(), changed);
        assert_no_parts(&fixture.1, "marker save");
    }

    #[test]
    fn compact_server_unopened_progress_and_edit_target_use_compact_route() {
        let (fixture, path) = device_fixture();
        let cancel = CancelToken::default();
        let mut remote = session_with_ranges(3);
        let plan = remote.edit_target(&path, false, false, &cancel).unwrap();
        assert!(plan.source.is_compact());
        let rows = remote.progress_batch(std::slice::from_ref(&path), &cancel).unwrap();
        let source = rows[0].as_ref().unwrap().source.clone();
        assert!(source.is_compact());
        let before = compact_parts_at(&fixture.0);
        let outcome = remote.write_progress(&source, Some(7), Some(21), &cancel).unwrap();
        assert!(!outcome.existing);
        assert_eq!(crate::tak::read_take(&fixture.0).unwrap().meta("Progress"), Some("21"));
        let after = compact_parts_at(&fixture.0);
        assert_eq!(after.0, before.0);
        assert_eq!(after.3, before.3);
        assert_eq!(after.4, before.4);
        assert_no_parts(&fixture.1, "unopened progress");
    }

    #[test]
    fn compact_server_wrong_slice_and_broken_connection_are_refused() {
        let cancel = CancelToken::default();
        let open_damage = concat!(
            "_original_dispatch = Server.dispatch\n",
            "def _damage(self, request, send_first=None):\n",
            "    header, blocks = _original_dispatch(self, request, send_first)\n",
            "    if request.get('op') == 'open' and blocks:\n",
            "        blocks = list(blocks)\n",
            "        blocks[1] = bytes([blocks[1][0] ^ 1]) + blocks[1][1:]\n",
            "    return header, blocks\n",
            "Server.dispatch = _damage\n"
        );
        {
            let (fixture, path) = compact_fixture();
            let before = std::fs::read(&fixture.0).unwrap();
            let mut remote = session_with_setup(open_damage);
            let error = remote.open(&path, &cancel).err().expect("damaged slice must be refused");
            assert!(error.contains("SHA-256") || error.contains("Invalid"), "{error}");
            assert_eq!(std::fs::read(&fixture.0).unwrap(), before);
        }
        let parts_damage = concat!(
            "_original_dispatch = Server.dispatch\n",
            "def _damage(self, request, send_first=None):\n",
            "    header, blocks = _original_dispatch(self, request, send_first)\n",
            "    if request.get('op') == 'compact_parts' and len(blocks) > 1:\n",
            "        blocks = list(blocks)\n",
            "        blocks[1] = bytes([blocks[1][0] ^ 1]) + blocks[1][1:]\n",
            "    return header, blocks\n",
            "Server.dispatch = _damage\n"
        );
        {
            let (fixture, path) = compact_fixture();
            let before = std::fs::read(&fixture.0).unwrap();
            let mut remote = session_with_setup(parts_damage);
            let loaded = remote.open(&path, &cancel).unwrap();
            let mut doc = compact_doc(&fixture.0, &loaded);
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            let error = remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[], &cancel).unwrap_err();
            assert!(error.contains("Invalid compact slice from server") || error.contains("SHA-256"), "{error}");
            assert_eq!(std::fs::read(&fixture.0).unwrap(), before);
            assert_no_parts(&fixture.1, "wrong slice save");
        }
        for (step, code) in [
            ("compact_parts", "raise BrokenPipeError('lost at parts')"),
            ("compact_begin", "raise BrokenPipeError('lost at begin')"),
            ("compact_chunk", "raise BrokenPipeError('lost at chunk')"),
            ("compact_save", "raise BrokenPipeError('lost at save')"),
        ] {
            let setup = format!(
                "_original_dispatch = Server.dispatch\ndef _fail(self, request, send_first=None):\n    if request.get('op') == '{step}':\n        {code}\n    return _original_dispatch(self, request, send_first)\nServer.dispatch = _fail\n"
            );
            let (fixture, path) = compact_fixture();
            let before = std::fs::read(&fixture.0).unwrap();
            let mut remote = session_with_setup(&setup);
            let loaded = remote.open(&path, &cancel).unwrap();
            let mut doc = compact_doc(&fixture.0, &loaded);
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            let error = remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[], &cancel).unwrap_err();
            assert!(!error.is_empty(), "{step}");
            assert_eq!(std::fs::read(&fixture.0).unwrap(), before, "{step} must leave file unchanged");
            assert_no_parts(&fixture.1, step);
        }
        let lost = "_original_dispatch = Server.dispatch\ndef _drop(self, request, send_first=None):\n    header, blocks = _original_dispatch(self, request, send_first)\n    if request.get('op') == 'compact_save':\n        os._exit(0)\n    return header, blocks\nServer.dispatch = _drop\n";
        let (fixture, path) = compact_fixture();
        let before = std::fs::read(&fixture.0).unwrap();
        let before_first = first_snapshot(&fixture.0);
        let mut remote = session_with_setup(lost);
        let loaded = remote.open(&path, &cancel).unwrap();
        let mut doc = compact_doc(&fixture.0, &loaded);
        crate::edit::shift_first_sample(&mut doc, 0.125);
        let state = doc.snapshot();
        let (nodes, channels) = loaded.edit_streams.serialize(&state).unwrap();
        match remote.submit_patch(&loaded.source, Some((&nodes, &channels)), &[], &cancel) {
            Ok(Err(error)) => assert!(!error.is_empty()),
            other => panic!("expected lost reply after publication, got {other:?}"),
        }
        assert_ne!(std::fs::read(&fixture.0).unwrap(), before);
        assert_eq!(first_snapshot(&fixture.0), before_first);
        assert_no_parts(&fixture.1, "lost reply");
    }

    fn long_tak(frames: u32) -> Vec<u8> {
        use crate::edit::reconstruct::fixture;
        let tracks = vec![
            fixture::track("LASI", 100, Some(fixture::ASSET), 1, fixture::frames(0..=frames - 1, 10.0)),
            fixture::track("OLD1", 101, Some(fixture::GROUP), 0, fixture::frames(0..=frames - 1, 20.0)),
            fixture::track("Unlabeled 7", 102, None, 0, fixture::frames(0..=frames - 1, 30.0)),
        ];
        fixture::build_tak(100.0, 0, frames - 1, true,
            &[("OpenSet", fixture::GROUP, &[("OLD1", 1), ("OLD2", 2)])], &tracks, true)
    }

    #[test]
    fn compact_server_6000_frame_bytes_old_and_new() {
        let dir = crate::test_support::TempDir::new("compact_bytes_6000");
        let raw = long_tak(6000);
        let mut legacy = Vec::new();
        crate::takm::write(&mut legacy, &raw, "long.tak", "test").unwrap();
        let ordinary = dir.join("ordinary.takm");
        let mut file = std::fs::File::create(&ordinary).unwrap();
        crate::takm::write_v2_from_v1(&mut file, &legacy).unwrap();
        drop(file);
        let compact = dir.join("compact.takm");
        let compact_bytes = crate::takm::v2::compact_from_hybrid(
            &std::fs::read(&ordinary).unwrap(), crate::takm::FirstPointsOrigin::Imported,
        ).unwrap();
        std::fs::write(&compact, compact_bytes).unwrap();
        let mut measures = [0u64; 4];
        for (index, path) in [&ordinary, &compact].into_iter().enumerate() {
            let cancel = CancelToken::default();
            let mut session = RemoteSession::local_for_test("");
            let before_open = session.received_bytes();
            let mut loaded = session.open_staged(path.to_str().unwrap(), None, &cancel, |_| {}).unwrap();
            session.read_initial_analog(&mut loaded, &cancel).unwrap();
            session.read_lazy_analog(&mut loaded, &cancel).unwrap();
            measures[index * 2] = session.received_bytes() - before_open;
            let (prepared, _) = loaded.edit_streams.prepare(path, loaded.take.file_size as usize).unwrap();
            let mut doc = crate::edit::EditDocument::unloaded(path.clone());
            doc.install_prepared(doc.revision(), prepared).unwrap();
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            let before_save = session.sent_bytes();
            let saved = session.save_patch(&loaded.source, &state, &loaded.edit_streams, &[], &cancel);
            measures[index * 2 + 1] = session.sent_bytes() - before_save;
            if index == 1 {
                saved.unwrap();
            } else if let Err(error) = saved {
                eprintln!("6000-frame ordinary save stopped after upload: {error}");
            }
        }
        eprintln!("6000-frame bytes sent: ordinary open={} save={}; compact open={} save={}",
            measures[0], measures[1], measures[2], measures[3]);
    }

    #[test]
    fn compact_server_marker_save_keeps_torn_tail() {
        let (fixture, path) = compact_fixture();
        let cancel = CancelToken::default();
        let raw = std::fs::read(&fixture.0).unwrap();
        let file = std::fs::File::open(&fixture.0).unwrap();
        let archive = crate::takm::v2::Archive::open(&file, raw.len() as u64).unwrap();
        let append_at = archive.journal().unwrap().append_offset as usize;
        let comments_at = archive.fixed_len() as usize + 1024;
        drop(file);
        crate::takm::append_events(&fixture.0, &[write_event(1)]).unwrap();
        let appended = std::fs::read(&fixture.0).unwrap();
        assert!(appended.len() > append_at + 512 + 10);
        let torn = appended[append_at..append_at + 522].to_vec();
        std::fs::write(&fixture.0, &appended[..append_at + 512 + 10]).unwrap();
        let mut remote = session_with_ranges(3);
        let loaded = remote.open(&path, &cancel).unwrap();
        let mut doc = compact_doc(&fixture.0, &loaded);
        crate::edit::shift_first_sample(&mut doc, 0.125);
        let state = doc.snapshot();
        let saved = remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[], &cancel);
        assert!(saved.is_ok(), "server compact marker save must keep a torn Comment tail like local save: {saved:?}");
        crate::takm::verify_fixed(&fixture.0).unwrap();
        let bytes = std::fs::read(&fixture.0).unwrap();
        let file = std::fs::File::open(&fixture.0).unwrap();
        let archive = crate::takm::v2::Archive::open(&file, bytes.len() as u64).unwrap();
        let new_append_at = archive.journal().unwrap().append_offset as usize;
        let new_comments_at = archive.fixed_len() as usize + 1024;
        assert_eq!(&bytes[new_comments_at..new_append_at], &appended[comments_at..append_at], "base Comment member stays");
        assert_eq!(&bytes[new_append_at..], &torn, "torn suffix stays byte for byte");
        let reopened = session_with_ranges(3).open(&path, &cancel).unwrap();
        let reopened_doc = compact_doc(&fixture.0, &reopened);
        let uid = state.track_order()[0];
        assert_eq!(reopened_doc.snapshot().track(&uid).unwrap().samples, state.track(&uid).unwrap().samples);

        let (fixture, path) = compact_fixture();
        let raw = std::fs::read(&fixture.0).unwrap();
        let file = std::fs::File::open(&fixture.0).unwrap();
        let archive = crate::takm::v2::Archive::open(&file, raw.len() as u64).unwrap();
        let append_at = archive.journal().unwrap().append_offset as usize;
        drop(file);
        crate::takm::append_events(&fixture.0, &[write_event(1)]).unwrap();
        let appended = std::fs::read(&fixture.0).unwrap();
        std::fs::write(&fixture.0, &appended[..append_at + 512 + 10]).unwrap();
        let mut remote = session_with_ranges(3);
        let loaded = remote.open(&path, &cancel).unwrap();
        let mut doc = compact_doc(&fixture.0, &loaded);
        crate::edit::shift_first_sample(&mut doc, 0.125);
        let state = doc.snapshot();
        let saved = remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[write_event(2)], &cancel);
        assert!(saved.is_ok(), "compact marker save with Comment events replaces a torn tail: {saved:?}");
        crate::takm::verify_fixed(&fixture.0).unwrap();
        let bytes = std::fs::read(&fixture.0).unwrap();
        let file = std::fs::File::open(&fixture.0).unwrap();
        let archive = crate::takm::v2::Archive::open(&file, bytes.len() as u64).unwrap();
        assert!(!archive.journal().unwrap().cut, "events write a complete Comment tail");
        let reopened = session_with_ranges(3).open(&path, &cancel).unwrap();
        assert_eq!(crate::comments::parse(std::str::from_utf8(&reopened.comments).unwrap()).events.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn server_saves_keep_file_rights() {
        use std::os::unix::fs::PermissionsExt;
        let cancel = CancelToken::default();
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let set = |path: &std::path::Path, bits: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
        };
        {
            let (fixture, path) = compact_fixture();
            set(&fixture.0, 0o640);
            let mut remote = session_with_ranges(3);
            let loaded = remote.open(&path, &cancel).unwrap();
            let mut doc = compact_doc(&fixture.0, &loaded);
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[], &cancel).unwrap();
            assert_eq!(mode(&fixture.0), 0o640, "compact marker save keeps file rights");
        }
        {
            let (fixture, path) = compact_fixture();
            set(&fixture.0, 0o640);
            let mut recording = crate::takm::actions::Recording::open(&fixture.0).unwrap();
            recording.finish(0, 5, b"{}\n").unwrap();
            let recording_id = recording.id().to_owned();
            drop(recording);
            assert_eq!(mode(&fixture.0), 0o640, "recording save keeps file rights");
            let mut remote = session_with_ranges(3);
            let loaded = remote.open(&path, &cancel).unwrap();
            let mut doc = compact_doc(&fixture.0, &loaded);
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[write_event(1)], &cancel).unwrap();
            assert_eq!(mode(&fixture.0), 0o640, "compact Comment and recording save keeps file rights");
            assert_eq!(crate::takm::actions::read(&fixture.0, &recording_id).unwrap(), b"{}\n");
        }
        {
            let fixture = Fixture::new(true);
            set(&fixture.0, 0o640);
            let mut remote = session();
            let loaded = remote.open(fixture.0.to_str().unwrap(), &cancel).unwrap();
            let (prepared, _) = loaded.edit_streams.prepare(&fixture.0, loaded.take.file_size as usize).unwrap();
            let mut doc = crate::edit::EditDocument::unloaded(fixture.0.clone());
            doc.install_prepared(doc.revision(), prepared).unwrap();
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[], &cancel).unwrap();
            assert_eq!(mode(&fixture.0), 0o640, "ordinary marker save keeps file rights");
        }
        {
            let fixture = Fixture::new(true);
            set(&fixture.0, 0o640);
            let mut remote = session();
            let loaded = remote.open(fixture.0.to_str().unwrap(), &cancel).unwrap();
            let (prepared, _) = loaded.edit_streams.prepare(&fixture.0, loaded.take.file_size as usize).unwrap();
            let mut doc = crate::edit::EditDocument::unloaded(fixture.0.clone());
            doc.install_prepared(doc.revision(), prepared).unwrap();
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[write_event(1)], &cancel).unwrap();
            assert_eq!(mode(&fixture.0), 0o640, "ordinary save with Comments keeps file rights");
        }
        {
            let fixture = Fixture::new(false);
            set(&fixture.0, 0o640);
            let mut remote = session();
            let loaded = remote.open(fixture.0.to_str().unwrap(), &cancel).unwrap();
            let outcome = remote.convert(&loaded.source, &cancel).unwrap();
            assert_eq!(mode(std::path::Path::new(&outcome.path)), 0o600, "conversion keeps ordinary new-file rights");
        }
    }

    #[test]
    fn compact_server_append_returns_compact_source() {
        let cancel = CancelToken::default();
        {
            let (fixture, path) = compact_fixture();
            let mut remote = session_with_ranges(3);
            let loaded = remote.open(&path, &cancel).unwrap();
            let appended = remote.append(&loaded.source, &[write_event(1)], &cancel).unwrap();
            let progress = remote.write_progress(&appended.source, Some(7), Some(18), &cancel);
            assert!(progress.is_ok(), "progress after append uses the compact route: {progress:?}");
            assert!(appended.source.is_compact(), "append response keeps compact source facts");
            assert_eq!(crate::tak::read_take(&fixture.0).unwrap().meta("Progress"), Some("18"));
        }
        {
            let (fixture, path) = compact_fixture();
            let mut remote = session_with_ranges(3);
            let loaded = remote.open(&path, &cancel).unwrap();
            let mut doc = compact_doc(&fixture.0, &loaded);
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            let appended = remote.append(&loaded.source, &[write_event(1)], &cancel).unwrap();
            let saved = remote.save_patch(&appended.source, &state, &loaded.edit_streams, &[], &cancel);
            assert!(saved.is_ok(), "marker save after append uses the compact route: {saved:?}");
        }
    }
}

/// These tests exercise session decoding and failures without running SSH or Python.
#[cfg(test)]
mod fake_tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    type Frame = (Value, Vec<Vec<u8>>);
    struct FakeConnection {
        replies: VecDeque<Result<Frame>>,
        requests: Arc<Mutex<Vec<Value>>>,
    }
    impl transport::Connection for FakeConnection {
        fn request(&mut self, request: Value, cancel: &CancelToken) -> Result<Frame> {
            if cancel.is_cancelled() {
                return Err("SSH request cancelled".into());
            }
            self.requests.lock().unwrap().push(request);
            self.replies.pop_front().expect("unexpected remote request")
        }
    }
    fn session(replies: Vec<Result<Frame>>) -> (RemoteSession, Arc<Mutex<Vec<Value>>>) {
        let requests = Arc::new(Mutex::new(Vec::new()));
        (
            RemoteSession {
                host: "lab_server".into(),
                python_command: "python3".into(),
                progressive: false,
                first_pose: false,
                motion_codecs: false,
                archive_writes: false,
            archive_ranges: 3,
                read_observer: None,
                config: RemoteConfig::default(),
                transport: Box::new(FakeConnection {
                    replies: replies.into(),
                    requests: requests.clone(),
                }),
            },
            requests,
        )
    }
    fn identity() -> Value {
        json!([1, 2, 1000, 4, 5, 1, 2, 1000, 4, 5])
    }

    #[test]
    fn interrupted_upload_never_requests_publication_and_lost_reply_never_retries() {
        let cancel = CancelToken::default();
        for final_sent in [false, true] {
            let mut replies = vec![Ok((json!({"identity": identity()}), vec![])), Ok((json!({}), vec![]))];
            if final_sent {
                replies.extend([Ok((json!({}), vec![])), Ok((json!({}), vec![]))]);
            }
            replies.push(Err("lost".into()));
            let (mut remote, requests) = session(replies);
            let source = remote.stat("walk.takm", &cancel).unwrap();
            let result = remote.submit_patch(&source, Some((b"nodes", b"channels")), &[], &cancel);
            if final_sent {
                assert_eq!(result.unwrap().unwrap_err(), "lost");
            } else {
                assert_eq!(result.unwrap_err(), "lost");
            }
            let calls = requests.lock().unwrap();
            assert_eq!(calls.iter().filter(|r| r["op"] == "takm_save_patch").count(), final_sent as usize);
            if final_sent { assert_eq!(calls.last().unwrap()["verify_published"], true); }
            assert!(calls.iter().all(|r| r["path"] == "walk.takm"));
        }
    }

    #[test]
    fn fake_transport_keeps_listing_and_progress_separate_and_validates_response() {
        let listed = json!({"entries": [{"path":"test.takm"}]});
        let batch = json!({"rows": [{"value":7,"identity":identity()}, null]});
        let written = json!({"path":"test.takm","identity":identity(),"source_bytes":1000,
                            "output_bytes":1000,"fixed_len":950,"existing":false,"verified":true});
        let (mut session, requests) = session(vec![
            Ok((listed.clone(), vec![])), Ok((batch, vec![])), Ok((written, vec![]))
        ]);
        let cancel = CancelToken::default();
        let start = std::time::Instant::now();
        assert_eq!(session.list(".", &cancel).unwrap(), listed);
        let list_us = start.elapsed().as_micros();
        let rows = session.progress_batch(&["test.takm".into(), "missing.tak".into()], &cancel).unwrap();
        assert_eq!(rows[0].as_ref().unwrap().value, Some(7));
        assert!(rows[1].is_none());
        session.write_progress(&rows[0].as_ref().unwrap().source, Some(7), Some(2), &cancel).unwrap();
        let requests = requests.lock().unwrap();
        assert_eq!(requests[0]["op"], "list");
        assert!(!requests[0].as_object().unwrap().contains_key("progress"));
        assert_eq!(requests[1]["op"], "progress_batch");
        assert_eq!(requests[2]["op"], "takm_progress");
        assert_eq!(requests[2]["before"], 7);
        assert_eq!(requests[2]["after"], 2);
        println!("Fake transport listing returned in {list_us} µs with one list request before progress");
    }

    #[test]
    fn idle_liveness_check_sends_no_request() {
        let (mut session, requests) = session(vec![]);
        assert!(session.is_alive());
        assert!(requests.lock().unwrap().is_empty());
    }

    fn sample_frames(comments: &[u8]) -> (Frame, Frame, Take) {
        let bytes = crate::sample_tak::sample_tak_with_devices();
        let container = crate::tak::container::Container::parse(&bytes).unwrap();
        let nodes = container.read_named(&["Nodes.dat"]).unwrap().remove(0).1;
        let meta = container.read_named(&["MetaData.dat"]).unwrap().remove(0).1;
        let channels = container.read_named(&["Channels.dat"]).unwrap().remove(0).1;
        let records = crate::tak::channels::iter_channel_inventory(&channels).unwrap();
        let order: Vec<_> = records
            .iter()
            .map(|r| r.name.starts_with("AnalogChannel"))
            .collect();
        let selected = |analog: bool| {
            let count = order.iter().filter(|v| **v == analog).count() as u32;
            let mut result = crate::tak::channels::CHANNELS_HEADER.to_vec();
            result.extend(count.to_le_bytes());
            for (record, is_analog) in records.iter().zip(&order) {
                if *is_analog == analog {
                    result.extend_from_slice(&channels[record.start..record.end]);
                }
            }
            result
        };
        let take = crate::tak::decode_streams(
            Path::new("sample.tak"),
            bytes.len(),
            &nodes,
            &channels,
            &meta,
        )
        .unwrap();
        let open = (
            json!({"identity":identity(),"file_size":bytes.len(),"has_analog":true,"channel_order":order}),
            vec![nodes, meta, selected(false), comments.to_vec()],
        );
        let analog = (json!({"identity":identity()}), vec![selected(true)]);
        (open, analog, take)
    }

    #[test]
    fn markers_arrive_before_analog_and_takm_comment_tail_is_preserved() {
        let tail = "Time,Comment\r\n1,한글\r\ncut".as_bytes();
        let (open, analog, mut expected) = sample_frames(tail);
        let (mut session, requests) = session(vec![Ok(open), Ok(analog)]);
        let mut loaded = session
            .open("/연구/sample.takm", &CancelToken::default())
            .unwrap();
        assert!(loaded.take.analog.is_empty());
        assert!(loaded.analog_pending());
        assert_eq!(loaded.comments, tail);
        assert_eq!(loaded.source.host, "lab_server");
        assert_eq!(loaded.source.path, "/연구/sample.takm");
        expected.path = loaded.take.path.clone();
        let full_analog = std::mem::take(&mut expected.analog);
        assert_eq!(
            verification_data(&loaded.take),
            verification_data(&expected)
        );
        assert_eq!(requests.lock().unwrap().len(), 1);
        session
            .read_analog(&mut loaded, &CancelToken::default())
            .unwrap();
        assert!(!loaded.analog_pending());
        assert_eq!(loaded.comments, tail);
        expected.analog = full_analog;
        assert_eq!(
            verification_data(&loaded.take),
            verification_data(&expected)
        );
        let requests = requests.lock().unwrap();
        assert_eq!(requests[0]["op"], "open");
        assert_eq!(requests[1]["op"], "analog");
        assert_eq!(requests[1]["expected_identity"], identity());
    }

    fn selective_frames() -> (Frame, Frame, Frame, Take) {
        let (mut open, full, expected) = sample_frames(b"tail");
        let records = crate::tak::channels::iter_channel_inventory(&full.1[0]).unwrap();
        let selected = |wanted: Option<usize>| {
            let mut bytes = crate::tak::channels::CHANNELS_HEADER.to_vec();
            bytes.extend((records.len() as u32).to_le_bytes());
            let mut device = usize::MAX;
            for record in &records {
                if record.name == "AnalogChannel0" { device = device.wrapping_add(1); }
                if wanted == Some(device) {
                    bytes.extend_from_slice(&full.1[0][record.start..record.end]);
                } else {
                    bytes.extend_from_slice(&full.1[0][record.start..record.data_start - 4]);
                    bytes.extend(0u32.to_le_bytes());
                }
            }
            bytes
        };
        open.0["device_types"] = json!([2, 1]);
        open.0["plate_devices"] = json!([0]);
        open.1.push(selected(None));
        let plate = (json!({"identity":identity()}), vec![selected(Some(0))]);
        let emg = (json!({"identity":identity()}), vec![selected(Some(1))]);
        (open, plate, emg, expected)
    }

    #[test]
    fn plate_reply_with_reversed_device_ids_cannot_replace_initial_channels() {
        let (mut open, mut reply, _, _) = selective_frames();
        // Two devices with identical headers except for their owner. Only A has samples.
        let pair = |bytes: &[u8], order: [u8; 2], with_samples: bool| {
            let rows = crate::tak::channels::iter_channel_inventory(bytes).unwrap();
            let mut out = crate::tak::channels::CHANNELS_HEADER.to_vec();
            out.extend(12u32.to_le_bytes());
            for uid in order {
                for row in &rows[..6] {
                    out.extend(&bytes[row.start..row.default_start - 16]);
                    out.extend([uid; 16]);
                    if with_samples && uid == 9 {
                        out.extend(&bytes[row.default_start..row.end]);
                    } else {
                        out.extend(&bytes[row.default_start..row.data_start - 4]);
                        out.extend(0u32.to_le_bytes());
                    }
                }
            }
            out
        };
        open.0["channel_order"].as_array_mut().unwrap().extend((0..4).map(|_| json!(true)));
        open.1[4] = pair(&open.1[4], [9, 10], false);
        reply.1[0] = pair(&reply.1[0], [10, 9], true);
        for full in [false, true] {
            let (mut session, _) = session(vec![Ok(open.clone()), Ok(reply.clone())]);
            let cancel = CancelToken::default();
            let mut loaded = session.open("/data/record.takm", &cancel).unwrap();
            let result = if full { session.read_analog(&mut loaded, &cancel) }
                else { session.read_initial_analog(&mut loaded, &cancel) };
            assert!(result.unwrap_err().contains("device manifest"));
            assert!(loaded.take.analog.iter().flat_map(|d| &d.channels).all(|c| c.frames.is_empty()));
            assert!(loaded.initial_analog_pending());
        }
    }

    #[test]
    fn selective_stages_request_emg_once_on_access_and_preserve_full_parity() {
        let (open, plate, emg, mut expected) = selective_frames();
        let (mut session, requests) = session(vec![Ok(open), Ok(plate), Ok(emg)]);
        let cancel = CancelToken::default();
        let mut loaded = session.open("/data/record.takm", &cancel).unwrap();
        assert_eq!(loaded.plate_devices(), Some([0].as_slice()));
        assert!(loaded.initial_analog_pending() && loaded.lazy_analog_pending());
        assert!(loaded.take.analog.iter().flat_map(|d| &d.channels).all(|c| c.frames.is_empty()));
        assert_eq!(requests.lock().unwrap().len(), 1);
        session.read_initial_analog(&mut loaded, &cancel).unwrap();
        session.read_initial_analog(&mut loaded, &cancel).unwrap();
        assert!(!loaded.initial_analog_pending());
        assert!(loaded.lazy_analog_pending());
        assert!(!loaded.take.analog[0].channels[0].frames.is_empty());
        assert!(loaded.take.analog[1].channels[0].frames.is_empty());
        assert_eq!(requests.lock().unwrap().len(), 2, "startup must never request EMG");
        session.read_lazy_analog(&mut loaded, &cancel).unwrap();
        session.read_lazy_analog(&mut loaded, &cancel).unwrap();
        expected.path = loaded.take.path.clone();
        assert_eq!(verification_data(&loaded.take), verification_data(&expected));
        assert!(!loaded.analog_pending());
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3, "only one request is sent for explicit EMG access");
        assert_eq!(requests[1]["selection"], "forceplates");
        assert_eq!(requests[2]["selection"], "non_forceplates");
    }

    #[test]
    fn selective_failed_or_cancelled_emg_keeps_loaded_plate_samples() {
        for error in ["SSH pipe closed unexpectedly", "source_changed: changed"] {
            let (open, plate, _, _) = selective_frames();
            let (mut session, _) = session(vec![Ok(open), Ok(plate), Err(error.into())]);
            let cancel = CancelToken::default();
            let mut loaded = session.open("/data/record.takm", &cancel).unwrap();
            session.read_initial_analog(&mut loaded, &cancel).unwrap();
            let before = verification_data(&loaded.take);
            assert!(session.read_lazy_analog(&mut loaded, &cancel).is_err());
            assert_eq!(verification_data(&loaded.take), before);
            let cancelled = CancelToken::default();
            cancelled.cancel();
            assert!(session.read_lazy_analog(&mut loaded, &cancelled).is_err());
            assert_eq!(verification_data(&loaded.take), before);
        }
    }

    #[test]
    fn selective_bad_frames_or_missing_manifest_return_failure_without_replacing_samples() {
        for bad_frames in [false, true] {
            let (open, plate, mut emg, _) = selective_frames();
            if bad_frames {
                let records = crate::tak::channels::iter_channel_inventory(&emg.1[0]).unwrap();
                let record = records.iter().find(|r| r.n_samples > 1).unwrap();
                let second = record.data_start + 4 + 4 * record.dim();
                emg.1[0][second..second + 4].copy_from_slice(&0u32.to_le_bytes());
            } else {
                emg.1[0] = crate::tak::channels::CHANNELS_HEADER.to_vec();
                emg.1[0].extend(0u32.to_le_bytes());
            }
            let (mut session, _) = session(vec![Ok(open), Ok(plate), Ok(emg)]);
            let cancel = CancelToken::default();
            let mut loaded = session.open("/data/record.takm", &cancel).unwrap();
            session.read_initial_analog(&mut loaded, &cancel).unwrap();
            let before = verification_data(&loaded.take);
            let error = session.read_lazy_analog(&mut loaded, &cancel).unwrap_err();
            assert!(error.contains("Selective analog"), "{error}");
            assert!(loaded.lazy_analog_pending());
            assert_eq!(verification_data(&loaded.take), before);
        }
    }

    #[test]
    fn failed_or_cancelled_analog_keeps_complete_markers_and_comments() {
        let (open, _, _) = sample_frames(b"comment tail");
        for error in [
            "SSH pipe closed unexpectedly",
            "source_changed: changed",
            "SSH request timed out",
        ] {
            let (mut session, _) = session(vec![Ok(open.clone()), Err(error.into())]);
            let mut loaded = session
                .open("/sample.takm", &CancelToken::default())
                .unwrap();
            let before = verification_data(&loaded.take);
            assert!(session
                .read_analog(&mut loaded, &CancelToken::default())
                .is_err());
            assert_eq!(verification_data(&loaded.take), before);
            assert_eq!(loaded.comments, b"comment tail");
            assert!(loaded.analog_pending());
        }
        let (mut session, requests) = session(vec![Ok(open)]);
        let mut loaded = session
            .open("/sample.takm", &CancelToken::default())
            .unwrap();
        let token = CancelToken::default();
        token.cancel();
        assert!(session
            .read_analog(&mut loaded, &token)
            .unwrap_err()
            .contains("cancelled"));
        assert!(loaded.analog_pending());
        assert_eq!(requests.lock().unwrap().len(), 1);
    }

    #[test]
    fn wrong_identity_or_truncated_analog_never_replaces_loaded_data() {
        let (open, analog, _) = sample_frames(b"tail");
        let mut wrong_identity = analog.clone();
        wrong_identity.0["identity"][0] = json!(9);
        let mut truncated = analog;
        truncated.1[0].pop();
        for reply in [wrong_identity, truncated] {
            let (mut session, _) = session(vec![Ok(open.clone()), Ok(reply)]);
            let mut loaded = session
                .open("/sample.takm", &CancelToken::default())
                .unwrap();
            let before = verification_data(&loaded.take);
            assert!(session
                .read_analog(&mut loaded, &CancelToken::default())
                .is_err());
            assert_eq!(verification_data(&loaded.take), before);
            assert!(loaded.analog_pending());
        }
    }

    #[test]
    fn list_keeps_the_remote_path_as_data_and_needs_no_local_path() {
        let path = "/연구/a'; $(ignored)";
        let reply = json!({"ok":true,"lengths":[],"path":path,"entries":[{"directory":false,"name":"take.takm","path":"/연구/take.takm","size":10}],"truncated":false});
        let (mut session, requests) = session(vec![Ok((reply.clone(), vec![]))]);
        assert_eq!(session.list(path, &CancelToken::default()).unwrap(), reply);
        assert_eq!(requests.lock().unwrap()[0]["path"], path);
    }

    #[test]
    fn malformed_open_inventory_is_rejected_before_publishing_a_take() {
        let (open, _, _) = sample_frames(b"");
        let mut bad_identity = open.clone();
        bad_identity.0["identity"] = json!([1]);
        let mut bad_order = open.clone();
        bad_order.0["channel_order"] = json!([]);
        let mut missing_block = open;
        missing_block.1.pop();
        for reply in [bad_identity, bad_order, missing_block] {
            let (mut session, _) = session(vec![Ok(reply)]);
            assert!(session
                .open("/sample.tak", &CancelToken::default())
                .is_err());
        }
    }

    #[test]
    fn compact_archive_stage_refuses_damaged_slice_before_publishing() {
        let dir = crate::test_support::TempDir::new("remote_compact_stage");
        let path = dir.join("compact.takm");
        std::fs::write(&path, crate::takm::v2::compact_pair_archive(30)).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let size = file.metadata().unwrap().len();
        let archive = crate::takm::v2::Archive::open(&file, size).unwrap();
        let catalog = archive.catalog_bytes().to_vec();
        let mut manifest = archive.member("manifest").unwrap();
        manifest[0] ^= 1;
        let presence = archive.member("presence").unwrap();
        let first = archive.member("first").unwrap();
        let tail = archive.journal().unwrap().bytes;
        let fixed_len = archive.fixed_len();
        let identity = json!([1, 2, size, 4, 5, 1, 2, size, 4, 5]);
        let header = json!({"archive_stage":"first", "identity":identity,
            "file_size":size, "fixed_len":fixed_len});
        let (mut remote, requests) = session(vec![]);
        let cancel = CancelToken::default();
        let mut shown = 0usize;
        let error = match remote.finish_archive_open(
            "/compact.takm", header,
            vec![catalog, manifest, presence, tail, first],
            &cancel, Some(&mut |_| shown += 1),
        ) {
            Err(error) => error,
            Ok(_) => panic!("damaged compact slice must be refused"),
        };
        assert!(error.contains("SHA-256") || error.contains("Invalid"), "{error}");
        assert_eq!(shown, 0, "no stage may be published");
        assert!(requests.lock().unwrap().is_empty(), "no remote request after the local refusal");
    }

}
