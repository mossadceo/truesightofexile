//! Loaded maps and remembered guides use the same search terms and recruit
//! filters. Only text and map state can outlive a snapshot.
use super::*;
use crate::atlas_revealer::{reader::Node, recruits, settings::biome_matches};
use std::borrow::Cow;

pub(super) struct MapContent {
    pub tags: Vec<Tag>,
    pub text: Arc<MapText>,
}

pub(super) struct MapText {
    pub name: String,
    pub biome: u8,
    pub state: State,
    id: String,
    key: String,
    stock: Option<String>,
    terms: Vec<String>,
    outpost: bool,
    troop: Option<usize>,
}

pub(super) struct SearchResult<'a> {
    pub name: Cow<'a, str>,
    pub recruit: bool,
    pub found: bool,
    key: Cow<'a, str>,
}

impl MapContent {
    pub fn new(node: &Node) -> Self {
        let tags = tags(node);
        let terms = display_tags(&tags, false)
            .map(|tag| &tag.name)
            .chain(&node.content_labels)
            .map(|term| normalize(term))
            .collect();
        let text = Arc::new(MapText {
            id: normalize(&node.id),
            name: node.name.clone(),
            key: normalize(&node.name),
            stock: stock_name(&node.id).map(normalize),
            biome: node.biome,
            state: node.state,
            terms,
            outpost: node.id == recruits::OUTPOST,
            troop: node.recruit_row.and_then(recruits::troop),
        });
        Self { tags, text }
    }
}

impl MapText {
    pub fn lookup(
        &self,
        query: &[String],
        settings: &AtlasSettings,
        lang: Language,
        index: Option<usize>,
    ) -> Option<SearchResult<'_>> {
        let recruit = self.outpost && settings.show_recruits;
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
        } else if self.name.is_empty() {
            let index = index?;
            Cow::Owned(format!(
                "{} [{index}]",
                lang.text("Неизвестная карта", "Unknown Map")
            ))
        } else {
            Cow::Borrowed(self.name.as_str())
        };
        let key = match &name {
            Cow::Borrowed(_) => Cow::Borrowed(self.key.as_str()),
            Cow::Owned(label) => Cow::Owned(normalize(label)),
        };
        let found = query.is_empty()
            || query.iter().any(|term| {
                key.contains(term)
                    || self.id.contains(term)
                    || (recruit && self.key.contains(term))
                    || alternate_name.as_ref().is_some_and(|s| s.contains(term))
                    || self.stock.as_ref().is_some_and(|s| s.contains(term))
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
            &self.id,
            &result.key,
            self.stock.as_deref().unwrap_or(&result.key),
        ]
    }

    pub fn has(&self, term: &str) -> bool {
        self.terms.iter().any(|entry| entry.contains(term))
    }
}
