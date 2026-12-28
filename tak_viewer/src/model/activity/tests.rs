use super::*;
use reader::{Reader, resolve};
use tak_core::tak::{AnalogChannel, AnalogDevice, DeviceSampling};

fn input() -> ViewData {
    let mut take = crate::model::views::sample_take("activity.takm", &[]);
    take.start_frame = 20;
    take.end_frame = 319;
    let frames: Vec<u32> = (20..=319).filter(|&i| i != 120).collect();
    let values: Vec<f32> = frames.iter().flat_map(|_| [0.; 16]).collect();
    take.analog.push(AnalogDevice { channels: vec![AnalogChannel {
        name: "input".into(), kind: "Analog".into(), dim: 16, frames: frames.into(), values: values.into(),
    }] });
    take.device_names.push(Some("device".into()));
    take.device_sampling.push(Some(DeviceSampling { rate_hz: 1000., samples_per_frame: 10 }));
    ViewData::build(take)
}

fn row(side: &str) -> Assignment {
    Assignment { channel: 0, structure_id: format!("soleus_{side}") }
}

#[test]
fn activity_person_override_does_not_reassign_another_device_or_subject() {
    let data = input();
    let signature = DeviceSignature::of(&data, 0).unwrap();
    let mut saved = Bindings::default();
    saved.save(signature.clone(), None, vec![row("r")]).unwrap();
    saved.save(signature.clone(), Some("second"), vec![row("l")]).unwrap();
    let mut saved: Bindings = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
    assert_eq!(saved.get(&signature, Some("first")), [row("r")]);
    assert_eq!(saved.get(&signature, Some("second")), [row("l")]);
    assert_eq!(saved.get(&signature, Some("other")), [row("r")]);
    saved.save(signature.clone(), Some("second"), vec![]).unwrap();
    assert!(saved.get(&signature, Some("second")).is_empty());
    assert!(saved.save(signature.clone(), None, vec![row("r"), row("l")]).is_err());
    let mut changed = signature;
    changed.channels[0].slots += 1;
    assert!(saved.get(&changed, None).is_empty());
    let mut duplicate = data.take.clone();
    duplicate.analog.push(duplicate.analog[0].clone());
    duplicate.device_names.push(duplicate.device_names[0].clone());
    duplicate.device_sampling.push(duplicate.device_sampling[0]);
    // Two devices alike in everything: nobody can say which one the rows mean, so none of them has a value.
    let rows = resolve(&ViewData::build(duplicate), &saved, None).unwrap();
    assert!(rows.len() == 2 && rows.values().all(|r| r.twice));
}

fn electrodes(rows: &[(usize, &str)]) -> Vec<Assignment> {
    rows.iter().map(|(channel, id)| Assignment { channel: *channel, structure_id: id.to_string() }).collect()
}

fn box_of(channels: usize) -> DeviceSignature {
    DeviceSignature { name: "Box".into(), channels: (0..channels).map(|i| ChannelSignature {
        name: format!("AnalogChannel{i}"), kind: "Analog".into(), dim: 1, slots: 10, rate_millihz: 1_000_000 }).collect() }
}

#[test]
fn a_person_keeps_only_the_rows_that_differ() {
    let device = box_of(4);
    let mut saved = Bindings::default();
    let mut save = |saved: &mut Bindings, who, rows| saved.save(device.clone(), who, electrodes(rows)).unwrap();
    save(&mut saved, None, &[(0, "soleus_r"), (1, "tibialis_anterior_r"), (2, "gluteus_maximus_r")]);
    // One side and one electrode less for this person.
    save(&mut saved, Some("BB"), &[(0, "soleus_l"), (1, "tibialis_anterior_r")]);
    assert_eq!(saved.own(&device, "BB").unwrap(), &BTreeMap::from([(0, Some("soleus_l".into())), (2, None)]));
    // Everyone's table changes: the rows of their own stay, all others follow.
    save(&mut saved, None, &[(0, "soleus_r"), (1, "rectus_femoris_r"), (2, "gluteus_maximus_l"), (3, "vastus_lateralis_r")]);
    assert_eq!(saved.get(&device, Some("BB")), electrodes(&[(0, "soleus_l"), (1, "rectus_femoris_r"), (3, "vastus_lateralis_r")]));
    assert_eq!(saved.get(&device, Some("CC")), saved.get(&device, None));
    assert_eq!(saved.people(&device).collect::<Vec<_>>(), ["BB"]);
    // Everyone goes to this person's side and back: the row is still theirs.
    save(&mut saved, None, &[(0, "soleus_l")]);
    save(&mut saved, None, &[(0, "soleus_r")]);
    assert_eq!(saved.get(&device, Some("BB")), electrodes(&[(0, "soleus_l")]));
    // Set by hand to what everyone has, it follows again.
    save(&mut saved, Some("BB"), &[(0, "soleus_r")]);
    assert_eq!(saved.own(&device, "BB").unwrap(), &BTreeMap::from([(2, None)]));
    saved.follow(&device, "BB");
    assert_eq!(saved.people(&device).count(), 0);
    save(&mut saved, None, &[]);
    assert!(saved.0.is_empty());
    // A first table made only for one person is nobody else's.
    save(&mut saved, Some("BB"), &[(0, "soleus_l")]);
    assert!(saved.get(&device, None).is_empty() && saved.get(&device, Some("CC")).is_empty());
}

#[test]
fn a_muscle_is_measured_once_also_when_everyones_table_moves_it() {
    let device = box_of(4);
    let mut saved = Bindings::default();
    saved.save(device.clone(), None, electrodes(&[(0, "soleus_r"), (1, "tibialis_anterior_r")])).unwrap();
    saved.save(device.clone(), Some("BB"), electrodes(&[(0, "soleus_l"), (1, "tibialis_anterior_r")])).unwrap();
    saved.save(device.clone(), None, electrodes(&[(0, "soleus_r"), (1, "soleus_l")])).unwrap();
    assert_eq!(saved.get(&device, Some("BB")), electrodes(&[(0, "soleus_l")]), "their own row says where it is");
    saved.save(device.clone(), Some("BB"), electrodes(&[(0, "gluteus_maximus_l")])).unwrap();
    assert_eq!(saved.get(&device, Some("BB")), electrodes(&[(0, "gluteus_maximus_l")]), "nothing comes back unseen");
    assert_eq!(saved.own(&device, "BB").unwrap(), &BTreeMap::from([(0, Some("gluteus_maximus_l".into())), (1, None)]));
    assert_eq!(saved.get(&device, None), electrodes(&[(0, "soleus_r"), (1, "soleus_l")]));
}

/// The table after a change is the one that was on screen, whatever the rows of others hid before. Many random steps.
#[test]
fn a_saved_table_is_the_one_on_screen() {
    let device = box_of(5);
    let ids = ["soleus_l", "soleus_r", "tibialis_anterior_l", "tibialis_anterior_r", "gluteus_maximus_l"];
    let mut state = 1_u64;
    let mut random = |n: usize| { state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); (state >> 33) as usize % n };
    let mut saved = Bindings::default();
    let people = [None, Some("BB"), Some("CC")];
    let mut hidden = 0;
    for step in 0..5_000 {
        let who = people[random(3)];
        let mut rows = saved.get(&device, who);
        let channel = random(5);
        rows.retain(|r| r.channel != channel);
        let id = ids[random(5)];
        if random(4) > 0 && !rows.iter().any(|r| r.structure_id == id) {
            rows.push(Assignment { channel, structure_id: id.into() });
            rows.sort_by_key(|r| r.channel);
        }
        let others: Vec<_> = people.iter().filter(|p| **p != who && who.is_some()).map(|p| (*p, saved.get(&device, *p))).collect();
        saved.save(device.clone(), who, rows.clone()).unwrap();
        assert_eq!(saved.get(&device, who), rows, "step {step}, {who:?}");
        for (person, before) in others { assert_eq!(saved.get(&device, person), before, "step {step}, {person:?}"); }
        saved = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
        assert_eq!(saved.get(&device, who), rows);
        hidden += usize::from(saved.0.iter().any(|b| b.people.values().any(|own| own.values().flatten().any(|id| b.everyone.iter()
            .any(|(ch, other)| other == id && !own.contains_key(ch))))));
    }
    assert!(hidden > 200, "{hidden} steps had a hidden row");
}

/// An unreleased branch wrote another form. It is dropped, and never the other settings with it.
#[test]
fn tables_of_the_trial_builds_do_not_block_the_settings() {
    let text = r#"([(device:(name:"Box",channels:[]),person:Some("BB"),assignments:[(channel:0,structure_id:"soleus_l",short_name:"SOL")])])"#;
    let old: Bindings = ron::from_str(text).unwrap();
    assert!(old.0.iter().all(|b| b.everyone.is_empty() && b.people.is_empty()));
}

#[test]
fn the_devices_of_a_file_are_read_once() {
    let data = Arc::new(input());
    let mut files = FileDevices::default();
    assert!(files.read(Some((1, &data))));
    let first = files.devices[0].1.clone();
    let mut saved = Bindings::default();
    assert_eq!(files.used(&saved), [0, 0]);
    for _ in 0..3 { assert!(!files.read(Some((1, &data)))); }
    assert!(Arc::ptr_eq(&first, &files.devices[0].1), "nothing is copied for a picture");
    saved.save(first.as_ref().clone(), None, vec![row("r")]).unwrap();
    assert_eq!(files.used(&saved), [0, 1]);
    assert!(files.read(Some((2, &data))) && files.used(&saved) == [0, 1]);
    // The same file with one channel more, as when its later part arrives in place.
    let mut take = data.take.clone();
    let mut channel = take.analog[0].channels[0].clone();
    channel.name = "later".into();
    take.analog[0].channels.push(channel);
    let later = Arc::new(ViewData::build(take));
    assert!(files.read(Some((2, &later))) && files.channels() == 2 && !files.read(Some((2, &later))));
    assert!(files.read(None) && files.used(&saved) == [0, 0] && files.channels() == 0);
}

#[test]
fn only_the_muscle_on_two_devices_loses_its_value() {
    let ctx = eframe::egui::Context::default();
    let mut take = input().take;
    let mut second = take.analog[0].clone();
    second.channels.push(AnalogChannel { name: "more".into(), ..second.channels[0].clone() });
    take.analog.push(second);
    take.device_names.push(take.device_names[0].clone());
    take.device_sampling.push(take.device_sampling[0]);
    let data = Arc::new(ViewData::build(take));
    let [small, large] = [0, 1].map(|d| DeviceSignature::of(&data, d).unwrap());
    let mut saved = Bindings::default();
    saved.save(small, None, electrodes(&[(0, "soleus_r")])).unwrap();
    saved.save(large.clone(), None, electrodes(&[(0, "soleus_r"), (1, "rectus_femoris_r")])).unwrap();
    // A row this version cannot read takes no other with it.
    saved.0[1].everyone.insert(9, "gluteus_maximus_r".into());
    let model = tak_core::anatomy::Model::bundled().unwrap();
    let catalog = crate::anatomy::panel::Catalog::new(&model);
    let index = |id: &str| catalog.index(id).unwrap();
    let mut worker = Reader::default();
    let mut at_119 = |saved: &Bindings| {
        let start = std::time::Instant::now();
        loop {
            worker.update(&ctx, Some((1, &data)), saved, None, None);
            if !worker.pending { break; }
            assert!(start.elapsed().as_secs() < 5);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        worker.snapshot(119, &model, &catalog)
    };
    let a = at_119(&saved);
    assert_eq!((a.strength(index("soleus_r")), a.strength(index("rectus_femoris_r"))), (Strength::Missing, Strength::Value(0.)));
    assert!(a.twice.iter().eq(["soleus_r"]) && a.error.as_ref().unwrap().contains("Soleus R"), "{:?}", a.error);
    saved.save(large.clone(), None, electrodes(&[(1, "rectus_femoris_r")])).unwrap();
    let a = at_119(&saved);
    assert_eq!((a.strength(index("soleus_r")), a.twice.len(), a.error), (Strength::Value(0.), 0, None));
    saved.save(large, None, Vec::new()).unwrap();
    saved.0[0].everyone.insert(0, "no_such_muscle_r".into());
    assert!(at_119(&saved).error.is_some());
}

#[test]
fn activity_absolute_frames_keep_silence_gaps_and_remapped_traces_separate() {
    let ctx = eframe::egui::Context::default();
    let data = Arc::new(input());
    let sig = DeviceSignature::of(&data, 0).unwrap();
    let mut saved = Bindings::default();
    saved.save(sig.clone(), None, vec![row("r")]).unwrap();
    let mut worker = Reader::default();
    let model = tak_core::anatomy::Model::bundled().unwrap();
    let catalog = crate::anatomy::panel::Catalog::new(&model);
    let index = |id: &str| model.structures.iter().position(|s| s.id == id).unwrap();
    let (r, l) = (index("soleus_r"), index("soleus_l"));
    let start = std::time::Instant::now();
    loop {
        assert!(!worker.update(&ctx, Some((1, &data)), &saved, None, None));
        if !worker.pending { break; }
        assert!(start.elapsed().as_secs() < 5);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(worker.matches(1, &data, &saved));
    assert!(!worker.matches(2, &data, &saved));
    let before = worker.snapshot(119, &model, &catalog);
    assert_eq!(before.strength(r), Strength::Value(0.), "{:?}", before.error);
    assert_eq!(before.strength(l), Strength::NoElectrode);
    assert_eq!(worker.snapshot(120, &model, &catalog).strength(r), Strength::Missing);
    assert_eq!(worker.snapshot(19, &model, &catalog).strength(r), Strength::Missing);
    saved.save(sig, None, vec![row("l")]).unwrap();
    assert!(!worker.matches(1, &data, &saved));
    worker.update(&ctx, Some((1, &data)), &saved, None, None);
    let after = worker.snapshot(119, &model, &catalog);
    assert_eq!(after.strength(l), Strength::Value(0.));
    assert_eq!(after.strength(r), Strength::NoElectrode);
    assert_ne!(before.generation.bindings, after.generation.bindings);
    assert_eq!(before.generation.traces, after.generation.traces);
    worker.update(&ctx, Some((2, &data)), &saved, None, None);
    assert_eq!(worker.snapshot(119, &model, &catalog).strength(l), Strength::Missing);
    worker.update(&ctx, None, &saved, None, None);
    assert_eq!(worker.snapshot(119, &model, &catalog).strength(l), Strength::NoElectrode);
}

#[test]
fn activity_targets_match_the_atlas_except_for_the_six_electrode_places() {
    use tak_core::anatomy::{Layer, Model};
    let model = Model::bundled().unwrap();
    let mut ids = std::collections::HashSet::new();
    for s in &model.structures {
        let muscle = s.layer == Layer::Muscles && !model.filler_cells[s.cell as usize]
            && !matches!(s.id.as_str(), "erector_spinae_l" | "erector_spinae_r");
        let target = targets::lookup(&s.id);
        assert_eq!(target.is_ok(), muscle, "{}", s.id);
        if let Ok(t) = target {
            assert_eq!(t.muscle.name, s.name);
            assert_eq!(["left", "right"][t.side], s.side);
            assert!(t.muscle.place.is_none());
            assert!(ids.insert(s.id.clone()));
        }
    }
    for (level, region) in ["lumbar", "thoracic", "cervical"].into_iter().enumerate() {
        for (side, suffix) in ["l", "r"].into_iter().enumerate() {
            let id = format!("erector_spinae_{region}_{suffix}");
            let t = targets::lookup(&id).unwrap();
            assert_eq!((t.side, t.muscle.place), (side, Some(level)));
            assert!(t.muscle.name.contains(["L4", "T10", "C4"][level]));
            assert!(ids.insert(id));
        }
    }
    assert_eq!(ids.len(), targets::ALL.len() * 2);
    for id in ["unknown_r", "erector_spinae_r", "erector_spinae_l", "erector_spinae_lumbar", "soleus_x"] {
        let mut a = row("l");
        a.structure_id = id.into();
        let data = input();
        let signature = DeviceSignature::of(&data, 0).unwrap();
        let error = Bindings::default().save(signature, None, vec![a.clone()]).unwrap_err();
        assert!(error.contains("근육을 찾지 못했어요"));
        let explicit = [reader::Explicit { device: 0, assignments: vec![a] }];
        assert_eq!(resolve(&data, &Default::default(), Some(&explicit)).err(), Some(error));
    }
}

#[test]
fn activity_back_keeps_partial_bindings_gaps_and_silence_on_each_side() {
    use Strength::{Missing, NoElectrode, Value};
    let ctx = eframe::egui::Context::default();
    let mut take = input().take;
    let mut second = take.analog[0].channels[0].clone();
    second.name = "second".into();
    take.analog[0].channels.push(second);
    let data = Arc::new(ViewData::build(take));
    let signature = DeviceSignature::of(&data, 0).unwrap();
    let mut worker = Reader::default();
    let model = tak_core::anatomy::Model::bundled().unwrap();
    let catalog = crate::anatomy::panel::Catalog::new(&model);
    for (side, suffix) in ["l", "r"].into_iter().enumerate() {
        for count in [1, 2] {
            let rows: Vec<_> = ["lumbar", "cervical"].iter().take(count).enumerate().map(|(channel, name)| Assignment {
                channel, structure_id: format!("erector_spinae_{name}_{suffix}"),
            }).collect();
            let mut saved = Bindings::default();
            saved.save(signature.clone(), None, rows.clone()).unwrap();
            let restored: Bindings = ron::from_str(&ron::to_string(&saved).unwrap()).unwrap();
            assert_eq!(restored.get(&signature, None), rows);
            let start = std::time::Instant::now();
            loop {
                worker.update(&ctx, Some((1, &data)), &restored, None, None);
                if !worker.pending { break; }
                assert!(start.elapsed().as_secs() < 5);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            for (frame, expected) in [(119, Value(0.)), (120, Missing)] {
                let a = worker.snapshot(frame, &model, &catalog);
                assert_eq!(a.error, None);
                assert_eq!(a.back(side), [expected, NoElectrode, if count == 2 { expected } else { NoElectrode }]);
                assert_eq!(a.back(1 - side), [NoElectrode; 3]);
                assert!(a.strengths.iter().all(|s| *s == NoElectrode));
            }
        }
    }
}
