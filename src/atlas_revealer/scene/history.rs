use super::*;

#[derive(Default)]
pub(super) struct SearchHistory {
    pub(super) owner: Option<WorldSession>,
    pub(super) maps: BTreeMap<Grid, Arc<MapText>>,
}

impl SearchHistory {
    pub(super) fn observe(&mut self, cache: &Cache) {
        let owner = cache.session;
        if self.owner != Some(owner) {
            self.maps.clear();
            self.owner = Some(owner);
        }
        // Never retain widget pointers, screen positions or edges after a panel closes.
        for (node, content) in cache.snapshot.nodes.iter().zip(&cache.content) {
            if node.id.is_empty() || node.name.is_empty() {
                continue;
            }
            if self.maps.len() >= 65536 && !self.maps.contains_key(&node.grid) {
                continue;
            }
            self.maps.insert(node.grid, content.text.clone());
        }
    }

    pub(super) fn missing(
        &self,
        cache: &Cache,
        settings: &AtlasSettings,
        lang: Language,
    ) -> Vec<Grid> {
        let terms = query(&settings.search);
        let filtered = settings.biome_filter.contains(&true);
        self.maps
            .iter()
            .filter_map(|(&grid, m)| {
                if cache.states.contains_key(&grid)
                    || (settings.hide_completed && m.state == State::Completed)
                    || (filtered && settings.biome_filter.get(m.biome as usize) != Some(&true))
                {
                    return None;
                }
                let result = m.lookup(&terms, settings, lang, None)?;
                (result.found
                    && (result.recruit || !settings.hide_locked || m.state != State::Locked))
                    .then_some(grid)
            })
            .collect()
    }
}

impl SearchHistory {
    pub(super) fn paint_guide(
        &self,
        frame: &mut Frame,
        remembered: &[Grid],
        rects: &BTreeMap<Grid, Rect>,
        bounds: Bounds,
        lang: Language,
    ) {
        if !remembered.is_empty() {
            let fit = projection::estimate_atlas_projection(rects, bounds);
            let distance = |grid: Grid| {
                fit.map_or(0.0, |f| {
                    let [x, y] = f.project(grid);
                    (x - f64::from(bounds.width) / 2.).hypot(y - f64::from(bounds.height) / 2.)
                })
            };
            if let Some(&grid) = remembered
                .iter()
                .min_by(|&&a, &&b| distance(a).total_cmp(&distance(b)))
            {
                let name = self.maps[&grid].name();
                let prefix = lang.text("Из памяти", "Remembered");
                let mut label = format!("{prefix} · {name}");
                if fit.is_some() {
                    label.push_str(&format!(" [{}, {}]", grid[0], grid[1]));
                }
                paint::paint_search_guide(
                    &mut frame.marks,
                    fit.map(|f| f.project(grid)),
                    bounds,
                    (bounds.height / 56).clamp(16, 28),
                    &label,
                    grid,
                );
            }
        }
    }
}
