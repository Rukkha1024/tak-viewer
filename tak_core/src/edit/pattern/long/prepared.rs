use super::super::{rows, Packet};
use super::{join_table, names::Names, sol};
use super::numeric::{norm32, spread, sub32};
use std::sync::{Arc, OnceLock};

const TRACK_COUNT: usize = 39;
const PAIR_COUNT: usize = TRACK_COUNT * (TRACK_COUNT - 1) / 2;

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub(super) lo: f32,
    pub(super) hi: f32,
    pub(super) spread: f64,
}

pub struct PreparedLong {
    pub(super) names: Names,
    pub(super) visible: Arc<Vec<rows::Rows>>,
    pub(super) sol: sol::Layout,
    pub(super) fade: Vec<f32>,
    limits: Vec<OnceLock<Option<Limits>>>,
}

impl PreparedLong {
    pub(super) fn new(
        packet: &Packet, declaration: Option<&str>, names: &[Option<&str>],
        visible: Option<&Arc<Vec<rows::Rows>>>,
    ) -> Option<Self> {
        let names = Names::new(packet, declaration, names)?;
        let visible = visible.cloned().unwrap_or_else(|| Arc::new(rows::visibility(packet)));
        Some(Self {
            sol: sol::Layout::new(&names, &visible),
            fade: join_table(packet.fps),
            names,
            visible,
            limits: (0..PAIR_COUNT).map(|_| OnceLock::new()).collect(),
        })
    }

    pub(in crate::edit) fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.limits.capacity() * std::mem::size_of::<OnceLock<Option<Limits>>>()
            + self.names.index_bytes() + self.sol.retained_bytes()
            + self.fade.capacity() * std::mem::size_of::<f32>()
    }

    pub(super) fn warm(&self, packet: &Packet, width: usize) {
        let pairs: Vec<_> = self.names.tracks.iter().enumerate().flat_map(|(i, &a)| {
            self.names.tracks[..i].iter().map(move |&b| (a, b))
        }).collect();
        crate::par::par_map_at_most(&pairs, width, |&(a, b)| self.limits(packet, a, b));
    }

    pub(super) fn reuse_limits(&self, previous: &Self, unchanged: &[bool]) {
        if self.names.tracks != previous.names.tracks { return; }
        for (hi, &a) in self.names.tracks.iter().enumerate() {
            if !unchanged[a] { continue; }
            for (lo, &b) in self.names.tracks[..hi].iter().enumerate() {
                if !unchanged[b] { continue; }
                let index = hi * (hi - 1) / 2 + lo;
                if let Some(&value) = previous.limits[index].get() {
                    let _ = self.limits[index].set(value);
                }
            }
        }
    }

    pub(super) fn limits(&self, packet: &Packet, a: usize, b: usize) -> Option<Limits> {
        let (i, j) = (self.names.index(a), self.names.index(b));
        let (hi, lo) = (i.max(j), i.min(j));
        let index = hi * (hi - 1) / 2 + lo;
        *self.limits[index].get_or_init(|| {
            // With finite input components, reversing the subtraction only
            // reverses signs. The rounded squared distances are symmetric.
            let rows = self.visible[a].overlap(&self.visible[b]);
            if rows.len() < 12 {
                return None;
            }
            let mut distances: Vec<_> = rows.runs().iter().flat_map(|run| run.clone()).map(|frame| {
                f64::from(norm32(sub32(packet.at(frame, a), packet.at(frame, b))) * 1000.0)
            }).collect();
            let lo = distances.iter().copied().fold(f64::INFINITY, f64::min) as f32;
            let hi = distances.iter().copied().fold(f64::NEG_INFINITY, f64::max) as f32;
            Some(Limits { lo, hi, spread: spread(&mut distances) })
        })
    }
}
