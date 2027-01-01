use super::*;
use crate::settings::Settings;

#[test]
fn a_loading_screen_invalidates_cached_area_data_before_the_area_changes() {
    let mut area = [0_u8; AREA_HASH + 4];
    let hash = 17_u32;
    area[AREA_HASH..].copy_from_slice(&hash.to_le_bytes());
    let mut state = [0_usize; IN_GAME_AREA / 8 + 1];
    state[IN_GAME_AREA / 8] = area.as_ptr() as usize;
    let mut visible = [state.as_ptr() as usize];
    let escape = [0_usize];
    let loading = [0_usize];
    let mut root = [0_usize; IN_GAME_SLOT / 8 + 1];
    root[IN_GAME_SLOT / 8] = state.as_ptr() as usize;
    root[ESCAPE_STATE_SLOT / 8] = escape.as_ptr() as usize;
    root[STATE_VECTOR / 8..][..3].copy_from_slice(&[
        visible.as_ptr() as usize,
        visible.as_ptr() as usize + 8,
        visible.as_ptr() as usize + 8,
    ]);
    let slot = root.as_ptr() as usize;
    let game = Game {
        mem: Memory::current_process(),
        slot: &slot as *const usize as usize,

        rotation: None,
        #[cfg(feature = "diagnostics")]
        client: String::new(),
    };
    let session = Session {
        world: WorldSession {
            state: state.as_ptr() as usize,
            area: area.as_ptr() as usize,
            hash,
        },
        render: 0,
    };
    std::hint::black_box((&slot, &root, &state, &area));
    for (active, expected) in [
        (session.world.state, true),
        (loading.as_ptr() as usize, false),
        (escape.as_ptr() as usize, true),
    ] {
        visible[0] = active;
        std::hint::black_box(&visible);
        assert_eq!(game.is_current(session.world), expected);
        assert_eq!(game.world(), expected.then_some(session.world));
        assert!(
            game.player_session(session.world).is_none(),
            "a valid world need not have a player"
        );
    }
}

#[test]
fn a_hidden_map_container_overrides_a_cached_view() {
    use crate::{map_ui::View, settings::Settings};

    let mut maps = [0_usize; UI_FLAGS / 8 + 1];
    maps[1] = maps.as_ptr() as usize;
    let mut large = [0_usize; 0x400 / 8];
    for (i, v) in [0.5f32, -0.5, 0.5, 0., -0.5, -0.5, 0.5]
        .into_iter()
        .enumerate()
    {
        large[0x3c8 / 8 + i / 2] |= (v.to_bits() as usize) << ((i % 2) * 32);
    }
    let mut small = [0_usize; UI_FLAGS / 8 + 1];
    large[1] = large.as_ptr() as usize;
    small[1] = small.as_ptr() as usize;
    let map_children = [large.as_ptr() as usize, small.as_ptr() as usize];
    maps[UI_CHILDREN / 8..UI_CHILDREN / 8 + 3].copy_from_slice(&[
        map_children.as_ptr() as usize,
        map_children.as_ptr_range().end as usize,
        map_children.as_ptr_range().end as usize,
    ]);
    let mut passive_panel = [0_usize; UI_FLAGS / 8 + 1];
    passive_panel[1] = passive_panel.as_ptr() as usize;
    let mut adjacent_panel = [0_usize; UI_FLAGS / 8 + 1];
    adjacent_panel[1] = adjacent_panel.as_ptr() as usize;
    adjacent_panel[UI_FLAGS / 8] = 0x5626f5;
    let mut children = [0_usize; 27];
    children[MAP_VIEWPORTS] = maps.as_ptr() as usize;
    children[25] = passive_panel.as_ptr() as usize;
    children[24] = adjacent_panel.as_ptr() as usize;
    let mut ui = [0_usize; UI_CHILDREN / 8 + 3];
    ui[UI_CHILDREN / 8..].copy_from_slice(&[
        children.as_ptr() as usize,
        children.as_ptr_range().end as usize,
        children.as_ptr_range().end as usize,
    ]);
    let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
    state[IN_GAME_UI / 8] = ui.as_ptr() as usize;
    let game = Game {
        mem: Memory::current_process(),
        slot: 0,

        rotation: None,
        #[cfg(feature = "diagnostics")]
        client: String::new(),
    };
    let session = Session {
        world: WorldSession {
            state: state.as_ptr() as usize,
            area: 0,
            hash: 0,
        },
        render: 0,
    };
    let cached = Some(View {
        clip: [0, 0, 1920, 1080],
        center: [960.0, 540.0],
        scale: 1.0,
        large: true,
        icon_scale: 1.0,
    });
    let settings = Settings::default();
    std::hint::black_box((&state, &ui, &children));
    large[UI_FLAGS / 8] = 0x800;
    for (container, large_flags, expected) in [
        (0x800, 0x800, cached),
        (0, 0x800, None),
        (0x800, 0, None),
        (0x800, 0x800, cached),
    ] {
        maps[UI_FLAGS / 8] = container;
        large[UI_FLAGS / 8] = large_flags;
        std::hint::black_box((&maps, &large, &small, &map_children));
        assert_eq!(
            game.map_view(session, 1920, 1080, &settings, cached),
            expected
        );
    }
    for (flags, expected) in [(0x5626f5, false), (0x562ef5, true), (0x5626f5, false)] {
        passive_panel[UI_FLAGS / 8] = flags;
        std::hint::black_box((&passive_panel, &adjacent_panel));
        assert_eq!(game.passive_tree_visible(session.world), expected);
    }
}

#[test]
fn poe2_1_0_hides_the_overlay_for_either_passive_tree_view() {
    let mut panels = [[0_usize; UI_FLAGS / 8 + 1]; 3];
    for panel in &mut panels {
        panel[1] = panel.as_ptr() as usize;
    }
    let mut children = [0_usize; 27];
    children[23] = panels[0].as_ptr() as usize;
    children[25] = panels[1].as_ptr() as usize;
    children[26] = panels[2].as_ptr() as usize;
    let mut ui = [0_usize; UI_CHILDREN / 8 + 3];
    let range = children.as_ptr_range();
    ui[UI_CHILDREN / 8..].copy_from_slice(&[
        range.start as usize,
        range.end as usize,
        range.end as usize,
    ]);
    let game = Game {
        mem: Memory::current_process(),
        slot: 0,

        rotation: None,
        #[cfg(feature = "diagnostics")]
        client: String::new(),
    };
    let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
    state[IN_GAME_UI / 8] = ui.as_ptr() as usize;
    let session = Session {
        world: WorldSession {
            state: state.as_ptr() as usize,
            area: 0,
            hash: 0,
        },
        render: 0,
    };
    std::hint::black_box((&state, &ui, &children));

    for (visible_panel, expected) in [(0, false), (1, true), (2, true), (0, false)] {
        for (index, panel) in panels.iter_mut().enumerate() {
            panel[UI_FLAGS / 8] = if index == visible_panel { 0x800 } else { 0 };
        }
        std::hint::black_box(&panels);
        assert_eq!(game.passive_tree_visible(session.world), expected);
    }
}

#[test]
fn radar_projects_the_controller_large_map_and_minimap() {
    let mut game_ui = [0_usize; UI_CHILDREN / 8 + 3];
    let mut maps = [0_usize; UI_FLAGS / 8 + 1];
    let mut large = [0_usize; MAP_ZOOM / 8 + 1];
    let mut small = large;
    for widget in [&mut large, &mut small] {
        widget[1] = widget.as_ptr() as usize;
        widget[MAP_ZOOM / 8] = 0.5_f32.to_bits() as usize;
        widget[UI_MULTIPLIER / 8] = 1_f32.to_bits() as usize;
    }
    small[UI_SIZE / 8] = 320_f32.to_bits() as usize | ((240_f32.to_bits() as usize) << 32);
    let views = [0, large.as_ptr() as usize, small.as_ptr() as usize];
    let set_children = |widget: &mut [usize], children: &[usize]| {
        let range = children.as_ptr_range();
        widget[UI_CHILDREN / 8..][..3].copy_from_slice(&[
            range.start as usize,
            range.end as usize,
            range.end as usize,
        ]);
    };
    maps[1] = maps.as_ptr() as usize;
    maps[UI_FLAGS / 8] = 0x502ef5;
    set_children(&mut maps, &views);
    let mut other = [0_usize; UI_FLAGS / 8 + 1];
    other[1] = other.as_ptr() as usize;
    other[UI_FLAGS / 8] = 0x502ef1;
    let map_address = maps.as_ptr() as usize;
    let other_address = other.as_ptr() as usize;
    let root_layouts = [[map_address, 0, 0], [other_address, 0, map_address]];
    let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
    state[IN_GAME_CONTROLLER_UI / 8] = game_ui.as_ptr() as usize;
    let game = Game {
        mem: Memory::current_process(),
        slot: 0,

        rotation: None,
        #[cfg(feature = "diagnostics")]
        client: String::new(),
    };
    let session = Session {
        world: WorldSession {
            state: state.as_ptr() as usize,
            area: 0,
            hash: 0,
        },
        render: 0,
    };
    let settings = Settings::default();
    let desktop = [0_usize; UI_CHILDREN / 8 + 3];
    state[IN_GAME_UI / 8] = desktop.as_ptr() as usize;
    for (root_children, show_large) in root_layouts
        .iter()
        .flat_map(|children| [true, false].map(|large| (children, large)))
    {
        set_children(&mut game_ui, root_children);
        large[UI_FLAGS / 8] = if show_large { 0x800 } else { 0 };
        small[UI_FLAGS / 8] = if show_large { 0 } else { 0x800 };
        std::hint::black_box((
            &game_ui,
            &maps,
            &large,
            &small,
            &other,
            &views,
            &root_children,
            &state,
        ));
        std::hint::black_box(&desktop);
        assert!(game.map_layout(session).unwrap().2);
        let view = game.map_view(session, 2560, 1440, &settings, None).unwrap();
        assert_eq!(view.large, show_large);
        assert_eq!(
            view.clip,
            if show_large {
                [0, 0, 2560, 1440]
            } else {
                [0, 0, 320, 240]
            }
        );
    }

    // The first HUD keeps its minimap visible while a second opens the large map.
    let mini_views = [0, 0, small.as_ptr() as usize];
    let full_views = [0, large.as_ptr() as usize, 0];
    let split = [map_address, 0, other_address];
    set_children(&mut game_ui, &split);
    set_children(&mut maps, &mini_views);
    set_children(&mut other, &full_views);
    other[UI_FLAGS / 8] = 0x502ef5;
    small[UI_FLAGS / 8] = 0x800;
    let mut previous = None;
    for open in [false, true, false] {
        large[UI_FLAGS / 8] = if open { 0x800 } else { 0 };
        std::hint::black_box((
            &game_ui,
            &split,
            &maps,
            &other,
            &mini_views,
            &full_views,
            &large,
            &small,
        ));
        let view = game
            .map_view(session, 2560, 1440, &settings, previous)
            .unwrap();
        assert_eq!(view.large, open);
        assert_eq!(view.clip[2], if open { 2560 } else { 320 });
        previous = Some(view);
    }
}

#[test]
fn poe2_1_0_maps_use_live_pan_and_zoom_with_calibrated_scales() {
    let mut large = [0_usize; 0x3e8 / 8];
    large[1] = large.as_ptr() as usize;
    large[UI_FLAGS / 8] = 0x800;
    large[UI_MULTIPLIER / 8] = 1_f32.to_bits() as usize;
    large[MAP_ZOOM / 8] = 1_f32.to_bits() as usize;
    let basis = [
        0.0005524272_f32,
        -0.0007856745,
        0.00042468848,
        0.0,
        -0.0005524272,
        -0.0007856745,
        0.00042468848,
        0.0,
    ];
    for (word, pair) in large[0x3c8 / 8..].iter_mut().zip(basis.as_chunks::<2>().0) {
        *word = pair[0].to_bits() as usize | ((pair[1].to_bits() as usize) << 32);
    }

    let mut small = [0_usize; MAP_ZOOM / 8 + 1];
    small[1] = small.as_ptr() as usize;
    small[UI_MULTIPLIER / 8] = 1_f32.to_bits() as usize;
    small[UI_POSITION / 8] = 2190_f32.to_bits() as usize | ((9_f32.to_bits() as usize) << 32);
    small[UI_SIZE / 8] = 362_f32.to_bits() as usize | ((362_f32.to_bits() as usize) << 32);
    small[MAP_ZOOM / 8] = 1_f32.to_bits() as usize;

    let map_children = [large.as_ptr() as usize, small.as_ptr() as usize];
    let mut maps = [0_usize; UI_FLAGS / 8 + 1];
    let mut ui = [0_usize; UI_CHILDREN / 8 + 3];
    let set_children = |element: &mut [usize], children: &[usize]| {
        let range = children.as_ptr_range();
        element[1] = element.as_ptr() as usize;
        element[UI_CHILDREN / 8..][..3].copy_from_slice(&[
            range.start as usize,
            range.end as usize,
            range.end as usize,
        ]);
    };
    maps[UI_FLAGS / 8] = 0x800;
    set_children(&mut maps, &map_children);
    let mut ui_children = [0_usize; MAP_VIEWPORTS + 1];
    ui_children[MAP_VIEWPORTS] = maps.as_ptr() as usize;
    set_children(&mut ui, &ui_children);

    let game = Game {
        mem: Memory::current_process(),
        slot: 0,

        rotation: None,
        #[cfg(feature = "diagnostics")]
        client: String::new(),
    };
    let mut state = [0_usize; IN_GAME_CONTROLLER_UI / 8 + 1];
    state[IN_GAME_UI / 8] = ui.as_ptr() as usize;
    let session = Session {
        world: WorldSession {
            state: state.as_ptr() as usize,
            area: 0,
            hash: 0,
        },
        render: 0,
    };
    let settings = Settings::default();
    let project = || game.map_view(session, 2560, 1440, &settings, None).unwrap();
    std::hint::black_box((
        &state,
        &ui,
        &ui_children,
        &maps,
        &map_children,
        &large,
        &small,
    ));
    let baseline = project();
    assert!(baseline.large);
    assert!((baseline.scale - 1.056606).abs() < 0.00001);

    large[MAP_SHIFT / 8] = 48_f32.to_bits() as usize | ((-32_f32).to_bits() as usize) << 32;
    large[MAP_ZOOM / 8] = 1.5_f32.to_bits() as usize;
    std::hint::black_box(&large);
    let moved = project();
    assert_eq!(moved.center, [48.0, -32.0]);
    assert!((moved.scale / baseline.scale - 1.5).abs() < 0.00001);

    large[UI_FLAGS / 8] = 0;
    small[UI_FLAGS / 8] = 0x800;
    std::hint::black_box((&large, &small));
    let minimap = project();
    assert!(!minimap.large);
    assert_eq!(minimap.clip, [2190, 9, 2552, 371]);
    assert_eq!(minimap.center, [2371.0, 190.0]);
    assert!((minimap.scale - 1.064373).abs() < 0.00001);

    small[MAP_ZOOM / 8] = 1.5_f32.to_bits() as usize;
    std::hint::black_box(&small);
    assert!((project().scale / minimap.scale - 1.5).abs() < 0.00001);

    ui_children.swap(MAP_VIEWPORTS, MAP_VIEWPORTS - 1);
    std::hint::black_box(&ui_children);
    assert_eq!(project().center, minimap.center);
}

#[test]
fn atlas_panel_follows_the_controller_world_path() {
    use crate::atlas_revealer::{Panel, PanelState};

    type Element = [usize; UI_FLAGS / 8 + 1];
    fn link(element: &mut Element, index: usize, child: usize, children: &mut [usize]) {
        children[index] = child;
        let range = children.as_ptr_range();
        let address = element.as_ptr() as usize;
        element[1] = address;
        element[UI_CHILDREN / 8..][..3].copy_from_slice(&[
            range.start as usize,
            range.end as usize,
            range.end as usize,
        ]);
    }

    let mut atlas: Element = [0; UI_FLAGS / 8 + 1];
    atlas[UI_FLAGS / 8] = 0x800;
    let mut map = atlas;
    let mut world = atlas;
    let mut atlas_tab = atlas;
    let mut tabs = atlas;
    let mut menu = atlas;
    let mut controller = atlas;
    let desktop = atlas;
    let mut atlas_children = [0; 1];
    let mut map_children = [0; 7];
    let mut world_children = [0; 1];
    let mut atlas_tab_children = [0; 1];
    let mut tabs_children = [0; 4];
    let mut menu_children = [0; 3];
    let mut controller_children = [0; 18];
    link(&mut atlas, 0, 0, &mut atlas_children);
    link(&mut map, 6, atlas.as_ptr() as usize, &mut map_children);
    link(&mut world, 0, map.as_ptr() as usize, &mut world_children);
    link(
        &mut atlas_tab,
        0,
        world.as_ptr() as usize,
        &mut atlas_tab_children,
    );
    link(
        &mut tabs,
        3,
        atlas_tab.as_ptr() as usize,
        &mut tabs_children,
    );
    link(&mut menu, 2, tabs.as_ptr() as usize, &mut menu_children);
    link(
        &mut controller,
        17,
        menu.as_ptr() as usize,
        &mut controller_children,
    );
    let mut state = [0; IN_GAME_CONTROLLER_UI / 8 + 1];
    state[IN_GAME_UI / 8] = desktop.as_ptr() as usize;
    state[IN_GAME_CONTROLLER_UI / 8] = controller.as_ptr() as usize;
    let game = Game {
        mem: Memory::current_process(),
        slot: 0,

        rotation: None,
        #[cfg(feature = "diagnostics")]
        client: String::new(),
    };
    let session = Session {
        world: WorldSession {
            state: state.as_ptr() as usize,
            area: 0,
            hash: 0,
        },
        render: 0,
    };
    std::hint::black_box((
        &atlas,
        &map,
        &world,
        &atlas_tab,
        &tabs,
        &menu,
        &controller,
        &desktop,
        &state,
    ));
    for _ in 0..2 {
        std::hint::black_box((
            &atlas_children,
            &map_children,
            &world_children,
            &atlas_tab_children,
            &tabs_children,
            &menu_children,
            &controller_children,
        ));
        let panel = Panel::find(&game, session.world).unwrap();
        assert_eq!(panel.address, atlas.as_ptr() as usize);
        assert_eq!(panel.world_ui, world.as_ptr() as usize);
        controller_children.swap(16, 17);
    }
    atlas[UI_CHILDREN / 8 + 1] = atlas[UI_CHILDREN / 8];
    std::hint::black_box(&atlas);
    assert_eq!(Panel::observe(&game, session.world), PanelState::Loading);
    atlas[UI_FLAGS / 8] = 0;
    std::hint::black_box(&atlas);
    assert_eq!(Panel::observe(&game, session.world), PanelState::Closed);
    controller_children.fill(0);
    std::hint::black_box(&controller_children);
    assert_eq!(
        Panel::observe(&game, session.world),
        PanelState::Unavailable
    );
}

#[test]
fn tracker_trusts_zero_hiveblood_only_in_the_monastery() {
    let game = Game::steam_layout_fixture();
    let mut resources = [0u32; RESOURCE_HIVEBLOOD / 4 + 1];
    let mut code = [0u16; 128];
    let row = [code.as_ptr() as usize, code.as_ptr() as usize, 0];
    let mut area = [0usize; 0xa8 / 8 + 1];
    area[0xa8 / 8] = row.as_ptr() as usize;
    let world = WorldSession {
        state: 0,
        area: area.as_ptr() as usize,
        hash: 0,
    };
    for (zone, balance, expected) in [
        ("HideoutDivine", 0, None),
        ("MapOverlook", 0, None),
        ("ChayulaLeague_Tower", 34_881, Some(34_881)),
        ("ChayulaLeague", 0, Some(0)),
        ("ChayulaLeague", 100_000, Some(100_000)),
        ("ChayulaLeague", 100_001, None),
    ] {
        code.fill(0);
        for (unit, ch) in code.iter_mut().zip(zone.encode_utf16()) {
            *unit = ch;
        }
        resources[RESOURCE_HIVEBLOOD / 4] = balance;
        std::hint::black_box((&area, &row, &code, &resources));
        assert_eq!(game.hiveblood(world, resources.as_ptr() as usize), expected);
    }
}

#[test]
fn hub_filter_uses_town_flag_and_does_not_hide_maps() {
    assert!(is_hub("G1_town", true));
    assert!(is_hub("HideoutForest", false));
    assert!(!is_hub("MapHideoutForest", false));
    assert!(!is_hub("G1_4", false));
}
