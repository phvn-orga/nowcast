//! The cost of a process and of everything it started, on the scale of the
//! machine flow: process count, anonymous memory, and the CPU time taken
//! between two readings, in percent of all cores and of one.

use std::collections::HashMap;
use std::time::Instant;

use nowcast_types::AnchorProcess;
use serde_json::{Value, json};

use crate::sources::Sources;

const MIB: u64 = 1024 * 1024;

/// How many readings a process that disappeared waits for its time to show
/// in an ancestor's `cutime`: past that, it left the tree.
const PENDING_READINGS: u32 = 2;

/// A process for the lifetime of the system: a pid with its start time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    pid: u32,
    start: u64,
}

/// The units of a process tree's readings: the CPU time's ticks per second,
/// the page size, and the online CPUs.
#[derive(Debug, Clone, Copy)]
pub struct Units {
    pub ticks_per_second: u64,
    pub page_size: u64,
    pub cpus: u64,
}

/// A process of the tree at one reading.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// Its parent, `None` for the root.
    parent: Option<Key>,
    own: u64,
    reaped: u64,
}

/// A process gone since an earlier reading, whose time already counted.
#[derive(Debug, Clone, Copy)]
struct Pending {
    parent: Option<Key>,
    /// Its `own + reaped` when last seen, not yet found again in an ancestor's
    /// `reaped`.
    counted: u64,
    readings: u32,
}

/// One process tree, followed from its root between readings.
pub struct Tracker<S> {
    sources: S,
    anchor: AnchorProcess,
    units: Units,
    /// Once the root is gone, or its pid names another process.
    ended: bool,
    previous: Option<(Instant, HashMap<Key, Seen>)>,
    pending: HashMap<Key, Pending>,
}

impl<S: Sources> Tracker<S> {
    /// Follows the tree of `anchor`, read from `sources`.
    pub fn new(sources: S, anchor: AnchorProcess, units: Units) -> Self {
        Self {
            sources,
            anchor,
            units,
            ended: false,
            previous: None,
            pending: HashMap::new(),
        }
    }

    /// Reads the tree. The detail once a previous reading gives a CPU usage;
    /// `None` on the first reading, and for good once the process is gone or
    /// its pid names another process.
    pub fn read(&mut self, now: Instant) -> Option<Value> {
        if self.ended {
            return None;
        }
        let Some((seen, anon_pages)) = self.tree() else {
            self.ended = true;
            return None;
        };
        let previous = self.previous.replace((now, seen.clone()));
        let (at, before) = previous?;
        let spent = self.spent(&before, &seen);
        let elapsed = now.duration_since(at).as_secs_f64();
        let one_core = if elapsed > 0.0 {
            spent as f64 / self.units.ticks_per_second as f64 / elapsed * 100.0
        } else {
            0.0
        };
        Some(json!({
            "pid": self.anchor.pid,
            "processes": seen.len(),
            "cpu": {
                "usage": round2(one_core / self.units.cpus as f64),
                "usage_one_core": round2(one_core),
            },
            "memory": {
                "anon_mib": (anon_pages * self.units.page_size + MIB / 2) / MIB,
            },
        }))
    }

    /// The clock ticks the tree took between `before` and `now`. Each process
    /// counts its own difference, a new one all its time. A process gone
    /// since `before` waits, with what already counted of it, for that time to
    /// show again in the `reaped` of its nearest ancestor still there, which
    /// it is then taken from.
    fn spent(&mut self, before: &HashMap<Key, Seen>, now: &HashMap<Key, Seen>) -> u64 {
        for (key, seen) in before {
            if !now.contains_key(key) {
                self.pending.insert(
                    *key,
                    Pending {
                        parent: seen.parent,
                        counted: seen.own + seen.reaped,
                        readings: 0,
                    },
                );
            }
        }
        let mut spent = 0;
        let mut jumps = HashMap::new();
        for (key, seen) in now {
            if let Some(old) = before.get(key) {
                spent += seen.own.saturating_sub(old.own);
                jumps.insert(*key, seen.reaped.saturating_sub(old.reaped));
            } else if let Some(missed) = self.pending.remove(key) {
                // Missed by a reading, not gone: it resumes where it was.
                spent += (seen.own + seen.reaped).saturating_sub(missed.counted);
            } else {
                spent += seen.own + seen.reaped;
            }
        }
        // What the gone processes already counted comes off their ancestors'
        // jumps, as far as each jump goes.
        let keys: Vec<Key> = self.pending.keys().copied().collect();
        for key in keys {
            let Some(ancestor) = self.present_ancestor(key, now) else {
                continue;
            };
            let (Some(jump), Some(pending)) =
                (jumps.get_mut(&ancestor), self.pending.get_mut(&key))
            else {
                continue;
            };
            let taken = (*jump).min(pending.counted);
            *jump -= taken;
            pending.counted -= taken;
        }
        spent += jumps.values().sum::<u64>();
        self.pending.retain(|_, pending| {
            pending.readings += 1;
            pending.counted > 0 && pending.readings < PENDING_READINGS
        });
        spent
    }

    /// The nearest ancestor of the pending process `key` still in `now`.
    fn present_ancestor(&self, key: Key, now: &HashMap<Key, Seen>) -> Option<Key> {
        let mut parent = self.pending.get(&key)?.parent;
        // Each step goes up one generation, among processes gone: no loop.
        for _ in 0..=self.pending.len() {
            let candidate = parent?;
            if now.contains_key(&candidate) {
                return Some(candidate);
            }
            parent = self.pending.get(&candidate)?.parent;
        }
        None
    }

    /// The tree's processes and their anonymous pages, `None` when the root
    /// is gone or is not the anchor.
    fn tree(&self) -> Option<(HashMap<Key, Seen>, u64)> {
        let processes = self.sources.tree(self.anchor)?;
        let keys: HashMap<u32, Key> = processes
            .iter()
            .map(|p| {
                let key = Key {
                    pid: p.pid,
                    start: p.start,
                };
                (p.pid, key)
            })
            .collect();
        let mut anon_pages = 0;
        let mut seen = HashMap::with_capacity(processes.len());
        for (i, p) in processes.iter().enumerate() {
            anon_pages += p.anon_pages;
            let parent = (i > 0).then(|| keys.get(&p.ppid).copied()).flatten();
            seen.insert(
                keys[&p.pid],
                Seen {
                    parent,
                    own: p.own,
                    reaped: p.reaped,
                },
            );
        }
        Some((seen, anon_pages))
    }
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}
