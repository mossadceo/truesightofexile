//! A recording extends the original graph JSON with client-local geometry.
//! The live probe and replay both go through the same plan and paint functions.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{error::Error, io::Write, path::Path};

#[derive(Serialize, Deserialize)]
pub(in crate::atlas_revealer) struct Capture {
    // Keep the wire fields explicit. serde(flatten) buffers every node and edge
    // before deserializing them a second time on large recordings.
    nodes: Vec<crate::atlas_revealer::reader::Node>,
    edges: Option<Vec<[Grid; 2]>>,
    #[serde(default)]
    unread_nodes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<View>,
}

#[derive(Serialize, Deserialize)]
struct View {
    size: Screen,
    // Snapshot order, including a null for each unreadable rectangle.
    rects: Vec<Option<Rect>>,
    cursor: Option<Screen>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    preview: Vec<(Grid, [Option<usize>; 2])>,
}

fn valid_rect((at, size): &Rect) -> bool {
    at.iter().chain(size).all(|v| v.abs() < 1_000_000.0)
}

impl View {
    fn validate(&self, nodes: usize) -> Result<(), &'static str> {
        if self.rects.len() != nodes {
            return Err("Atlas rectangle count differs from the node count");
        }
        if self.size.iter().any(|v| !(1..=65535).contains(v))
            || !self.rects.iter().flatten().all(valid_rect)
        {
            return Err("Invalid Atlas client geometry");
        }
        if self.cursor.is_some_and(|p| !inside(self.size, p))
            || self
                .preview
                .iter()
                .any(|(_, rewards)| rewards.iter().flatten().any(|&i| !ritual::valid_reward(i)))
        {
            return Err("Invalid Atlas cursor or reward");
        }
        Ok(())
    }

    fn render(
        &self,
        cache: &Cache,
        prepared: &Prepared,
        settings: &AtlasSettings,
        lang: Language,
    ) -> Result<(Frame, Option<Grid>), &'static str> {
        self.validate(cache.snapshot.nodes.len())?;
        let bounds = Bounds {
            x: 0,
            y: 0,
            width: self.size[0],
            height: self.size[1],
        };
        let rects = cache
            .snapshot
            .nodes
            .iter()
            .zip(&self.rects)
            .filter_map(|(node, rect)| Some((node.grid, (*rect)?)))
            .collect();
        let mut frame = cache.paint(bounds, settings, lang, &rects, prepared);
        let hover = self
            .cursor
            .and_then(|cursor| cache.snapshot.hovered_start(&rects, cursor));
        if settings.predict_ritual && hover.is_some() && !self.preview.is_empty() {
            let rewards = self.preview.iter().copied().collect();
            cache.paint_ritual(
                &rects,
                bounds,
                settings,
                Some(&rewards),
                &ritual::Selection::default(),
                &mut frame.marks,
            );
        }
        Ok((frame, hover))
    }
}

fn inside([w, h]: Screen, [x, y]: Screen) -> bool {
    (0..w).contains(&x) && (0..h).contains(&y)
}

pub(in crate::atlas_revealer) fn run(
    path: &Path,
    settings: &AtlasSettings,
    lang: Language,
) -> Result<(), Box<dyn Error>> {
    let capture: Capture = serde_json::from_slice(&std::fs::read(path)?)?;
    capture.inspect(settings, lang)?;
    crate::atlas_revealer::perf::flush();
    Ok(())
}

impl Capture {
    pub(in crate::atlas_revealer) fn record(
        game: &Game,
        session: WorldSession,
        panel: Panel,
        bounds: Bounds,
        snapshot: Snapshot,
        live: Option<&Live>,
    ) -> Result<Self, Box<dyn Error>> {
        let picture = Picture::sample(game, panel, bounds, &snapshot, Instant::now());
        let positions = Geometry::default().project(game, &snapshot, &picture);
        let size = [bounds.width, bounds.height];
        let cursor = crate::platform::cursor(bounds).filter(|&p| inside(size, p));
        if !game.is_current(session)
            || !Panel::find(game, session).is_some_and(|current| current.contains_snapshot(panel))
        {
            return Err("Atlas changed during capture".into());
        }
        let preview = live
            .zip(cursor)
            .and_then(|(live, cursor)| {
                Some(live.preview(snapshot.hovered_start(&positions, cursor)?))
            })
            .unwrap_or_default()
            .into_iter()
            .collect();
        let view = View {
            size,
            rects: snapshot
                .nodes
                .iter()
                .map(|node| positions.get(&node.grid).copied().filter(valid_rect))
                .collect(),
            cursor,
            preview,
        };
        view.validate(snapshot.nodes.len())?;
        Ok(Self {
            nodes: snapshot.nodes,
            edges: snapshot.edges,
            unread_nodes: snapshot.unread_nodes,
            view: Some(view),
        })
    }

    pub(in crate::atlas_revealer) fn save(&self) -> Result<(), Box<dyn Error>> {
        let dir = Path::new("target/diagnostics");
        std::fs::create_dir_all(dir)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let path = dir.join(format!("atlas-{stamp}.json"));
        let mut writer = std::io::BufWriter::new(std::fs::File::create_new(&path)?);
        serde_json::to_writer(&mut writer, self)?;
        writer.flush()?;
        println!("Saved {}", path.display());
        Ok(())
    }

    fn split(self) -> (Snapshot, Option<View>) {
        (
            Snapshot {
                nodes: self.nodes,
                edges: self.edges,
                unread_nodes: self.unread_nodes,
            },
            self.view,
        )
    }

    pub(in crate::atlas_revealer) fn inspect(
        self,
        settings: &AtlasSettings,
        lang: Language,
    ) -> Result<(), Box<dyn Error>> {
        let (snapshot, view) = self.split();
        if snapshot.nodes.is_empty() {
            return Err("Empty Atlas snapshot".into());
        }
        let session = WorldSession {
            state: 0,
            area: 0,
            hash: 0,
        };
        let cache = Cache::new(session, Panel::fixture(), Instant::now(), snapshot, None);
        let prepared = cache.prepare(settings, lang);
        let count = prepared.maps.iter().filter(|m| m.visible).count();
        println!(
            "Routes {}, segments {}",
            prepared.starts.values().map(Vec::len).sum::<usize>(),
            prepared.segments.len()
        );
        println!(
            "Nodes {}, unique {}, edges {}, matching {}",
            cache.snapshot.nodes.len(),
            cache.states.len(),
            cache.snapshot.edge_count_label(),
            count
        );
        if view.is_some() || cache.snapshot.edges.is_none() || cache.snapshot.unread_nodes > 0 {
            println!(
                "Links confirmed: {}, unread map nodes: {}",
                cache.snapshot.edges.is_some(),
                cache.snapshot.unread_nodes
            );
        }
        for axis in 0..2 {
            let coords = cache.states.keys().map(|g| g[axis]);
            println!(
                "{} {}..={}",
                ["X", "Y"][axis],
                coords.clone().min().unwrap(),
                coords.max().unwrap()
            );
        }
        let Some(view) = view else {
            return Ok(());
        };
        let mut counts = BTreeMap::<u8, usize>::new();
        let mut visible = BTreeMap::<u8, usize>::new();
        for n in &cache.snapshot.nodes {
            *counts.entry(n.biome).or_default() += 1;
        }
        for item in prepared.maps.iter().filter(|item| item.visible) {
            *visible
                .entry(cache.snapshot.nodes[item.index].biome)
                .or_default() += 1;
        }
        println!("Biomes loaded {counts:?}, matching {visible:?}");
        let (frame, hover) = view.render(&cache, &prepared, settings, lang)?;
        let lines = frame
            .marks
            .iter()
            .filter(|mark| matches!(mark, Mark::Line { .. }))
            .count();
        let labels = frame
            .marks
            .iter()
            .filter(|mark| matches!(mark, Mark::Label { .. }))
            .count();
        println!("Atlas frame line marks: {lines}");
        println!(
            "Marks {}, labels {labels}, hover {hover:?}, digest {}",
            frame.marks.len(),
            fingerprint(&cache, &prepared, &frame)?
        );
        Ok(())
    }
}

fn fingerprint(cache: &Cache, prepared: &Prepared, frame: &Frame) -> serde_json::Result<String> {
    // Include offscreen matches and route geometry as well as ordered draw commands.
    let nodes: Vec<_> = prepared
        .maps
        .iter()
        .filter(|item| item.visible)
        .map(|item| {
            (
                cache.snapshot.nodes[item.index].grid,
                item.selected,
                item.search_match,
            )
        })
        .collect();
    let paths: Vec<_> = prepared.segments.iter().collect();
    let bytes = serde_json::to_vec(&(nodes, paths, &frame.marks))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn capture() -> Capture {
        let map = |i, name, state| {
            json!({
                "widget":{"index":i}, "grid":[i,0], "id":name,"name":name,
                "state":state, "biome":0, "badges":[], "badge_widgets":[],
                "content_labels":[], "tokens":[]
            })
        };
        serde_json::from_value(json!({
            "nodes":[map(1,"Canal","Accessible"), map(2,"Beach","Locked")],
            "edges":[[[1,0],[2,0]]],
            "view":{
                "size":[1280,720],
                "rects":[[[100,180],[40,40]],[[300,180],[40,40]]],
                "cursor":[120,200],
                "preview":[[[2,0],[0,null]]]
            }
        }))
        .unwrap()
    }

    #[test]
    fn replay_uses_local_geometry_and_preserves_ordered_lines_labels_and_hover() {
        let mut capture = capture();
        capture.nodes[0].widget.address = 99999;
        let bytes = serde_json::to_string(&capture).unwrap();
        assert!(!bytes.contains("address") && !bytes.contains("99999"));
        let capture: Capture = serde_json::from_str(&bytes).unwrap();
        assert_eq!(capture.nodes[0].widget.address, 0);
        let (snapshot, view) = capture.split();
        let mut view = view.unwrap();
        let cache = Cache::new(
            WorldSession {
                state: 0,
                area: 0,
                hash: 0,
            },
            Panel::fixture(),
            Instant::now(),
            snapshot,
            None,
        );
        let mut settings = AtlasSettings {
            nudge: [0., 0.],
            graph_offset: [0., 0.],
            show_graph: true,
            predict_ritual: true,
            ..Default::default()
        };
        let draw = |view: &View, settings: &AtlasSettings| {
            let plan = cache.prepare(settings, Language::En);
            let (frame, hover) = view.render(&cache, &plan, settings, Language::En).unwrap();
            let digest = fingerprint(&cache, &plan, &frame).unwrap();
            (frame, hover, digest)
        };
        let (frame, hover, digest) = draw(&view, &settings);
        assert_eq!(hover, Some([1, 0]));
        assert!(matches!(
            frame.marks[0],
            Mark::Line {
                from: [120, 200],
                to: [320, 200],
                ..
            }
        ));
        assert!(
            frame
                .marks
                .iter()
                .any(|m| matches!(m,Mark::Label{at:[120,200],text,..} if text=="Canal"))
        );
        assert!(
            matches!(frame.marks.last(),Some(Mark::Label{text,..}) if text == ritual::reward_name(0))
        );
        assert_eq!(digest, draw(&view, &settings).2);
        settings.predict_ritual = false;
        assert_ne!(digest, draw(&view, &settings).2);
        settings.predict_ritual = true;
        view.cursor = Some([320, 200]); // a locked node cannot start a prediction
        let (without_preview, hover, _) = draw(&view, &settings);
        assert_eq!(hover, None);
        assert_eq!(without_preview.marks.len() + 1, frame.marks.len());
        view.rects[0] = None;
        assert!(
            !draw(&view, &settings)
                .0
                .marks
                .iter()
                .any(|m| matches!(m, Mark::Line { .. }))
        );
    }

    #[test]
    fn distant_maps_keep_their_graph_slot_without_invalidating_the_view() {
        let mut view = capture().view.unwrap();
        let distant = Some(([-1_358_060.5, -368_529.1], [32.4, 32.4]));
        view.rects[0] = distant;
        assert!(view.validate(2).is_err());
        view.rects[0] = distant.filter(valid_rect);
        assert!(view.rects[0].is_none());
        assert!(view.validate(2).is_ok());
    }

    #[test]
    fn rejects_partial_geometry_and_out_of_range_indexes_before_painting() {
        let mut view = capture().view.unwrap();
        assert!(view.validate(2).is_ok());
        assert!(view.validate(1).is_err());
        view.cursor = Some([1280, 3]);
        assert!(view.validate(2).is_err());
        view.cursor = None;
        view.preview[0].1[1] = Some(usize::MAX);
        assert!(view.validate(2).is_err());
        view.preview.clear();
        view.rects[0].as_mut().unwrap().0[1] = f32::NAN;
        assert!(view.validate(2).is_err());
    }

    #[test]
    fn replay_distinguishes_unread_links_from_a_confirmed_empty_graph() {
        let (mut snapshot, _) = capture().split();
        assert_eq!(snapshot.edge_count_label(), "1");
        snapshot.edges = None;
        assert_eq!(snapshot.edge_count_label(), "?");
        snapshot.edges = Some(Vec::new());
        assert_eq!(snapshot.edge_count_label(), "0");
    }

    #[test]
    fn old_graph_only_recordings_do_not_need_a_screen_or_a_cursor() {
        let mut json = serde_json::to_value(capture().split().0).unwrap();
        json.as_object_mut().unwrap().remove("unread_nodes");
        let graph: Capture = serde_json::from_value(json).unwrap();
        let (snapshot, view) = graph.split();
        assert!(view.is_none());
        assert_eq!(snapshot.links().len(), 1);
        assert_eq!(snapshot.unread_nodes, 0);
    }
}
