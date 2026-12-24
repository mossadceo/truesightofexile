//! Loaded maps and remembered guides use the same search terms and recruit
//! filters. Only text and map state can outlive a snapshot.
use super::*;
use crate::atlas_revealer::{reader::Node, recruits, settings::biome_matches};
use std::{borrow::Cow, collections::HashMap};

pub(super) struct MapContent {
    pub tags: Vec<Tag>,
    pub text: Arc<MapText>,
}

pub(super) struct MapText {
    pub biome: u8,
    pub state: State,
    names: Arc<MapNames>,
    terms: Vec<String>,
    troop: Option<usize>,
}

struct MapNames {
    display: String,
    id: String,
    key: String,
    stock: Option<String>,
    outpost: bool,
}

pub(super) struct SearchResult<'a> {
    pub name: Cow<'a, str>,
    pub recruit: bool,
    pub found: bool,
    key: Cow<'a, str>,
}

impl MapContent {
    pub fn index(nodes: &[Node]) -> Vec<Self> {
        // A large Atlas repeats a few hundred names over thousands of nodes.
        // A late or localized name can differ even when the map ID is the same.
        let mut names = HashMap::new();
        nodes
            .iter()
            .map(|node| {
                let key = (node.id.as_str(), node.name.as_str());
                let shared = names.entry(key).or_insert_with(|| {
                    Arc::new(MapNames {
                        id: normalize(&node.id),
                        display: node.name.clone(),
                        key: normalize(&node.name),
                        stock: stock_name(&node.id).map(normalize),
                        outpost: node.id == recruits::OUTPOST,
                    })
                });
                Self::new(node, Arc::clone(shared))
            })
            .collect()
    }

    fn new(node: &Node, names: Arc<MapNames>) -> Self {
        let tags = tags(node);
        let terms = display_tags(&tags, false)
            .map(|tag| &tag.name)
            .chain(&node.content_labels)
            .map(|term| normalize(term))
            .collect();
        let text = Arc::new(MapText {
            names,
            biome: node.biome,
            state: node.state,
            terms,
            troop: node.recruit_row.and_then(recruits::troop),
        });
        Self { tags, text }
    }
}

impl MapText {
    pub fn name(&self) -> &str {
        &self.names.display
    }

    pub fn lookup(
        &self,
        query: &[String],
        settings: &AtlasSettings,
        lang: Language,
        index: Option<usize>,
    ) -> Option<SearchResult<'_>> {
        let recruit = self.names.outpost && settings.show_recruits;
        let mut alternate_name = None;
        let name = if recruit {
            let troop = self.troop?;
            if self.state == State::Completed || settings.recruit_filter.get(troop) != Some(&true) {
                return None;
            }
            let (ru, en, _) = recruits::TROOPS[troop];
            if !query.is_empty() {
                alternate_name = Some(normalize(lang.text(en, ru)));
            }
            Cow::Owned(format!(
                "{} · {}",
                lang.text("Наём", "Recruit"),
                lang.text(ru, en)
            ))
        } else if self.name().is_empty() {
            let index = index?;
            Cow::Owned(format!(
                "{} [{index}]",
                lang.text("Неизвестная карта", "Unknown Map")
            ))
        } else {
            Cow::Borrowed(self.name())
        };
        let key = match &name {
            Cow::Borrowed(_) => Cow::Borrowed(self.names.key.as_str()),
            Cow::Owned(label) => Cow::Owned(normalize(label)),
        };
        let found = query.is_empty()
            || query.iter().any(|term| {
                key.contains(term)
                    || self.names.id.contains(term)
                    || (recruit && self.names.key.contains(term))
                    || alternate_name.as_ref().is_some_and(|s| s.contains(term))
                    || self.names.stock.as_ref().is_some_and(|s| s.contains(term))
                    || self.has(term)
                    || biome_matches(self.biome, term)
            });
        Some(SearchResult {
            name,
            key,
            recruit,
            found,
        })
    }

    pub fn group_names<'a>(&'a self, result: &'a SearchResult<'_>) -> [&'a str; 3] {
        [
            &self.names.id,
            &result.key,
            self.names.stock.as_deref().unwrap_or(&result.key),
        ]
    }

    pub fn has(&self, term: &str) -> bool {
        self.terms.iter().any(|entry| entry.contains(term))
    }
}
