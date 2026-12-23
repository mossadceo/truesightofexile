//! Only a successful window update confirms a frame. A lost surface is
//! recoverable and must never tear down the command window, tray or editor.
use super::screen::{Hidden, Layer};
use crate::{
    display::{Bounds, Frame, FrameUpdate},
    game::Position,
    map_ui::View,
    overlay::Overlay,
    radar,
};
use std::{
    io,
    time::{Duration, Instant},
};

pub(super) trait Target {
    fn hide(&mut self);
    fn reset_graphics(&mut self);
    fn marks(&mut self, bounds: Bounds, frame: &Frame) -> io::Result<()>;
    fn radar(&mut self, bounds: Bounds, update: radar::Update<'_>) -> io::Result<()>;
}

impl Target for Overlay {
    fn hide(&mut self) {
        Overlay::hide(self);
    }
    fn reset_graphics(&mut self) {
        self.discard_surfaces();
    }
    fn marks(&mut self, bounds: Bounds, frame: &Frame) -> io::Result<()> {
        self.draw_marks(bounds, frame)
    }
    fn radar(&mut self, bounds: Bounds, update: radar::Update<'_>) -> io::Result<()> {
        self.draw(bounds, update.frame, update.contour)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    Hidden(Hidden),
    Prices,
    Atlas,
    Radar,
}

enum Shown {
    Hidden(Hidden),
    Radar(Bounds, Position, View, Option<usize>),
    Atlas(Bounds, Frame),
    Prices(Bounds),
}

pub(super) struct Presenter {
    shown: Shown,
    retry: Option<(Instant, Duration)>,
}

impl Default for Presenter {
    fn default() -> Self {
        Self {
            shown: Shown::Hidden(Hidden::NoGame),
            retry: None,
        }
    }
}

impl Presenter {
    pub fn mode(&self) -> Mode {
        match self.shown {
            Shown::Hidden(reason) => Mode::Hidden(reason),
            Shown::Prices(_) => Mode::Prices,
            Shown::Atlas(..) => Mode::Atlas,
            Shown::Radar(..) => Mode::Radar,
        }
    }

    pub fn atlas_bounds(&self) -> Option<Bounds> {
        match self.shown {
            Shown::Atlas(bounds, _) => Some(bounds),
            _ => None,
        }
    }

    pub fn ready(&self, now: Instant) -> bool {
        self.retry.is_none_or(|(due, _)| now >= due)
    }

    pub fn recovering(&self) -> bool {
        self.retry.is_some()
    }

    pub fn disconnect(&mut self, target: &mut impl Target) {
        target.hide();
        *self = Self::default();
    }

    pub fn failed(&mut self, target: &mut impl Target, now: Instant) {
        target.reset_graphics();
        self.shown = Shown::Hidden(Hidden::Recovering);
        let delay = self
            .retry
            .map_or(Duration::from_millis(100), |(_, previous)| {
                (previous * 2).min(Duration::from_secs(2))
            });
        self.retry = Some((now + delay, delay));
    }

    pub fn show(
        &mut self,
        target: &mut impl Target,
        layer: Layer<'_>,
        now: Instant,
    ) -> io::Result<()> {
        if !self.ready(now) {
            return Ok(());
        }
        let result = self.draw(target, layer);
        if result.is_err() {
            self.failed(target, now);
        } else if !matches!(self.shown, Shown::Hidden(_)) {
            self.retry = None;
        }
        result
    }

    fn hidden(&self, target: &mut impl Target, reason: Hidden) -> Shown {
        if !matches!(self.shown, Shown::Hidden(_)) {
            target.hide();
        }
        Shown::Hidden(reason)
    }

    fn draw(&mut self, target: &mut impl Target, layer: Layer<'_>) -> io::Result<()> {
        self.shown = match layer {
            Layer::Hidden(reason) => self.hidden(target, reason),
            Layer::Atlas(_, FrameUpdate::Waiting) => self.hidden(target, Hidden::AtlasPending),
            Layer::Prices(prices) => {
                if prices.changed || !matches!(self.shown,Shown::Prices(b) if b == prices.bounds) {
                    target.marks(prices.bounds, prices.frame)?;
                }
                Shown::Prices(prices.bounds)
            }
            Layer::Atlas(bounds, FrameUpdate::Unchanged) => {
                // Reuse is only valid for a confirmed Atlas picture at these bounds.
                if matches!(self.shown,Shown::Atlas(previous,_) if previous == bounds) {
                    return Ok(());
                }
                self.hidden(target, Hidden::NoView)
            }
            Layer::Atlas(bounds, FrameUpdate::Draw(next)) => {
                if matches!(&self.shown,Shown::Atlas(b,frame) if *b == bounds && *frame == next) {
                    return Ok(());
                }
                target.marks(bounds, &next)?;
                Shown::Atlas(bounds, next)
            }
            Layer::Radar(bounds, update) => {
                let frame = update.frame;
                if update.changed
                    || !matches!(self.shown,Shown::Radar(b,p,v,s)
                    if (b,p,v,s) == (bounds,frame.player,frame.view,frame.selected))
                {
                    target.radar(bounds, update)?;
                }
                Shown::Radar(bounds, frame.player, frame.view, frame.selected)
            }
        };
        Ok(())
    }

    #[cfg(feature = "diagnostics")]
    pub fn radar_view(&self) -> Option<View> {
        match self.shown {
            Shown::Radar(_, _, view, _) => Some(view),
            _ => None,
        }
    }

    #[cfg(feature = "diagnostics")]
    pub fn atlas_frame(&self) -> Option<&Frame> {
        match &self.shown {
            Shown::Atlas(_, frame) => Some(frame),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expedition::Prices;

    const BOUNDS: Bounds = Bounds {
        x: 0,
        y: 0,
        width: 800,
        height: 600,
    };

    #[derive(Default)]
    struct Surface {
        draws: usize,
        resets: usize,
        hidden: bool,
        fail: bool,
    }

    impl Target for Surface {
        fn hide(&mut self) {
            self.hidden = true;
        }
        fn reset_graphics(&mut self) {
            self.hide();
            self.resets += 1;
        }
        fn marks(&mut self, _: Bounds, _: &Frame) -> io::Result<()> {
            self.draws += 1;
            if self.fail {
                return Err(io::Error::other("lost surface"));
            }
            self.hidden = false;
            Ok(())
        }
        fn radar(&mut self, _: Bounds, _: radar::Update<'_>) -> io::Result<()> {
            unreachable!()
        }
    }

    fn atlas() -> Layer<'static> {
        Layer::Atlas(BOUNDS, FrameUpdate::Draw(Frame::default()))
    }

    #[test]
    fn identical_atlas_redraws_once_after_prices_or_focus_loss() {
        let now = Instant::now();
        let mut presenter = Presenter::default();
        let mut target = Surface::default();
        let frame = Frame::default();
        let prices = |changed| {
            Layer::Prices(Prices {
                bounds: BOUNDS,
                frame: &frame,
                changed,
            })
        };
        for layer in [
            atlas(),
            atlas(),
            prices(false),
            prices(false),
            prices(true),
            atlas(),
            atlas(),
            Layer::Hidden(Hidden::Focus),
            atlas(),
            atlas(),
        ] {
            presenter.show(&mut target, layer, now).unwrap();
        }
        assert_eq!(target.draws, 5);
        assert!(!target.hidden);
        assert_eq!(presenter.mode(), Mode::Atlas);
    }

    #[test]
    fn a_failed_frame_is_never_confirmed_and_the_same_picture_is_retried() {
        let mut now = Instant::now();
        let mut presenter = Presenter::default();
        let mut target = Surface {
            fail: true,
            ..Surface::default()
        };
        for delay in [100, 200, 400, 800, 1600, 2000, 2000] {
            assert!(presenter.show(&mut target, atlas(), now).is_err());
            assert!(target.hidden);
            assert_eq!(presenter.mode(), Mode::Hidden(Hidden::Recovering));
            now += Duration::from_millis(delay);
            assert!(!presenter.ready(now - Duration::from_millis(1)));
            assert!(presenter.ready(now));
        }
        target.fail = false;
        presenter.show(&mut target, atlas(), now).unwrap();
        presenter.show(&mut target, atlas(), now).unwrap();
        assert_eq!((target.resets, target.draws), (7, 8));
        assert_eq!(presenter.mode(), Mode::Atlas);
        assert!(!presenter.recovering());
    }
}
