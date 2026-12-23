//! Opt-in timing of active work, before the cadence sleep. No captured
//! images, settings, or addresses are included in these samples.
use super::{Delivery, Duration, Mode};
use std::collections::BTreeMap;

const BATCH: usize = 600;

#[derive(Default)]
pub(super) struct Timings(BTreeMap<&'static str, Batch>);

#[derive(Default)]
struct Batch {
    times: Vec<Duration>,
    draws: usize,
    reused: usize,
    recovering: usize,
}

impl Timings {
    pub fn record(&mut self, mode: Mode, delivery: Delivery, elapsed: Duration) {
        let name = match mode {
            Mode::Radar => "radar",
            Mode::Atlas => "atlas",
            Mode::Prices => "prices",
            Mode::Hidden(_) => "hidden",
        };
        let batch = self.0.entry(name).or_default();
        batch.times.push(elapsed);
        match delivery {
            Delivery::Drawn => batch.draws += 1,
            Delivery::Reused => batch.reused += 1,
            Delivery::Recovering => batch.recovering += 1,
            Delivery::Hidden => (),
        }
        if batch.times.len() == BATCH {
            std::mem::take(batch).emit(name);
        }
    }

    pub fn flush(self) {
        for (name, batch) in self.0 {
            batch.emit(name);
        }
    }
}

impl Batch {
    fn emit(mut self, name: &str) {
        let n = self.times.len();
        if n == 0 {
            return;
        }
        self.times.sort_unstable();
        let ms = |p: usize| self.times[(p * n).div_ceil(100) - 1].as_secs_f64() * 1000.;
        eprintln!(
            "FramePerf mode={name} count={n} draws={} reused={} recovering={} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3}",
            self.draws,
            self.reused,
            self.recovering,
            ms(50),
            ms(95),
            ms(99)
        );
    }
}

#[test]
fn separates_modes_and_bounds_the_sample_buffer() {
    let mut trace = Timings::default();
    for _ in 0..BATCH - 1 {
        trace.record(Mode::Radar, Delivery::Reused, Duration::ZERO);
    }
    trace.record(Mode::Prices, Delivery::Drawn, Duration::from_millis(1));
    assert_eq!(trace.0["radar"].reused, BATCH - 1);
    trace.record(Mode::Radar, Delivery::Drawn, Duration::ZERO);
    assert!(trace.0["radar"].times.is_empty());
    assert_eq!(trace.0["prices"].draws, 1);
    trace.flush();
}
