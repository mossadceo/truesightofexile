//! Native GPUI smoke test. Run this one test in its own process. It never
//! attaches to a game, starts market updates, or owns the production mutex.
use super::super::{SettingsAssets, init, window_options};
use super::{Editor, Language, PAGES, Settings, TRACKER_PAGE, TextField, View};
use crate::{
    atlas_revealer::ritual::{Planner, Selection},
    profiles::Store,
};
use gpui_kit::{
    AppContext, EntityInputHandler, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
    WindowOptions, point, px,
};
use std::sync::Arc;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, GetWindowTextW, IsWindowVisible, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SetWindowPos, WS_EX_TOPMOST,
};

#[test]
#[ignore = "requires a Windows desktop and a native GPUI renderer"]
fn desktop_and_overlay_pages() {
    crate::platform::set_dpi_awareness();
    let dir = crate::test_dir();
    let path = dir.join(format!("gpui-smoke-{}.json", std::process::id()));
    std::fs::write(
        &path,
        br#"{
            "auto_connect": false,
            "atlas_revealer": {
                "enabled": true, "ritual_planner": true,
                "show_border": true, "show_recruits": true
            }
        }"#,
    )
    .unwrap();
    let profile = Store::open(path.clone()).unwrap();
    let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let check = finished.clone();
    gpui_kit::application()
        .with_assets(SettingsAssets)
        .run(move |cx| {
            init(cx, Language::Ru).unwrap();
            let options = WindowOptions {
                focus: false,
                show: false,
                ..window_options(cx)
            };
            let (handle, view) = gpui_kit::open_window(options, cx, |window, cx| {
                let editor = Editor::new(window, cx, profile.clone());
                cx.new(|_| View::new(editor))
            })
            .unwrap();
            let editor = view.read(cx).editor.clone();
            let hwnd = editor.hwnd();
            let topmost =
                || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 };
            unsafe {
                assert_ne!(
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        -12000,
                        -12000,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER
                    ),
                    0
                );
            }
            for overlay in [false, true] {
                if overlay {
                    // Use the test window as a stand-in owner. Placement and restoration
                    // go through the same Win32 path without taking foreground focus.
                    editor.enter_overlay(hwnd, (-12000, -12000), (-11800, -11800), false);
                }
                assert_eq!(topmost(), overlay);
                for language in [Language::Ru, Language::En] {
                    editor.set_balances(crate::tracker::Balances {
                        hiveblood: Some(33_739),
                        last_known: overlay,
                        gold: Some(4_837_750),
                    });
                    for page in 0..PAGES.len() {
                        handle
                            .update(cx, |_, window, cx| {
                                if page == TRACKER_PAGE {
                                    let position = point(
                                        window.viewport_size().width - px(20.),
                                        super::TITLE_BAR_HEIGHT + px(12.),
                                    );
                                    window.dispatch_event(
                                        PlatformInput::MouseDown(MouseDownEvent {
                                            position,
                                            button: MouseButton::Left,
                                            click_count: 1,
                                            ..Default::default()
                                        }),
                                        cx,
                                    );
                                    window.dispatch_event(
                                        PlatformInput::MouseUp(MouseUpEvent {
                                            position,
                                            button: MouseButton::Left,
                                            click_count: 1,
                                            ..Default::default()
                                        }),
                                        cx,
                                    );
                                }
                                view.update(cx, |view, cx| {
                                    if view.language() != language {
                                        view.edit(cx, |s| s.language = language);
                                        view.apply_language(window, cx);
                                    }
                                    if page != TRACKER_PAGE {
                                        view.page = page;
                                    }
                                    view.route_targets = false;
                                    view.atlas_reward_weights = true;
                                    view.atlas_group = Some(0);
                                    cx.notify();
                                });
                                window.refresh();
                                window.draw(cx).clear(cx);
                            })
                            .unwrap();
                        assert_eq!(view.read(cx).page, page);
                        assert_eq!(view.read(cx).language(), language);
                        assert!(view.read(cx).feedback().is_none());
                        if page == 1 {
                            let before = profile.current().large.offset;
                            let x = if language == Language::En {
                                3.5
                            } else {
                                -10.25
                            };
                            let field = TextField::LargeX;
                            let input = view.read(cx).inputs[&field].clone();
                            for text in ["-".to_owned(), x.to_string()] {
                                handle
                                    .update(cx, |_, window, cx| {
                                        input.update(cx, |input, cx| {
                                            input.select_all(window, cx);
                                            input.replace_text_in_range(None, &text, window, cx)
                                        });
                                    })
                                    .unwrap();
                                let invalid = text == "-";
                                assert_eq!(view.read(cx).invalid_fields.contains(&field), invalid);
                                assert_eq!(
                                    profile.current().large.offset,
                                    if invalid { before } else { [x, before[1]] }
                                );
                            }
                        }
                        if page == 2 {
                            let before = profile.current();
                            let original = before.uniform_icon_size.to_string();
                            let field = TextField::UniformSize;
                            let input = view.read(cx).inputs[&field].clone();
                            for text in ["-", "0", original.as_str()] {
                                handle
                                    .update(cx, |_, window, cx| {
                                        input.update(cx, |input, cx| {
                                            input.select_all(window, cx);
                                            input.replace_text_in_range(None, text, window, cx)
                                        });
                                    })
                                    .unwrap();
                                assert_eq!(view.read(cx).feedback().is_some(), text != original);
                                assert!(Arc::ptr_eq(&before, &profile.current()));
                            }
                            for picker in [true, false] {
                                handle
                                    .update(cx, |_, window, cx| {
                                        view.update(cx, |view, cx| {
                                            if picker {
                                                view.open_picker(window, cx);
                                            } else {
                                                view.close_picker(window, cx);
                                                view.route_targets = true;
                                            }
                                        });
                                        window.refresh();
                                        window.draw(cx).clear(cx);
                                    })
                                    .unwrap();
                                assert_eq!(view.read(cx).picker.is_some(), picker);
                                assert!(view.read(cx).error.is_none());
                            }
                        }
                    }
                    let mut title = [0u16; 128];
                    let len =
                        unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
                    assert!(
                        String::from_utf16_lossy(&title[..len as usize])
                            .ends_with(language.text("Настройки", "Settings"))
                    );
                    assert!(
                        !profile.current().auto_connect && !profile.current().expedition.enabled
                    );
                    eprintln!("GPUI {language:?} overlay={overlay}: {} pages", PAGES.len());
                }
            }
            assert_eq!(editor.leave_overlay(), hwnd);
            assert!(!topmost());
            let mut popup = None;
            let bounds = crate::display::Bounds {
                x: -12000,
                y: -12000,
                width: 960,
                height: 700,
            };
            let selection = Selection {
                planner: Some(Arc::new(Planner {
                    ready: true,
                    ..Planner::default()
                })),
                ..Selection::default()
            };
            editor.set_ritual(&selection, Some(bounds));
            editor.set_ritual(&selection, None);
            editor.update_ritual_window(&mut popup, cx);
            assert!(popup.is_none());
            editor.set_ritual(&selection, Some(bounds));
            editor.update_ritual_window(&mut popup, cx);
            popup
                .as_ref()
                .unwrap()
                .update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            let ritual =
                editor.shared.lock().unwrap().ritual_hwnd as windows_sys::Win32::Foundation::HWND;
            assert!(!ritual.is_null());
            assert_ne!(unsafe { IsWindowVisible(ritual) }, 0);
            editor.set_ritual(&selection, None);
            editor.update_ritual_window(&mut popup, cx);
            assert!(popup.is_some());
            assert_eq!(unsafe { IsWindowVisible(ritual) }, 0);
            editor.set_ritual(&selection, Some(bounds));
            assert_ne!(unsafe { IsWindowVisible(ritual) }, 0);
            editor.set_ritual(&Selection::default(), None);
            editor.update_ritual_window(&mut popup, cx);
            assert!(popup.is_none());
            // A close event can arrive between a profile publication and the
            // next GPUI draw. Only the window showing the new version may edit it.
            let stale = cx.new(|_| super::RitualWindow::new(editor.clone()));
            let shown = profile.current();
            let newer = profile
                .set_ritual_filter(&shown, vec!["Mageblood".into()])
                .unwrap();
            stale.update(cx, |view, cx| view.close(cx));
            assert!(Arc::ptr_eq(&profile.current(), &newer.settings));
            assert!(profile.current().atlas_revealer.ritual_planner);
            let current = cx.new(|_| super::RitualWindow::new(editor.clone()));
            current.update(cx, |view, cx| view.close(cx));
            assert!(!profile.current().atlas_revealer.ritual_planner);
            assert!(profile.flush().is_none());
            finished.store(true, std::sync::atomic::Ordering::Release);
            cx.quit();
        });
    assert!(check.load(std::sync::atomic::Ordering::Acquire));
    let saved = Settings::read(&path).unwrap();
    assert!(!saved.auto_connect);
    assert_eq!(saved.language, Language::En);
    assert_eq!(saved.large.offset[0], 3.5);
    assert!(!saved.atlas_revealer.ritual_planner);
    assert_eq!(saved.atlas_revealer.ritual_reward_filter, ["Mageblood"]);
    std::fs::remove_file(path).unwrap();
}
