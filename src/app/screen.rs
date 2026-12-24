//! Choose one layer per tick. Probes are lazy so an exclusive panel never
//! causes the underlying terrain or routes to be prepared for that frame.
use crate::{
    display::{Bounds, FrameUpdate},
    expedition::Prices,
    radar,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Focus {
    NoClient,
    Game,
    Companion,
    Away,
}

impl Focus {
    pub fn from_windows(game: Option<bool>, companion: bool) -> Self {
        match (game, companion) {
            (None, _) => Self::NoClient,
            (Some(true), _) => Self::Game,
            (Some(false), true) => Self::Companion,
            (Some(false), false) => Self::Away,
        }
    }

    pub fn accepts_input(self) -> bool {
        matches!(self, Self::Game | Self::Companion)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hidden {
    NoGame,
    Focus,
    PassiveTree,
    AtlasPending,
    Paused,
    Hub,
    NoView,
    Recovering,
}

pub(super) enum Layer<'a> {
    Hidden(Hidden),
    Prices(Prices<'a>),
    Atlas(Bounds, FrameUpdate),
    Radar(Bounds, radar::Update<'a>),
}

pub(super) fn select<'a, T: Copy>(
    focus: Focus,
    prices: Option<Prices<'a>>,
    observe: impl FnOnce() -> Option<T>,
    passive_tree: impl FnOnce(T) -> bool,
    atlas: impl FnOnce(T) -> Option<(Bounds, FrameUpdate)>,
    radar: impl FnOnce(T) -> Result<(Bounds, radar::Update<'a>), Hidden>,
) -> Layer<'a> {
    match focus {
        Focus::NoClient => return Layer::Hidden(Hidden::NoGame),
        Focus::Away => return Layer::Hidden(Hidden::Focus),
        Focus::Game | Focus::Companion => {}
    }
    if focus == Focus::Game
        && let Some(prices) = prices
    {
        return Layer::Prices(prices);
    }
    let Some(world) = observe() else {
        return Layer::Hidden(Hidden::NoGame);
    };
    if passive_tree(world) {
        return Layer::Hidden(Hidden::PassiveTree);
    }
    if let Some((bounds, update)) = atlas(world) {
        return Layer::Atlas(bounds, update);
    }
    match radar(world) {
        Ok((bounds, frame)) => Layer::Radar(bounds, frame),
        Err(reason) => Layer::Hidden(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Frame;
    use std::cell::Cell;

    const BOUNDS: Bounds = Bounds {
        x: 0,
        y: 0,
        width: 1200,
        height: 800,
    };

    #[test]
    fn focus_controls_capture_more_strictly_than_the_map() {
        let frame = Frame::default();
        for focus in [Focus::Game, Focus::Companion, Focus::Away, Focus::NoClient] {
            let prices = Prices {
                bounds: BOUNDS,
                frame: &frame,
                changed: false,
            };
            let layer = select(
                focus,
                Some(prices),
                || {
                    assert_eq!(focus, Focus::Companion);
                    Some(())
                },
                |_| false,
                |_| Some((BOUNDS, FrameUpdate::Unchanged)),
                |_| unreachable!(),
            );
            assert!(matches!(
                (focus, layer),
                (Focus::Game, Layer::Prices(_))
                    | (Focus::Companion, Layer::Atlas(..))
                    | (Focus::Away, Layer::Hidden(Hidden::Focus))
                    | (Focus::NoClient, Layer::Hidden(Hidden::NoGame))
            ));
        }
    }

    #[test]
    fn a_missing_client_overrides_stale_companion_focus_and_disables_hotkeys() {
        for companion in [true, false] {
            let focus = Focus::from_windows(None, companion);
            assert_eq!(focus, Focus::NoClient);
            assert!(!focus.accepts_input());
        }
        assert!(Focus::from_windows(Some(true), false).accepts_input());
        assert!(Focus::from_windows(Some(false), true).accepts_input());
        assert!(!Focus::from_windows(Some(false), false).accepts_input());
    }

    #[test]
    fn a_loading_atlas_still_owns_the_screen_and_pause_only_affects_radar() {
        let calls = Cell::new(0);
        for (tree, panel) in [(true, true), (false, true), (false, false)] {
            let layer = select(
                Focus::Game,
                None,
                || Some(()),
                |_| tree,
                |_| {
                    assert!(!tree);
                    panel.then_some((BOUNDS, FrameUpdate::Waiting))
                },
                |_| {
                    calls.set(calls.get() + 1);
                    Err(Hidden::Paused)
                },
            );
            match (tree, panel) {
                (true, _) => assert!(matches!(layer, Layer::Hidden(Hidden::PassiveTree))),
                (_, true) => assert!(matches!(layer, Layer::Atlas(..))),
                _ => assert!(matches!(layer, Layer::Hidden(Hidden::Paused))),
            }
        }
        assert_eq!(calls.get(), 1);
    }
}
