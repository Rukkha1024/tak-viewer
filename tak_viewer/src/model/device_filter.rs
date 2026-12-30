//! Per-file, per-device display processing. Never mutates Take or edit/save state.
use eframe::egui;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc::{self, Receiver},
    Arc, Mutex,
};
use tak_core::{
    signal::{self, Step},
    view_data::{SignalView, ViewData},
};

pub type SharedFilters = Arc<Mutex<Filters>>;
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub show_raw: bool,
    pub steps: Vec<Step>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            show_raw: true,
            steps: Vec::new(),
        }
    }
}
#[derive(Default)]
pub struct Filters {
    pub devices: HashMap<usize, Device>,
}
pub struct Device {
    pub settings: Settings,
    pub error: Option<String>,
    pub ready: Option<Arc<Output>>,
    requested: Option<(u64, Vec<Step>)>,
    cache: std::collections::VecDeque<((u64, Vec<Step>), Arc<Output>)>,
    generation: Arc<AtomicUsize>,
    running: Option<Receiver<(usize, Result<Arc<Output>, String>)>>,
}
impl Default for Device {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            error: None,
            ready: None,
            requested: None,
            cache: std::collections::VecDeque::new(),
            generation: Arc::default(),
            running: None,
        }
    }
}
pub struct Output {
    pub channels: Vec<Arc<SignalView>>,
    pub bands: Vec<Option<(Arc<SignalView>, Arc<SignalView>)>>,
    pub badge: String,
    /// What the values went through.
    pub steps: Vec<Step>,
    pub skipped_runs: usize,
}
#[derive(Clone, Default)]
pub struct Display {
    pub output: Option<Arc<Output>>,
    pub show_raw: bool,
}
impl Drop for Device {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}
impl Device {
    /// A worker that never answers, so a test can draw the waiting state.
    #[cfg(test)]
    pub(crate) fn wait_forever(&mut self) -> mpsc::Sender<(usize, Result<Arc<Output>, String>)> {
        let (tx, rx) = mpsc::channel();
        self.running = Some(rx);
        tx
    }
    pub fn pending(&self) -> bool {
        self.running.is_some()
    }
    pub fn display(&self) -> Display {
        Display {
            output: (self.settings.enabled && !self.settings.steps.is_empty())
                .then(|| self.ready.clone())
                .flatten(),
            show_raw: self.settings.show_raw,
        }
    }
    /// Bounded UI work: poll one result, compare small settings, clone one Arc. One running
    /// worker per device; an obsolete job is cancelled and the latest starts after it exits.
    pub fn update(&mut self, data: &Arc<ViewData>, di: usize, ctx: &egui::Context) {
        if let Some(rx) = &self.running {
            match rx.try_recv() {
                Ok((generation, result)) => {
                    self.running = None;
                    if generation == self.generation.load(Ordering::Relaxed) {
                        match result {
                            Ok(output) => {
                                if let Some(key) = self.requested.clone() {
                                    self.cache.push_back((key, output.clone()));
                                    if self.cache.len() > 4 {
                                        crate::platform::work_queue::drop_later(self.cache.pop_front());
                                    }
                                }
                                crate::platform::work_queue::drop_later(self.ready.replace(output));
                                self.error = None;
                            }
                            Err(error) => self.error = Some(error),
                        }
                    } else {
                        crate::platform::work_queue::drop_later(Some(result));
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.running = None;
                    self.error = Some("Processing worker stopped".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let fs = sample_rate(data, di);
        let validation = validate_settings(&self.settings, fs);
        // Forceplate samples are immutable and already complete before this path. A later
        // demand-only EMG attachment must not recompute that device's cached filter.
        let source_generation = if data.devices[di].plate.is_some() {
            0
        } else {
            data.analog_generation()
        };
        let key = (source_generation, self.settings.steps.clone());
        if !self.settings.enabled || self.settings.steps.is_empty() || validation.is_err() {
            if let Err(error) = validation {
                self.error = Some(error);
            }
            if self.running.is_some() {
                self.generation.fetch_add(1, Ordering::Relaxed);
                self.requested = None;
            }
            return;
        }
        if self.requested.as_ref() == Some(&key) {
            if self.cache.iter().any(|(old, _)| old == &key) {
                self.error = None;
            }
            return;
        }
        if self.running.is_some() {
            self.generation.fetch_add(1, Ordering::Relaxed);
            self.requested = None;
            ctx.request_repaint();
            return;
        }
        if let Some((_, output)) = self.cache.iter().find(|(old, _)| old == &key) {
            crate::platform::work_queue::drop_later(self.ready.replace(output.clone()));
            self.requested = Some(key);
            self.error = None;
            return;
        }
        self.error = None;
        let Some(fs) = fs else { return };
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let cancelled = self.generation.clone();
        let data = data.clone();
        let steps = self.settings.steps.clone();
        let context = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.running = Some(rx);
        self.requested = Some(key);
        std::thread::spawn(move || {
            let result = process_device(&data, di, fs, &steps, || {
                cancelled.load(Ordering::Relaxed) != generation
            })
            .map(Arc::new);
            let _ = tx.send((generation, result));
            context.request_repaint();
        });
    }
}
pub fn sample_rate(data: &ViewData, di: usize) -> Option<f64> {
    let device = data.devices.get(di)?;
    if device.plate.is_some() {
        (data.take.frame_rate > 0.0).then_some(data.take.frame_rate)
    } else {
        let first = device.channels.first()?.sample_rate_hz?;
        device
            .channels
            .iter()
            .all(|channel| channel.sample_rate_hz == Some(first))
            .then_some(first)
    }
}
pub fn validate_settings(settings: &Settings, fs: Option<f64>) -> Result<(), String> {
    if settings.steps.is_empty() {
        return Ok(());
    }
    signal::validate(&settings.steps, fs.ok_or("Sample rate unavailable")?)
}
fn process_device(
    data: &ViewData,
    di: usize,
    fs: f64,
    steps: &[Step],
    cancelled: impl Fn() -> bool,
) -> Result<Output, String> {
    let device = &data.devices[di];
    let mut channels = Vec::new();
    let mut bands = Vec::new();
    let mut skipped_runs = 0;
    for (ci, channel) in device.channels.iter().enumerate() {
        if cancelled() {
            return Err("Superseded".into());
        }
        if channel.sample_rate_hz != Some(fs) {
            return Err("Channels have different sample rates".into());
        }
        let (raw, count) = if device.plate.is_some() {
            (channel.per_frame.iter().map(|v| *v as f64).collect(), 1)
        } else {
            (
                channel
                    .full_rate(
                        &data.take.analog[di].channels[ci],
                        data.start_frame,
                        data.end_frame,
                    )
                    .ok_or("Sample layout unavailable")?,
                channel.samples_per_frame,
            )
        };
        let result = signal::process_cancellable(&raw, fs, steps, &cancelled)?;
        skipped_runs += result.skipped_runs;
        let reduced = tak_core::view_data::reduce_full_rate(
            &result.values,
            count,
            data.start_frame,
            data.end_frame,
        );
        bands.push((count > 1).then_some((reduced.min, reduced.max)));
        channels.push(reduced.signal);
    }
    Ok(Output {
        channels,
        bands,
        badge: summary(steps),
        steps: steps.to_vec(),
        skipped_runs,
    })
}
pub fn summary(steps: &[Step]) -> String {
    let text = steps
        .iter()
        .map(|step| match step {
            Step::Demean => "Mean−".into(),
            Step::Rectify => "Rect".into(),
            Step::LowPass { cutoff_hz, .. } => format!("LP {cutoff_hz}"),
            Step::HighPass { cutoff_hz, .. } => format!("HP {cutoff_hz}"),
            Step::BandPass {
                low_hz, high_hz, ..
            } => format!("BP {low_hz}–{high_hz}"),
            Step::BandStop {
                low_hz, high_hz, ..
            } => format!("BS {low_hz}–{high_hz}"),
            Step::MovingRms { window_ms } => format!("RMS {window_ms} ms"),
        })
        .collect::<Vec<String>>()
        .join(" · ");
    if text.chars().count() > 36 {
        format!("{}…", text.chars().take(35).collect::<String>())
    } else {
        text
    }
}
/// Steps of `new_step`, by its number.
pub(crate) const NAMES: [&str; 7] = [
    "Demean",
    "Low-pass",
    "High-pass",
    "Band-pass",
    "Band-stop",
    "Rectify",
    "Moving RMS",
];
pub fn new_step(kind: usize, fs: Option<f64>) -> Step {
    let top = fs
        .filter(|fs| fs.is_finite() && *fs > 0.0)
        .map_or(500.0, |fs| fs * 0.49);
    let low = |v: f64| v.min(top * 0.5);
    let high = |v: f64| v.min(top);
    match kind {
        0 => Step::Demean,
        1 => Step::LowPass {
            cutoff_hz: high(6.0),
            order: 4,
            zero_phase: true,
        },
        2 => Step::HighPass {
            cutoff_hz: high(20.0),
            order: 4,
            zero_phase: true,
        },
        3 => Step::BandPass {
            low_hz: low(20.0),
            high_hz: high(450.0),
            order: 4,
            zero_phase: true,
        },
        4 => Step::BandStop {
            low_hz: low(59.0),
            high_hz: high(61.0),
            order: 4,
            zero_phase: true,
        },
        5 => Step::Rectify,
        _ => Step::MovingRms { window_ms: 50.0 },
    }
}
/// Agent-only chain syntax, same freely ordered steps as the UI. `:c` selects causal mode.
pub fn parse_chain(text: &str) -> Result<Vec<Step>, String> {
    if text.is_empty() || text == "raw" {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|part| {
            let p: Vec<_> = part.split(':').collect();
            let number = |i: usize| {
                p.get(i)
                    .ok_or("Missing number")?
                    .parse::<f64>()
                    .map_err(|_| "Invalid number")
            };
            let order = |i: usize| {
                p.get(i)
                    .ok_or("Missing order")?
                    .parse::<usize>()
                    .map_err(|_| "Invalid order")
            };
            let zero = !p.contains(&"c") && !p.contains(&"causal");
            Ok(match p[0] {
                "demean" => Step::Demean,
                "rect" => Step::Rectify,
                "rms" => Step::MovingRms {
                    window_ms: number(1)?,
                },
                "lp" => Step::LowPass {
                    cutoff_hz: number(1)?,
                    order: order(2)?,
                    zero_phase: zero,
                },
                "hp" => Step::HighPass {
                    cutoff_hz: number(1)?,
                    order: order(2)?,
                    zero_phase: zero,
                },
                "bp" => Step::BandPass {
                    low_hz: number(1)?,
                    high_hz: number(2)?,
                    order: order(3)?,
                    zero_phase: zero,
                },
                "bs" => Step::BandStop {
                    low_hz: number(1)?,
                    high_hz: number(2)?,
                    order: order(3)?,
                    zero_phase: zero,
                },
                _ => return Err("Unknown step".into()),
            })
        })
        .collect()
}

#[derive(Default)]
pub struct Probe {
    pub chains: Vec<(String, String)>,
    pub open: Option<String>,
    pub bypass: bool,
}
pub static PROBE: std::sync::OnceLock<Probe> = std::sync::OnceLock::new();
pub fn take_probe(args: &mut Vec<String>) -> Result<(), String> {
    let mut probe = Probe::default();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--device-chain" | "--device-open" => {
                let flag = args[i].clone();
                let value = args.get(i + 1).ok_or("Missing device argument")?.clone();
                if flag == "--device-chain" {
                    let (device, chain) = value.split_once('=').ok_or("Use device=lp:6:4")?;
                    parse_chain(chain)?;
                    probe.chains.push((device.into(), chain.into()));
                } else {
                    probe.open = Some(value);
                }
                args.drain(i..i + 2);
            }
            "--device-bypass" => {
                probe.bypass = true;
                args.remove(i);
            }
            _ => i += 1,
        }
    }
    if (!probe.chains.is_empty() || probe.open.is_some())
        && !args
            .iter()
            .any(|a| matches!(a.as_str(), "--bench" | "--screenshot"))
    {
        return Err("Device probe requires --bench or --screenshot".into());
    }
    let _ = PROBE.set(probe);
    Ok(())
}
pub fn find_device(data: &ViewData, want: &str) -> Option<usize> {
    data.devices
        .iter()
        .position(|d| d.title == want)
        .or_else(|| {
            want.parse::<usize>()
                .ok()
                .filter(|i| *i < data.devices.len())
        })
}
pub fn apply_probe(view: &mut crate::model::views::View, ctx: &egui::Context, only: bool) -> bool {
    let Some(probe) = PROBE.get() else {
        return false;
    };
    let Some(data) = &view.data else { return false };
    let mut open = None;
    for (want, chain) in &probe.chains {
        if let Some(di) = find_device(data, want) {
            let mut filters = view.filters.lock().unwrap();
            let device = filters.devices.entry(di).or_default();
            device.settings.steps = parse_chain(chain).unwrap();
            device.settings.enabled = !probe.bypass;
            open = Some(di);
            if data.devices[di].plate.is_none() {
                view.graph.request_emg = true;
            }
        } else {
            eprintln!("Unknown device: {want}");
        }
    }
    if let Some(want) = &probe.open {
        open = find_device(data, want);
    }
    if let Some(di) = open {
        if only { view.graph.open_device(data, di); }
        if data.devices[di].plate.is_none() {
            view.graph.request_emg = true;
        }
    }
    view.request_emg(ctx);
    open.is_some()
}
/// Agent-only, read-only export: --dump-device-signal file device channel chain out.json.
pub(crate) fn dump_paths(args: &[String]) -> Result<(std::path::PathBuf, std::path::PathBuf, usize, Vec<Step>), String> {
    if args.len() != 5 {
        return Err("Use --dump-device-signal file device channel chain out.json".into());
    }
    let input = crate::storage::workspace::resolve_path(&args[0]);
    let out = crate::storage::workspace::resolve_path(&args[4]);
    if tak_core::take_paths::is_take_output(&out) {
        return Err("Output cannot be TAK/TAKM/C3D".into());
    }
    Ok((input, out, args[2].parse().map_err(|_| "Invalid channel")?, parse_chain(&args[3])?))
}

pub fn dump(args: &[String]) -> Result<(), String> {
    let (input, out, ci, steps) = dump_paths(args)?;
    let data = ViewData::build(tak_core::tak::read_take(&input).map_err(|e| e.to_string())?);
    let di = find_device(&data, &args[1]).ok_or("Device not found")?;

    let channel = data.devices[di]
        .channels
        .get(ci)
        .ok_or("Channel not found")?;
    let fs = sample_rate(&data, di).ok_or("Sample rate unavailable")?;

    let raw = if data.devices[di].plate.is_some() {
        channel.per_frame.iter().map(|v| *v as f64).collect()
    } else {
        channel
            .full_rate(
                &data.take.analog[di].channels[ci],
                data.start_frame,
                data.end_frame,
            )
            .ok_or("Sample layout unavailable")?
    };
    let result = signal::process(&raw, fs, &steps)?;
    let output = serde_json::json!({"fs":fs,"samples_per_frame":if data.devices[di].plate.is_some(){1}else{channel.samples_per_frame},"device":data.devices[di].title,"channel":channel.name,"chain":args[3],"raw":raw,"processed":result.values,"skipped_runs":result.skipped_runs});
    use std::io::Write;
    let bytes = serde_json::to_vec(&output).map_err(|e| e.to_string())?;
    tak_core::take_paths::replace_output(&out, |file| file.write_all(&bytes))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn data() -> Arc<ViewData> {
        let mut take = crate::model::views::sample_take("filter.tak", &["A"]);
        take.start_frame = 0;
        take.end_frame = 199;
        take.frame_rate = 1000.0;
        take.device_sampling = vec![Some(tak_core::tak::DeviceSampling {
            rate_hz: 1000.0,
            samples_per_frame: 1,
        })];
        take.analog = vec![tak_core::tak::AnalogDevice {
            channels: vec![tak_core::tak::AnalogChannel {
                name: "AnalogChannel0".into(),
                kind: "FloatChannel".into(),
                dim: 1,
                frames: (0..200).collect(),
                values: (0..200).map(|i| (i as f32 * 0.3).sin() - 0.2).collect(),
            }],
        }];
        Arc::new(ViewData::build(take))
    }
    fn wait(device: &mut Device, data: &Arc<ViewData>, ctx: &egui::Context) {
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        let key = (data.analog_generation(), device.settings.steps.clone());
        loop {
            device.update(data, 0, ctx);
            let installed = device.cache.iter().any(|(cached, output)| {
                cached == &key && device.ready.as_ref().is_some_and(|ready| Arc::ptr_eq(ready, output))
            });
            if installed && !device.pending() {
                return;
            }
            watchdog.pause(|| format!("device filter worker did not finish. Generation={}, pending={}, requested={:?}, wanted={:?}, error={:?}",
                device.generation.load(Ordering::Relaxed), device.pending(), device.requested, device.settings.steps, device.error));
        }
    }
    #[test]
    fn supersedes_old_settings_bypasses_and_reuses_cached_output() {
        let data = data();
        let ctx = egui::Context::default();
        let mut device = Device::default();
        device.settings.enabled = true;
        device.settings.steps = vec![new_step(1, Some(1000.0))];
        device.update(&data, 0, &ctx);
        device.settings.steps = vec![Step::Rectify];
        device.update(&data, 0, &ctx);
        wait(&mut device, &data, &ctx);
        assert_eq!(device.ready.as_ref().unwrap().badge, "Rect");
        let saved = device.ready.clone().unwrap();
        device.settings.steps = vec![Step::Demean];
        wait(&mut device, &data, &ctx);
        device.settings.steps = vec![Step::Rectify];
        wait(&mut device, &data, &ctx);
        assert!(Arc::ptr_eq(device.ready.as_ref().unwrap(), &saved));
        device.settings.enabled = false;
        device.update(&data, 0, &ctx);
        assert!(device.display().output.is_none());
        assert_eq!(device.settings.steps, vec![Step::Rectify]);
        device.settings.enabled = true;
        device.settings.steps = vec![Step::LowPass {
            cutoff_hz: 500.0,
            order: 4,
            zero_phase: true,
        }];
        device.update(&data, 0, &ctx);
        assert!(device.error.is_some());
        assert!(Arc::ptr_eq(device.ready.as_ref().unwrap(), &saved));
        device.settings.steps = vec![Step::Rectify];
        device.update(&data, 0, &ctx);
        assert!(device.error.is_none());
    }
    #[test]
    fn parse_free_chain_and_add_values_work_at_low_sample_rates() {
        let chain = parse_chain("bp:20:450:3,rect,lp:6:7:c,lp:6:1").unwrap();
        assert_eq!(chain.len(), 4);
        assert!(summary(&chain).starts_with("BP 20–450 · Rect"));
        for kind in 0..7 {
            signal::validate(&[new_step(kind, Some(10.0))], 10.0).unwrap();
        }
    }
    #[test]
    fn mixed_channel_rates_are_rejected_before_processing() {
        let mut data = (*data()).clone();
        let mut second = data.devices[0].channels[0].clone();
        second.sample_rate_hz = Some(100.0);
        data.devices[0].channels.push(second);
        assert_eq!(sample_rate(&data, 0), None);
    }
    #[test]
    fn repeated_views_share_settings_and_separate_files_do_not() {
        let mut first = crate::model::views::View::default();
        let (_, rx) = mpsc::channel();
        first.show_shared(data(), rx, 1, 1.0, 0.0);
        let shared = first.shared_file().unwrap();
        let mut second = crate::model::views::View::default();
        second.show_shared_file(shared, 2, 1.0, 0.0);
        assert!(Arc::ptr_eq(&first.filters, &second.filters));
        first
            .filters
            .lock()
            .unwrap()
            .devices
            .entry(0)
            .or_default()
            .settings
            .steps
            .push(Step::Rectify);
        assert!(first.filters.lock().unwrap().devices.entry(1).or_default().settings.steps.is_empty());
        assert_eq!(
            second.filters.lock().unwrap().devices[&0].settings.steps,
            vec![Step::Rectify]
        );
        let (_, rx) = mpsc::channel();
        second.show_shared(data(), rx, 3, 1.0, 0.0);
        assert!(!Arc::ptr_eq(&first.filters, &second.filters));
    }
    #[test]
    fn plate_cache_is_not_invalidated_by_other_analog_arrival() {
        let mut source = (*data()).clone();
        source.devices[0].plate = Some(0);
        let source = Arc::new(source);
        let ctx = egui::Context::default();
        let mut device = Device::default();
        device.settings.enabled = true;
        device.settings.steps = vec![Step::Rectify];
        wait(&mut device, &source, &ctx);
        let ready = device.ready.clone().unwrap();
        let mut later = (*source).clone();
        later.attach_analog(later.take.analog.clone(), None);
        later.devices[0].plate = Some(0);
        let later = Arc::new(later);
        device.update(&later, 0, &ctx);
        assert!(!device.pending());
        assert!(Arc::ptr_eq(&ready, device.ready.as_ref().unwrap()));
    }
}
