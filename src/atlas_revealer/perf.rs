use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

thread_local! {
    static READS: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}
static ENABLED: OnceLock<bool> = OnceLock::new();
static SAMPLES: Mutex<BTreeMap<&'static str, Samples>> = Mutex::new(BTreeMap::new());

#[derive(Default)]
struct Samples {
    times: Vec<Duration>,
    reads: u64,
    bytes: u64,
}

pub(crate) struct Scope {
    name: &'static str,
    start: Instant,
    reads: bool,
}

pub(crate) fn scope(name: &'static str) -> Option<Scope> {
    start(name, false)
}

pub(crate) fn read_scope(name: &'static str) -> Option<Scope> {
    start(name, true)
}

fn start(name: &'static str, reads: bool) -> Option<Scope> {
    if !*ENABLED.get_or_init(|| std::env::var_os("TSOE_ATLAS_PERF").is_some()) {
        return None;
    }
    if reads {
        READS.set(Some((0, 0)));
    }
    Some(Scope {
        name,
        start: Instant::now(),
        reads,
    })
}

pub(crate) fn record_read(size: usize) {
    if let Some((calls, bytes)) = READS.get() {
        READS.set(Some((calls + 1, bytes + size as u64)));
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        let duration = self.start.elapsed();
        let mut stages = SAMPLES.lock().unwrap();
        let samples = stages.entry(self.name).or_default();
        samples.times.push(duration);
        if self.reads
            && let Some((calls, bytes)) = READS.replace(None)
        {
            samples.reads += calls;
            samples.bytes += bytes;
        }
        if samples.times.len() >= 120 {
            print(self.name, std::mem::take(samples));
        }
    }
}

pub(crate) fn flush() {
    for (name, samples) in std::mem::take(&mut *SAMPLES.lock().unwrap()) {
        if !samples.times.is_empty() {
            print(name, samples);
        }
    }
}

fn print(name: &str, mut samples: Samples) {
    samples.times.sort_unstable();
    let len = samples.times.len();
    let ms = |i: usize| samples.times[i].as_secs_f64() * 1000.0;
    eprintln!(
        "AtlasPerf stage={name} count={len} p50_ms={:.3} p95_ms={:.3} reads={} requested_bytes={}",
        ms(len / 2),
        ms(len * 95 / 100),
        samples.reads,
        samples.bytes
    );
}
