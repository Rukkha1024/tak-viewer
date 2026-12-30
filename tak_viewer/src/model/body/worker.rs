//! Schedules the calculations behind the Body group of GRAPH, one at a time and off the drawing
//! thread. The app asks every frame for what is on screen and reads the last finished answer.
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
};

use eframe::egui;

pub const SLOTS: usize = crate::model::views::MAX_VIEWS;
const KEPT: usize = 4;

/// `K` says what an answer belongs to, `V` is the answer. `M` stays with the calculations and
/// travels to the thread and back, so nothing of it is ever locked.
pub struct BodyWorker<K, V, M> {
    name: &'static str,
    /// The answer when a calculation dies or cannot start.
    stopped: V,
    accepted: [Option<(K, V)>; SLOTS],
    running: Option<Running<K, V, M>>,
    /// Latest first.
    results: VecDeque<(K, V)>,
    memory: M,
}

struct Running<K, V, M> {
    slot: usize,
    key: K,
    cancel: Arc<AtomicBool>,
    receiver: Receiver<(M, Option<V>)>,
}

impl<K, V, M> Drop for Running<K, V, M> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl<K, V, M> BodyWorker<K, V, M>
where
    K: Clone + PartialEq + Send + 'static,
    V: Clone + Send + 'static,
    M: Default + Send + 'static,
{
    pub fn new(name: &'static str, stopped: V) -> Self {
        Self { name, stopped, accepted: Default::default(), running: None, results: VecDeque::new(), memory: M::default() }
    }

    /// The last answer of a view. It may belong to an earlier key.
    pub fn accepted(&self, slot: usize) -> Option<&(K, V)> {
        self.accepted[slot].as_ref()
    }

    /// Any earlier answer to exactly this key, also one that another file has replaced in its view.
    pub fn known(&self, slot: usize, key: &K) -> Option<&V> {
        self.accepted(slot).into_iter().chain(&self.results).find(|(old, _)| old == key).map(|(_, value)| value)
    }

    pub fn ready(&self, slot: usize, key: &K) -> bool {
        self.accepted(slot).is_some_and(|(old, _)| old == key)
    }

    /// `None` = that view needs nothing. `job` gets the slot, its key and the earlier answers and
    /// returns what runs on the thread. That returns `None` when it was cancelled.
    pub fn update<J>(
        &mut self,
        ctx: &egui::Context,
        keys: [Option<K>; SLOTS],
        job: impl FnOnce(usize, &K, &VecDeque<(K, V)>) -> J,
    ) where
        J: FnOnce(&mut M, &dyn Fn() -> bool) -> Option<V> + Send + 'static,
    {
        if let Some(running) = &self.running {
            let wanted = keys[running.slot].as_ref() == Some(&running.key);
            if !wanted {
                running.cancel.store(true, Ordering::Relaxed);
            }
            let value = match running.receiver.try_recv() {
                Ok((memory, value)) => {
                    self.memory = memory;
                    if let Some(value) = &value {
                        self.results.push_front((running.key.clone(), value.clone()));
                        if self.results.len() > KEPT {
                            crate::platform::work_queue::drop_later(self.results.pop_back());
                        }
                    }
                    value
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    eprintln!("{} disconnected", self.name);
                    Some(self.stopped.clone())
                }
            };
            let running = self.running.take().expect("a running calculation");
            match value {
                Some(value) if wanted && !running.cancel.load(Ordering::Relaxed) => {
                    self.install(running.slot, running.key.clone(), value);
                }
                stale => crate::platform::work_queue::retire(stale),
            }
        }
        for (slot, key) in keys.into_iter().enumerate() {
            let Some(key) = key.filter(|key| !self.ready(slot, key)) else { continue };
            if let Some((_, value)) = self.results.iter().find(|(old, _)| *old == key) {
                let value = value.clone();
                self.install(slot, key, value);
            } else {
                let job = job(slot, &key, &self.results);
                self.start(ctx, slot, key, job);
                break;
            }
        }
    }

    pub fn install(&mut self, slot: usize, key: K, value: V) {
        if let Some(old) = self.accepted[slot].replace((key, value)) {
            crate::platform::work_queue::retire(old);
        }
    }

    fn start<J>(&mut self, ctx: &egui::Context, slot: usize, key: K, job: J)
    where
        J: FnOnce(&mut M, &dyn Fn() -> bool) -> Option<V> + Send + 'static,
    {
        let mut memory = std::mem::take(&mut self.memory);
        let (sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let context = ctx.clone();
        let started = std::thread::Builder::new().name(self.name.into()).spawn(move || {
            let value = job(&mut memory, &|| stop.load(Ordering::Relaxed));
            let _ = sender.send((memory, value));
            context.request_repaint();
        });
        if started.is_ok() {
            self.running = Some(Running { slot, key, cancel, receiver });
        } else {
            eprintln!("could not start {}", self.name);
            self.install(slot, key, self.stopped.clone());
            ctx.request_repaint();
        }
    }

    pub fn running(&self) -> bool { self.running.is_some() }

    /// Never asked for anything.
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.running.is_none() && self.results.is_empty() && self.accepted.iter().all(Option::is_none)
    }

    /// Between two calculations.
    #[cfg(test)]
    pub fn memory(&self) -> &M {
        assert!(self.running.is_none());
        &self.memory
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Worker = BodyWorker<u32, &'static str, u32>;

    fn asked(key: u32) -> [Option<u32>; SLOTS] {
        std::array::from_fn(|slot| (slot == 0).then_some(key))
    }

    /// Frames until the answer to `key` is there. Each calculation counts itself in the memory.
    fn settle(worker: &mut Worker, key: u32, value: &'static str) {
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while !worker.ready(0, &key) {
            worker.update(&egui::Context::default(), asked(key), |_, _, _| move |runs: &mut u32, _: &dyn Fn() -> bool| {
                *runs += 1;
                Some(value)
            });
            watchdog.pause(|| "an answer".into());
        }
    }

    #[test]
    fn earlier_answers_come_back_without_a_calculation_and_memory_stays() {
        let mut worker = Worker::new("test", "stopped");
        settle(&mut worker, 1, "one");
        settle(&mut worker, 2, "two");
        settle(&mut worker, 1, "never computed");
        assert_eq!((worker.accepted(0), *worker.memory()), (Some(&(1, "one")), 2));
    }

    #[test]
    fn a_reply_nobody_wants_any_more_is_dropped_and_the_shown_answer_stays() {
        let ctx = egui::Context::default();
        let mut worker = Worker::new("test", "stopped");
        worker.install(0, 1, "shown");
        let (go, wait) = mpsc::channel::<()>();
        worker.update(&ctx, asked(2), |_, _, _| move |_: &mut u32, cancelled: &dyn Fn() -> bool| {
            wait.recv().unwrap();
            assert!(cancelled(), "told to stop as soon as the key changed");
            Some("late")
        });
        worker.update(&ctx, asked(1), |_, _, _| |_: &mut u32, _: &dyn Fn() -> bool| None);
        go.send(()).unwrap();
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while worker.running.is_some() {
            worker.update(&ctx, asked(1), |_, _, _| |_: &mut u32, _: &dyn Fn() -> bool| None);
            assert_eq!(worker.accepted(0), Some(&(1, "shown")));
            watchdog.pause(|| "the dropped reply".into());
        }
    }

    #[test]
    fn a_calculation_that_dies_answers_once_and_is_not_repeated() {
        let ctx = egui::Context::default();
        let mut worker = Worker::new("test", "stopped");
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        while !worker.ready(0, &1) {
            worker.update(&ctx, asked(1), |_, _, _| |_: &mut u32, _: &dyn Fn() -> bool| -> Option<&'static str> { panic!("expected by this test") });
            watchdog.pause(|| "the answer of a dead calculation".into());
        }
        worker.update(&ctx, asked(1), |_, _, _| |_: &mut u32, _: &dyn Fn() -> bool| None);
        assert!(worker.running.is_none() && worker.accepted(0) == Some(&(1, "stopped")));
    }
}
