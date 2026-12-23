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
    radar_draws: usize,
    resets: usize,
    hidden: bool,
    fail: bool,
    clipped: bool,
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
    fn radar(&mut self, _: Bounds, _: radar::Update<'_>) -> io::Result<RadarOutput> {
        self.radar_draws += 1;
        if self.clipped {
            self.hidden = true;
            return Ok(RadarOutput::Clipped);
        }
        self.hidden = false;
        Ok(RadarOutput::Visible)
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

#[test]
fn layer_choice_and_presentation_stay_in_sync_across_recovery() {
    use crate::{
        app::screen::{Focus, select},
        display::Mark,
        settings::Settings,
    };
    use Delivery::{Drawn, Hidden as Off, Recovering, Reused};
    use Focus::{Away, Companion, Game};

    let start = Instant::now();
    let mut presenter = Presenter::default();
    let mut target = Surface::default();
    let settings = Settings::default();
    let contour = radar::Contour::default();
    let reached = std::collections::HashSet::new();
    let frame = radar::Frame {
        player: Position {
            x: 10.,
            y: 10.,
            z: 0.,
        },
        view: View {
            clip: [0, 0, 800, 600],
            center: [400., 300.],
            scale: 1.,
            icon_scale: 1.,
            large: true,
        },
        contour: &contour,
        points: &[],
        routes: &[],
        selected: None,
        atlas: None,
        settings: &settings,
        reached_sockets: &reached,
        reached: &reached,
    };
    let picture = || Frame {
        marks: vec![Mark::Dot {
            at: [400, 300],
            color: [255; 4],
            radius: 7,
            outline: None,
        }],
    };
    let label = picture();
    let prices = || Prices {
        bounds: BOUNDS,
        frame: &label,
        changed: false,
    };
    let pending = Mode::Hidden(Hidden::AtlasPending);
    let focus_lost = Mode::Hidden(Hidden::Focus);
    let retrying = Mode::Hidden(Hidden::Recovering);
    let mut radar_calls = 0;
    let next = || Some(FrameUpdate::Draw(picture()));
    let waiting = || Some(FrameUpdate::Waiting);
    let same = Some(FrameUpdate::Unchanged);
    for (ms, focus, price, panel, fail, expected, delivery) in [
        (0, Game, false, None, false, Mode::Radar, Drawn),
        (16, Game, false, None, false, Mode::Radar, Reused),
        (32, Game, false, waiting(), false, pending, Off),
        (48, Game, false, waiting(), false, pending, Off),
        (64, Game, false, next(), false, Mode::Atlas, Drawn),
        (80, Game, false, same, false, Mode::Atlas, Reused),
        (96, Game, true, None, false, Mode::Prices, Drawn),
        (112, Game, true, None, false, Mode::Prices, Reused),
        (128, Companion, true, next(), false, Mode::Atlas, Drawn),
        (144, Away, true, None, false, focus_lost, Off),
        (160, Game, false, next(), true, retrying, Recovering),
        (259, Game, false, next(), false, retrying, Recovering),
        (260, Game, false, next(), false, Mode::Atlas, Drawn),
        (276, Game, false, next(), false, Mode::Atlas, Reused),
        (292, Game, false, None, false, Mode::Radar, Drawn),
        (308, Game, false, None, false, Mode::Radar, Reused),
    ] {
        let layer = select(
            focus,
            price.then(prices),
            || {
                assert!(focus != Away && (focus != Game || !price));
                Some(())
            },
            |_| false,
            |_| panel.map(|update| (BOUNDS, update)),
            |_| {
                radar_calls += 1;
                Ok((
                    BOUNDS,
                    radar::Update {
                        frame,
                        contour: &contour,
                        changed: false,
                    },
                ))
            },
        );
        target.fail = fail;
        let result = presenter.show(&mut target, layer, start + Duration::from_millis(ms));
        assert_eq!(result.is_err(), fail, "{ms} ms");
        assert_eq!(result.unwrap_or(Recovering), delivery, "{ms} ms");
        assert_eq!(presenter.mode(), expected, "{ms} ms");
        assert_eq!(
            presenter.atlas_bounds(),
            (expected == Mode::Atlas).then_some(BOUNDS)
        );
        assert_eq!(target.hidden, matches!(expected, Mode::Hidden(_)));
    }
    assert_eq!(radar_calls, 4);
    assert_eq!((target.radar_draws, target.draws, target.resets), (2, 5, 1));

    // Clipping is a successful hide. Never record a visible Radar frame for it.
    let radar = |changed| {
        Layer::Radar(
            BOUNDS,
            radar::Update {
                frame,
                contour: &contour,
                changed,
            },
        )
    };
    target.clipped = true;
    assert_eq!(
        presenter.show(&mut target, radar(true), start).unwrap(),
        Off
    );
    assert_eq!(presenter.mode(), Mode::Hidden(Hidden::NoView));
    assert!(!presenter.recovering());
    target.clipped = false;
    assert_eq!(
        presenter.show(&mut target, radar(false), start).unwrap(),
        Drawn
    );
    assert_eq!(
        presenter.show(&mut target, radar(false), start).unwrap(),
        Reused
    );
}
