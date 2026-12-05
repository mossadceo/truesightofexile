use crate::{game::Point, overlay::ReportWindow, settings::Settings};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const HISTORY_LIMIT: usize = 180;
const HISTORY_MS: u128 = 120_000;
const HISTORY_BYTES: usize = 1024 * 1024;
const REPORT_LIMIT: usize = 32;
const POINT_LIMIT: usize = 512;
static HISTORY: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
static TERRAIN: Mutex<Option<Value>> = Mutex::new(None);
static SCREENSHOT: Mutex<()> = Mutex::new(());

struct Event {
    at: u128,
    topic: &'static str,
    value: Value,
    bytes: usize,
}

pub fn terrain(value: Value) {
    *TERRAIN.lock().unwrap() = Some(value.clone());
    event("terrain", value);
}

pub fn current_terrain(instance: u32) -> Option<Value> {
    TERRAIN
        .lock()
        .unwrap()
        .as_ref()
        .filter(|value| value["instance"] == instance)
        .cloned()
}

fn timestamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub fn event(topic: &'static str, value: Value) {
    let mut history = HISTORY.lock().unwrap();
    let now = timestamp();
    history.retain(|event| now.saturating_sub(event.at) <= HISTORY_MS);
    if history
        .iter()
        .rev()
        .find(|event| event.topic == topic)
        .is_some_and(|event| event.value == value && now.saturating_sub(event.at) < 15_000)
    {
        return;
    }
    let bytes = value.to_string().len();
    if bytes > HISTORY_BYTES {
        return;
    }
    let mut total = bytes + history.iter().map(|event| event.bytes).sum::<usize>();
    while total > HISTORY_BYTES || history.len() >= HISTORY_LIMIT {
        if let Some(event) = history.pop_front() {
            total -= event.bytes;
        }
    }
    history.push_back(Event {
        at: now,
        topic,
        value,
        bytes,
    });
}

pub fn point_counts(points: &[Point]) -> BTreeMap<&str, usize> {
    let mut counts = BTreeMap::new();
    for point in points {
        *counts.entry(point.style.as_str()).or_default() += 1;
    }
    counts
}

pub fn points(points: &[Point]) -> Value {
    json!({
        "total": points.len(),
        "by_style": point_counts(points),
        "sample": points.iter().take(POINT_LIMIT).map(|p| json!({
            "id": p.id, "role": p.kind.style(), "style": p.style, "name": p.name,
            "position": [p.position.x, p.position.y, p.position.z], "sockets": p.sockets,
        })).collect::<Vec<_>>(),
    })
}

#[derive(Default)]
pub struct EntityScan {
    pub tables: [Option<u32>; 2],
    counts: BTreeMap<&'static str, usize>,
    candidates: Vec<Value>,
}

impl EntityScan {
    #[allow(clippy::too_many_arguments)]
    pub fn candidate(
        &mut self,
        id: u32,
        path: &str,
        icon: &str,
        sleeping: bool,
        rarity: Option<u32>,
        reason: &'static str,
        position: Option<crate::game::Position>,
    ) {
        *self.counts.entry(reason).or_default() += 1;
        if self.candidates.len() < 32 {
            self.candidates.push(
                json!({"id": id, "path": path, "icon": icon, "sleeping": sleeping,
                "rarity": rarity, "result": reason, "position": position.map(|p| [p.x,p.y,p.z])}),
            );
        }
    }

    pub fn record(self, instance: u32, checked: usize, points: &[Point]) {
        event(
            "radar_scan",
            json!({
                "instance": instance, "checked": checked, "table_sizes": self.tables,
                "by_style": point_counts(points), "candidate_outcomes": self.counts, "candidates": self.candidates,
            }),
        );
    }
}

pub struct Capture {
    pub at: u128,
    pub screenshot: Result<(u32, u32, Vec<u8>), String>,
    pub settings: Settings,
    pub state: Value,
    pub events: Value,
}

impl Capture {
    pub fn new(settings: &Settings, state: Value) -> Self {
        let at = timestamp();
        let events =
            json!(HISTORY.lock().unwrap().iter()
            .filter(|event| at.saturating_sub(event.at) <= HISTORY_MS)
            .map(|event| json!({"unix_ms": event.at, "topic": event.topic, "data": event.value}))
            .collect::<Vec<_>>());
        Self {
            at,
            screenshot: Err("no visible game window".into()),
            settings: settings.clone(),
            state,
            events,
        }
    }

    pub fn save(mut self, screenshot: Option<ReportWindow>) -> mpsc::Receiver<io::Result<PathBuf>> {
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            if let Some(window) = screenshot {
                let (send_image, receive_image) = mpsc::sync_channel(1);
                std::thread::spawn(move || {
                    let result = SCREENSHOT
                        .try_lock()
                        .map_err(|_| "a previous game screenshot is still running".to_owned())
                        .and_then(|_guard| window.screenshot().map_err(|error| error.to_string()));
                    let _ = send_image.send(result);
                });
                self.screenshot = receive_image
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap_or_else(|error| Err(format!("game screenshot unavailable: {error}")));
            }
            let result = std::env::current_exe()
                .and_then(|exe| self.write(&exe.with_file_name("bug-reports")));
            let _ = send.send(result);
        });
        receive
    }

    fn write(self, root: &Path) -> io::Result<PathBuf> {
        fs::create_dir_all(root)?;
        let reports = fs::read_dir(root)?.try_fold(0, |count, entry| {
            let entry = entry?;
            Ok::<_, io::Error>(count + usize::from(entry.file_type()?.is_dir()))
        })?;
        if reports >= REPORT_LIMIT {
            return Err(io::Error::other("bug-reports: limit of 32 reports reached"));
        }
        let id = format!("{}-{}", self.at, std::process::id());
        let staging = root.join(format!(".{id}.pending"));
        let path = root.join(id);
        fs::create_dir(&staging)?;
        let result = (|| {
            let screenshot_error = self
                .screenshot
                .and_then(|(width, height, pixels)| {
                    write_image(&staging.join("screenshot.png"), width, height, &pixels)
                        .map_err(|error| error.to_string())
                })
                .err();
            if screenshot_error.is_some() {
                let _ = fs::remove_file(staging.join("screenshot.png"));
            }
            write_json(
                &staging.join("report.json"),
                &json!({
                    "schema": 1, "version": env!("CARGO_PKG_VERSION"), "unix_ms": self.at,
                    "screenshot_error": screenshot_error, "state": self.state,
                }),
            )?;
            write_json(&staging.join("settings.json"), &self.settings)?;
            write_json(&staging.join("events.json"), &self.events)?;
            fs::rename(&staging, &path)
        })();
        if result.is_err() {
            for name in [
                "screenshot.png",
                "report.json",
                "settings.json",
                "events.json",
            ] {
                let _ = fs::remove_file(staging.join(name));
            }
            let _ = fs::remove_dir(staging);
        }
        result.map(|()| path)
    }
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    serde_json::to_writer_pretty(&mut file, value)?;
    file.flush()
}

fn write_image(path: &Path, width: u32, height: u32, pixels: &[u8]) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    file.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_report_when_screenshot_is_unavailable() {
        let root = Path::new("target/diagnostics").join(format!(
            "report-test-{}-{}",
            std::process::id(),
            timestamp()
        ));
        let capture = Capture {
            at: timestamp(),
            screenshot: Err("capture unavailable".into()),
            settings: Settings::default(),
            state: json!({"radar": "hidden"}),
            events: json!([]),
        };
        let path = capture.write(&root).unwrap();
        let report: Value =
            serde_json::from_slice(&fs::read(path.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["screenshot_error"], "capture unavailable");
        assert_eq!(report["state"]["radar"], "hidden");
        assert!(path.join("settings.json").is_file() && path.join("events.json").is_file());
        for name in ["report.json", "settings.json", "events.json"] {
            fs::remove_file(path.join(name)).unwrap();
        }
        fs::remove_dir(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
