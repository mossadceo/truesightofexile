use super::*;

#[cfg(feature = "diagnostics")]
#[test]
fn report_does_not_capture_when_the_game_window_is_gone() {
    let capture = ReportWindow {
        hwnd: 0,
        pid: std::process::id(),
        bounds: Bounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        overlay: None,
    };
    assert!(capture.screenshot().is_err());
}

#[test]
fn overlay_resolves_the_bundled_geologica_font() {
    let surface = Surface::new(32, 32).unwrap();
    assert!(!surface.font_resource.is_null());
    assert!(!surface.font.is_null());
    let mut face = [0; 64];
    let length = unsafe {
        let old = SelectObject(surface.dc, surface.font);
        let length = GetTextFaceW(surface.dc, face.len() as i32, face.as_mut_ptr());
        SelectObject(surface.dc, old);
        length
    };
    assert!(length > 0);
    let face = String::from_utf16_lossy(&face[..length as usize]);
    assert!(face.starts_with("Geologica"), "{face}");
}

#[test]
fn waypoint_overlap_is_stable_while_panning_at_different_scales() {
    let surface = Surface::new(256, 128).unwrap();
    let old_font = unsafe { SelectObject(surface.dc, surface.font) };
    let waypoint = Position {
        x: 1511.5,
        y: 1207.5,
        z: 0.0,
    };
    let checkpoint = Position {
        x: 1564.5,
        y: 1186.5,
        z: 5.0,
    };
    let touching_scale = 61.0 / (74.0 * 0.78043);
    for (scale, visible) in [
        (0.9, 1),
        (1.05, 1),
        (touching_scale, 2),
        (1.0630889, 2),
        (1.35, 2),
    ] {
        let view = View {
            clip: [0, 0, 256, 128],
            center: [72.0, 64.0],
            scale,
            large: true,
            icon_scale: 1.0,
        };
        for step in 0..100 {
            let player = Position {
                x: waypoint.x + step as f32 * 0.125,
                y: waypoint.y - step as f32 * 0.0625,
                z: 0.0,
            };
            let mut labels = Vec::new();
            for (point, text) in [(checkpoint, "Checkpoint"), (waypoint, "Waypoint")] {
                let [x, y] = project_position(view, player, point);
                let text = wide(text);
                surface.label(
                    [x + 11.0, y - 7.0],
                    &text[..text.len() - 1],
                    rgb(132, 209, 255),
                    (view.clip, false),
                    &mut labels,
                );
            }
            assert_eq!(labels.len(), visible, "scale {scale}, step {step}");
        }
    }
    unsafe { SelectObject(surface.dc, old_font) };
}

#[test]
fn vertically_touching_labels_stay_visible_during_subpixel_motion() {
    let surface = Surface::new(160, 96).unwrap();
    let old_font = unsafe { SelectObject(surface.dc, surface.font) };
    let text = wide("Waypoint");
    let text = &text[..text.len() - 1];
    for (gap, visible) in [(21.75, 1), (22.0, 2), (22.25, 2)] {
        for step in 0..16 {
            let y = 16.0 + step as f32 / 16.0;
            let mut labels = Vec::new();
            for y in [y, y + gap] {
                surface.label(
                    [16.0, y],
                    text,
                    rgb(132, 209, 255),
                    ([0, 0, 160, 96], false),
                    &mut labels,
                );
            }
            assert_eq!(labels.len(), visible, "gap {gap}, step {step}");
        }
    }
    unsafe { SelectObject(surface.dc, old_font) };
}

#[test]
fn transparent_gdi_pixels_stay_clear_before_blending_sprites() {
    let mut pixels = [1, 0, 1, 255, 163, 153, 81, 0, 184, 169, 147, 0];
    super::normalize_gdi_alpha(&mut pixels);
    assert_eq!(pixels, [0, 0, 0, 0, 163, 153, 81, 255, 126, 116, 100, 174]);
}

#[test]
fn partial_updates_cover_old_content_and_pixels_at_the_bitmap_edge() {
    let (width, height) = (263, 137);
    let mut pixels = vec![0; width * height * 4];
    let coordinates = |r: RECT| [r.left, r.top, r.right, r.bottom];
    let first = (2 * width + 131) * 4 + 3;
    pixels[first] = 174;
    let previous = content_rect(&pixels, width, height, false);
    assert_eq!(coordinates(previous), [128, 0, 256, 128]);
    pixels[first] = 0;
    *pixels.last_mut().unwrap() = 255;
    let current = content_rect(&pixels, width, height, false);
    assert_eq!(coordinates(current), [256, 128, 263, 137]);
    assert_eq!(
        coordinates(union_rect(previous, current)),
        [128, 0, 263, 137]
    );
    pixels.fill(0);
    let empty = content_rect(&pixels, width, height, false);
    assert_eq!(coordinates(union_rect(current, empty)), [0, 0, 263, 137]);
}

#[test]
fn compact_bounds_ignore_gdi_clear_pixels_and_keep_black_at_the_right_edge() {
    let mut pixels = [1, 0, 1, 255].repeat(129);
    assert_eq!(content_rect(&pixels, 129, 1, true).right, 0);
    pixels[128 * 4..].fill(0);
    let visible = content_rect(&pixels, 129, 1, true);
    assert_eq!(
        [visible.left, visible.top, visible.right, visible.bottom],
        [128, 0, 129, 1]
    );
}

#[test]
fn stale_clip_cannot_draw_outside_a_shrunk_surface() {
    let mut surface = Surface::new(32, 32).unwrap();
    let path = crate::test_dir().join(format!(
        "truesightofexile-sprite-{}.png",
        std::process::id()
    ));
    let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), 64, 64);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&vec![255; 64 * 64 * 4]).unwrap();
    writer.finish().unwrap();
    let atlas = IconSheet::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();

    let mut settings = Settings::default();
    settings.styles.get_mut("quest").unwrap().cell = Some([0, 0]);
    let player = Position {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    surface.draw(
        Frame {
            player,
            view: View {
                clip: [0, 0, 128, 128],
                center: [80.0, 80.0],
                scale: 1.0,
                large: true,
                icon_scale: 1.0,
            },
            contour: &[],
            points: &[Point::fixture(1, player, Kind::Quest)],
            routes: &[],
            selected: None,
            atlas: Some(&atlas),
            settings: &settings,
            reached_sockets: &Default::default(),
            reached: &Default::default(),
        },
        [0, 0],
        false,
    );
    let pixels = unsafe { std::slice::from_raw_parts(surface.pixels, 32 * 32 * 4) };
    assert!(pixels.iter().all(|&channel| channel == 0));
}

#[test]
fn minimap_crops_the_window_and_large_map_restores_it() {
    let mut overlay = message_window();
    unsafe {
        SetWindowLongPtrW(overlay.window, GWL_EXSTYLE, WS_EX_LAYERED as isize);
    }
    let bounds = Bounds {
        x: -12000,
        y: -12000,
        width: 320,
        height: 180,
    };
    let player = Position {
        x: 0.,
        y: 0.,
        z: 0.,
    };
    let settings = Settings {
        contour: true,
        contour_in_clip: false,
        ..Default::default()
    };
    let contour: crate::radar::Contour =
        std::sync::Arc::from([[player, Position { x: 20., ..player }]]);
    for large in [false, true, false] {
        overlay
            .draw(
                bounds,
                Frame {
                    player,
                    view: View {
                        clip: [200, 20, 300, 120],
                        center: [250., 70.],
                        scale: 1.,
                        large,
                        icon_scale: 1.,
                    },
                    contour: &contour,
                    points: &[],
                    routes: &[],
                    selected: None,
                    atlas: None,
                    settings: &settings,
                    reached_sockets: &Default::default(),
                    reached: &Default::default(),
                },
                &contour,
            )
            .unwrap();
        let surface = overlay.surface.as_ref().unwrap();
        assert_eq!(surface.size, if large { (320, 180) } else { (100, 100) });
        let index = if large { 70 * 320 + 250 } else { 50 * 100 + 50 };
        assert_eq!(unsafe { *surface.pixels.add(index * 4 + 3) }, 174);
        #[cfg(feature = "diagnostics")]
        {
            let pixels = overlay
                .report_window(overlay.window, bounds)
                .overlay
                .unwrap();
            assert_eq!(pixels[70 * 320 + 250][3], 174);
            assert_eq!(pixels[0], [0; 4]);
        }
    }
}

fn test_contour() -> crate::radar::Contour {
    let point = |x, y| Position { x, y, z: 0. };
    std::sync::Arc::from([
        [point(0., 0.), point(135., -135.)],
        [point(-85., -85.), point(85., 85.)],
        [point(-120., 20.), point(-48., -45.)],
    ])
}

fn radar_frame<'a>(
    settings: &'a Settings,
    contour: &'a crate::radar::Contour,
    reached: &'a std::collections::HashSet<usize>,
) -> Frame<'a> {
    Frame {
        player: Position {
            x: 0.,
            y: 0.,
            z: 0.,
        },
        view: View {
            clip: [60, 30, 260, 150],
            center: [160., 90.],
            scale: 1.,
            large: true,
            icon_scale: 1.,
        },
        contour,
        points: &[],
        routes: &[],
        selected: None,
        atlas: None,
        settings,
        reached_sockets: reached,
        reached,
    }
}

#[test]
fn confirmed_breach_keeps_its_label_without_the_preview_question_mark() {
    let contour = crate::radar::Contour::from([]);
    let reached = Default::default();
    let mut surface = Surface::new(320, 180).unwrap();
    let mut right_edge = |frame: Frame<'_>| {
        surface.draw(frame, [0, 0], false);
        (0..320)
            .rev()
            .find(|&x| (0..180).any(|y| surface.pixel(x, y)[3] != 0))
            .unwrap()
    };
    for language in [crate::settings::Language::En, crate::settings::Language::Ru] {
        let settings = Settings {
            language,
            ..Default::default()
        };
        let mut frame = radar_frame(&settings, &contour, &reached);
        let mut portal = Point::fixture(8, frame.player, Kind::Other);
        portal.style = "breach".into();
        frame.points = std::slice::from_ref(&portal);
        let confirmed = right_edge(frame);
        frame.view.large = false;
        let icon = right_edge(frame);
        assert!(confirmed > icon, "missing confirmed label in {language:?}");
        let mut preview = Point::fixture(1 << 31, frame.player, Kind::Landmark);
        preview.style = "breach".into();
        frame.view.large = true;
        frame.points = std::slice::from_ref(&preview);
        assert!(right_edge(frame) > confirmed);
    }
}

#[test]
fn clipping_every_layer_hides_both_rendering_paths_until_the_map_returns() {
    let bounds = Bounds {
        x: -12000,
        y: -12000,
        width: 320,
        height: 180,
    };
    let settings = Settings {
        contour: true,
        contour_in_clip: true,
        poi_in_clip: true,
        ..Default::default()
    };
    let contour = test_contour();
    let reached = Default::default();
    let mut frame = radar_frame(&settings, &contour, &reached);
    for split in [true, false] {
        let mut overlay = message_window();
        overlay.split_enabled = split;
        for clip in [
            [0, 0, 320, 180],
            [320, 10, 340, 50],
            [0, -50, 180, 0],
            [i32::MAX, 10, i32::MIN, 12],
            [0, 0, 320, 180],
        ] {
            frame.view.clip = clip;
            let visible = clip == [0, 0, 320, 180];
            let outcome = overlay.draw(bounds, frame, &contour).unwrap();
            assert_eq!(
                outcome,
                if visible {
                    RadarOutput::Visible
                } else {
                    RadarOutput::Clipped
                }
            );
            assert_eq!(unsafe { IsWindowVisible(overlay.window) != 0 }, visible);
            assert_eq!(overlay.split_enabled, split);
        }
    }
}

#[test]
fn oversized_terrain_cache_falls_back_to_the_clipped_combined_surface() {
    let mut overlay = message_window();
    overlay.split_enabled = true;
    let settings = Settings {
        contour: true,
        contour_in_clip: true,
        poi_in_clip: true,
        ..Settings::default()
    };
    let contour = test_contour();
    let reached = Default::default();
    let frame = radar_frame(&settings, &contour, &reached);
    // The full cache exceeds the pixel budget. The visible crop fits easily.
    let mut bounds = Bounds {
        x: -12000,
        y: -12000,
        width: 4096,
        height: 4096,
    };
    for size in [4096, 320] {
        bounds.width = size;
        bounds.height = size;
        overlay.draw(bounds, frame, &contour).unwrap();
        assert!(!overlay.split_enabled && overlay.contour_layer.is_none());
        let surface = overlay.surface.as_ref().unwrap();
        assert_eq!(surface.size, (200, 120));
        assert_eq!(surface.pixel(100, 60)[3], 174);
    }
}

#[cfg(feature = "diagnostics")]
#[test]
fn split_and_combined_layers_match_pixel_for_pixel_on_integer_pans_and_clip_changes() {
    let mut split = message_window();
    let mut combined = message_window();
    split.split_enabled = true;
    let contour = test_contour();
    let reached = Default::default();
    let route = crate::radar::Route {
        id: 1,
        path: vec![contour[2][0], contour[0][0], contour[1][1]],
        color: [224, 172, 78],
    };
    let routes = [route];
    let mut bounds = Bounds {
        x: -12000,
        y: -12000,
        width: 320,
        height: 180,
    };
    for (contour_in_clip, poi_in_clip) in
        [(true, true), (false, true), (true, false), (false, false)]
    {
        let settings = Settings {
            contour: true,
            contour_in_clip,
            poi_in_clip,
            ..Settings::default()
        };
        let mut frame = radar_frame(&settings, &contour, &reached);
        frame.routes = &routes;
        for (x, y, scale) in [
            (160., 90., 1.),
            (171., 82., 1.),
            (280., 155., 1.),
            (120., 70., 1.5),
            (120., 70., 1.),
        ] {
            bounds.x += 3;
            bounds.y -= 2;
            frame.view.center = [x, y];
            frame.view.scale = scale;
            split.draw(bounds, frame, &contour).unwrap();
            combined.draw(bounds, frame, &contour).unwrap();
            assert!(split.split_enabled && split.contour_layer.is_some());
            let actual = split.report_window(split.window, bounds).overlay.unwrap();
            let expected = combined
                .report_window(combined.window, bounds)
                .overlay
                .unwrap();
            assert_eq!(actual.len(), expected.len());
            // Both tracks leave the clip at the third stop. That frame must
            // clear every pixel left behind by the preceding visible view.
            assert_eq!(
                expected.iter().all(|pixel| pixel[3] == 0),
                contour_in_clip && poi_in_clip && [x, y] == [280., 155.]
            );
            let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
            if let Some(i) = mismatch {
                panic!(
                    "center {:?}, scale {scale}, clips {contour_in_clip}/{poi_in_clip}, pixel {i}: {:?} vs {:?}",
                    frame.view.center, actual[i], expected[i]
                );
            }
        }
    }
}

pub(super) fn message_window() -> Overlay {
    let mut overlay = Overlay::new();
    overlay.split_enabled = false;
    overlay.ensure_window().unwrap();
    overlay
}

// Synthetic parchment rows drawn to a memory bitmap. No desktop capture.
pub(crate) fn reward_rows(labels: &[String]) -> (Bounds, Vec<[u8; 4]>) {
    let bounds = Bounds {
        x: 0,
        y: 0,
        width: 1280,
        height: 720,
    };
    let (w, h) = (bounds.width as usize, bounds.height as usize);
    let surface = Surface::new(bounds.width, bounds.height).unwrap();
    unsafe {
        let pixels = std::slice::from_raw_parts_mut(surface.pixels.cast::<[u8; 4]>(), w * h);
        pixels.fill([10, 10, 10, 255]);
        for i in 0..labels.len() {
            let top = 180 + i * 48;
            for y in top..top + 36 {
                pixels[y * w + 320..y * w + 780].fill([162, 195, 220, 255]);
            }
        }
        let old_font = SelectObject(surface.dc, surface.font);
        SetTextAlign(surface.dc, TA_RIGHT);
        SetBkMode(surface.dc, TRANSPARENT as i32);
        SetTextColor(surface.dc, rgb(10, 10, 10));
        for (i, label) in labels.iter().enumerate() {
            let text = wide(label);
            assert_ne!(
                TextOutW(
                    surface.dc,
                    768,
                    192 + i as i32 * 48,
                    text.as_ptr(),
                    text.len() as i32 - 1
                ),
                0
            );
        }
        SelectObject(surface.dc, old_font);
        assert_ne!(GdiFlush(), 0);
        let pixels = std::slice::from_raw_parts(surface.pixels.cast::<[u8; 4]>(), w * h);
        (bounds, pixels.to_vec())
    }
}
