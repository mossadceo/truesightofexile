use super::*;

impl Cache {
    pub(super) fn ensure_prepared(&mut self, settings: &AtlasSettings, lang: Language) -> bool {
        if self.prepared.is_some() {
            return false;
        }
        self.prepared = Some(self.prepare(settings, lang));
        true
    }

    pub(super) fn prepare(&self, settings: &AtlasSettings, lang: Language) -> Prepared {
        #[cfg(feature = "diagnostics")]
        let _perf = crate::atlas_revealer::perf::scope("route_plan");
        let mut prepared = Prepared::default();
        let query = query(&settings.search);
        let filtered = settings.biome_filter.contains(&true);
        prepared.searching = filtered || !query.is_empty();
        let category_targets: Vec<_> = settings.groups.iter().map(group_targets).collect();
        for (index, (node, tags)) in self.snapshot.nodes.iter().zip(&self.content).enumerate() {
            let biome_match =
                !filtered || settings.biome_filter.get(node.biome as usize) == Some(&true);
            let linked = self.routes.links.get(&node.grid).map_or(0, Vec::len);
            if node.name.is_empty() && linked == 0 {
                continue;
            }
            let unknown;
            let name = if node.name.is_empty() {
                unknown = format!(
                    "{} [{}]",
                    lang.text("Неизвестная карта", "Unknown Map"),
                    node.widget.index
                );
                &unknown
            } else {
                &node.name
            };
            let mut search_content: Vec<_> = display_tags(tags, false)
                .map(|tag| tag.name.clone())
                .collect();
            search_content.extend(node.content_labels.iter().cloned());
            let recruit_label;
            let recruit =
                settings.show_recruits && node.id == crate::atlas_revealer::recruits::OUTPOST;
            let name = if recruit {
                let Some(i) = node
                    .recruit_row
                    .and_then(crate::atlas_revealer::recruits::troop)
                else {
                    continue;
                };
                if node.state == State::Completed || settings.recruit_filter.get(i) != Some(&true) {
                    continue;
                }
                let (ru, en, _) = crate::atlas_revealer::recruits::TROOPS[i];
                search_content.extend([name.clone(), ru.to_owned(), en.to_owned()]);
                recruit_label = format!("{} · {}", lang.text("Наём", "Recruit"), lang.text(ru, en));
                &recruit_label
            } else {
                name
            };
            let stock = stock_name(&node.id).unwrap_or(name);
            let found = query
                .iter()
                .any(|term| crate::atlas_revealer::settings::biome_matches(node.biome, term))
                || matches_search(&query, name, &search_content)
                || (stock != name && matches_search(&query, stock, &[]))
                || matches_search(&query, &node.id, &[]);
            let has = |term: &str| {
                search_content
                    .iter()
                    .any(|tag| tag.to_ascii_lowercase().contains(term))
            };
            let nexus = !is_arbiter(&node.id)
                && (has("corrupted nexus") || (has("corruption") && has("powerful map boss")));
            let names = [normalize(&node.id), normalize(name), normalize(stock)];
            let names = names.each_ref().map(String::as_str);
            let abyssal_depths = tags.iter().any(|tag| tag.name == "Abyssal Depths");
            let quest_content = tags.iter().filter_map(|tag| match tag.name.as_str() {
                "Great Beast" => Some("great beast"),
                "Immured Fury" => Some("immured fury"),
                _ => None,
            });
            let matches = |index: usize, group: &Group| {
                if group.kind == GroupKind::Search && !biome_match {
                    return false;
                }
                let targets = &category_targets[index];
                if abyssal_depths && group.name == "Abyss" && targets.contains("abyssal depths") {
                    return true;
                }
                if group.name == "Quests"
                    && group.kind == GroupKind::Named
                    && quest_content.clone().any(|name| targets.contains(name))
                {
                    return true;
                }
                matches_group(
                    group,
                    targets,
                    &names,
                    filtered || !query.is_empty(),
                    nexus,
                    has("grand mirror"),
                )
            };
            let selected_group = found
                .then(|| first_category(settings, true, matches))
                .flatten();
            // Explicit category targets remain visible alongside biome results.
            if !recruit && !biome_match && selected_group.is_none() {
                continue;
            }
            let route = selected_group.filter(|_| node.state != State::Completed);
            let visible_map = found
                && !(settings.hide_completed && node.state == State::Completed)
                && !(!recruit
                    && settings.hide_locked
                    && node.state == State::Locked
                    && route.is_none());

            if let Some(group) = route
                && let Some(path) = self.routes.path(node.grid, group.max_hops)
            {
                let color = path_color(group);
                prepared.add_path(&path, color, settings.hide_intermediate_maps);
                if path.len() > 1 {
                    prepared
                        .starts
                        .entry([path[0], path[1]])
                        .or_default()
                        .push((format!("{name} ({})", path.len() - 1), color));
                }
            }
            let group = if settings.only_selected_categories {
                selected_group
            } else {
                first_category(settings, false, matches)
            };
            prepared.maps.push(PreparedMap {
                index,
                name: name.clone(),
                group: group.map(|group| (group.text, group.background)),
                visible: visible_map,
                search_match: visible_map && biome_match && prepared.searching,
                // A manual search must work even when its route switch is off.
                selected: recruit || selected_group.is_some() || (prepared.searching && found),
                vaal: has("vaal beacon"),
                corruption: nexus || has("corruption"),
                ritual: has("ritual"),
            });
        }

        prepared
    }
}
#[derive(Default)]
pub(super) struct Prepared {
    pub(super) searching: bool,
    pub(super) remembered: Vec<Grid>,

    pub(super) segments: BTreeMap<[Grid; 2], Rgba>,
    pub(super) waypoints: BTreeMap<Grid, (Rgba, i32)>,
    pub(super) intermediate: BTreeSet<Grid>,
    pub(super) starts: BTreeMap<[Grid; 2], Vec<(String, Rgba)>>,
    pub(super) maps: Vec<PreparedMap>,
}

pub(super) struct PreparedMap {
    pub(super) index: usize,
    pub(super) name: String,
    pub(super) group: Option<(Rgba, Rgba)>,
    pub(super) visible: bool,
    pub(super) search_match: bool,
    pub(super) selected: bool,
    pub(super) vaal: bool,
    pub(super) corruption: bool,
    pub(super) ritual: bool,
}

impl Prepared {
    pub(super) fn add_path(&mut self, path: &[Grid], color: Rgba, hide_intermediate: bool) {
        let Some((&target, steps)) = path.split_last() else {
            return;
        };
        self.intermediate.extend(steps.iter().copied());
        for edge in path.windows(2) {
            self.segments.entry([edge[0], edge[1]]).or_insert(color);
        }
        for (index, &grid) in path.iter().enumerate() {
            if !hide_intermediate || grid == target {
                let start = index == 0;
                let marker = (
                    if start { ENTRY } else { color },
                    if grid == target {
                        5
                    } else if start {
                        4
                    } else {
                        2
                    },
                );
                self.waypoints
                    .entry(grid)
                    .and_modify(|previous| previous.1 = previous.1.max(marker.1))
                    .or_insert(marker);
            }
        }
    }
}

pub(super) fn first_category(
    settings: &AtlasSettings,
    selected_only: bool,
    matches: impl Fn(usize, &Group) -> bool,
) -> Option<&Group> {
    settings
        .groups
        .iter()
        .enumerate()
        .find(|(index, group)| (!selected_only || group.route) && matches(*index, group))
        .map(|(_, group)| group)
}
