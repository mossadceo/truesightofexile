use gpui_kit::assets::IconName;
use gpui_kit::base::{Disableable, Selectable};
use gpui_kit::component::{
    Icon, Sizable, TITLE_BAR_HEIGHT, TitleBar,
    button::{Button, ButtonVariants},
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    input::{Input, InputEvent, InputState},
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use super::{
    ACCENT, CANVAS, CHROME, CONTROL_EDGE, ERROR_INK, Editor, HAIRLINE, HEADING_INK, INK, PANEL,
    RAISED, SECONDARY_INK, icon_matches, icon_name,
};
use crate::{
    branding::HEADER_LOGO,
    connection::ConnectionStatus,
    icons::IconSheet,
    profiles::{Active, EditError},
    settings::{Language, Settings, Style},
};

mod controls;
mod fields;
mod icons;
mod presets;
use fields::{ColorField, Field, Fields, Flag, SliderField, TextField, toggle};
mod atlas_settings;
mod expedition;
mod ritual_settings;
#[cfg(test)]
mod smoke;

pub struct View {
    editor: Editor,
    header_logo: Arc<Image>,
    page: usize,
    reward_page: usize,
    settings: Arc<Settings>,
    inputs: HashMap<TextField, Entity<InputState>>,
    selected: String,
    picker: Option<usize>,
    picker_focus: Option<FocusHandle>,
    picker_opener: Option<FocusHandle>,
    atlas: Option<Arc<IconSheet>>,
    sprites: BTreeMap<[u8; 2], Arc<Image>>,
    error: Option<String>,
    input_error: Option<(TextField, String)>,
    hotkey_focus: Option<FocusHandle>,
    size_slider: Option<Entity<SliderState>>,
    confirm_preset_delete: bool,
    route_targets: bool,
    preset_name_error: bool,
    visibility_undo: Vec<(String, Style, Style)>,
    invalid_fields: std::collections::HashSet<TextField>,
    atlas_group: Option<usize>,
    adding_atlas_group: bool,
    atlas_category_scroll: ScrollHandle,
    atlas_colors: HashMap<ColorField, Entity<ColorPickerState>>,
    atlas_sliders: HashMap<SliderField, Entity<SliderState>>,
    atlas_reward_weights: bool,

    ritual_popup: bool,
}

impl View {
    fn language(&self) -> Language {
        self.settings.language
    }

    fn placeholder(&self, path: &TextField) -> &'static str {
        let lang = self.language();
        match path {
            TextField::RewardSearch => lang.text(
                "Награда или руна на русском или английском",
                "Reward or rune in English or Russian",
            ),
            TextField::IconSearch | TextField::TargetSearch => {
                lang.text("Поиск по названию", "Search by name")
            }
            TextField::PresetName => lang.text("Имя личного пресета", "Personal preset name"),

            TextField::NewGroup => lang.text("Новая категория", "New category"),
            TextField::AtlasSearch => lang.text(
                "Поиск по картам и содержимому через запятую",
                "Search maps and content, comma separated",
            ),
            TextField::Clip => lang.text("По умолчанию", "Default"),
            _ => "",
        }
    }

    fn apply_language(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.language();
        gpui_kit::component::set_locale(lang.text("ru", "en"));
        window.set_window_title(lang.text(
            "TrueSight Of Exile — Настройки",
            "TrueSight Of Exile — Settings",
        ));
        for (path, input) in &self.inputs {
            let placeholder = self.placeholder(path);
            input.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
        }
    }

    pub fn new(editor: Editor) -> Self {
        Self::create(editor, false)
    }

    fn create(editor: Editor, ritual_popup: bool) -> Self {
        let Active {
            settings,
            icons: atlas,
        } = editor.profile.active();
        Self {
            editor,
            header_logo: Arc::new(Image::from_bytes(ImageFormat::Png, HEADER_LOGO.to_vec())),
            page: 0,
            reward_page: 0,
            settings,
            inputs: HashMap::new(),
            selected: "boss".into(),
            picker: None,
            picker_focus: None,
            picker_opener: None,
            atlas,
            sprites: BTreeMap::new(),
            error: None,
            input_error: None,
            hotkey_focus: None,
            size_slider: None,
            confirm_preset_delete: false,
            route_targets: false,
            preset_name_error: false,
            visibility_undo: Vec::new(),
            invalid_fields: Default::default(),
            atlas_group: None,
            adding_atlas_group: false,
            atlas_category_scroll: ScrollHandle::new(),
            atlas_colors: HashMap::new(),
            atlas_sliders: HashMap::new(),
            atlas_reward_weights: false,

            ritual_popup,
        }
    }

    pub(super) fn ritual_popup(editor: Editor) -> Self {
        Self::create(editor, true)
    }

    fn hotkey_control(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self
            .hotkey_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let capturing = self.editor.capturing_hotkey();
        let lang = self.language();
        let hotkey = self.settings.settings_hotkey.as_str();
        let available = self.editor.hotkey_available(hotkey);
        let label = if capturing {
            lang.text("Новая клавиша · Esc", "New shortcut · Esc")
                .to_owned()
        } else if available {
            hotkey.to_owned()
        } else {
            format!("{} · {hotkey}", lang.text("Недоступно", "Unavailable"))
        };
        let change_shortcut = lang.text("Изменить горячую клавишу", "Change shortcut");
        let accessible_name = if capturing {
            lang.text(
                "Отменить переназначение · Esc",
                "Cancel shortcut capture · Esc",
            )
            .to_owned()
        } else if available {
            format!("{change_shortcut} · {hotkey}")
        } else {
            format!("{change_shortcut} · {label}")
        };
        div()
            .id("settings-hotkey")
            .occlude()
            .mr_2()
            .track_focus(&focus)
            .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                if view.editor.capturing_hotkey() {
                    view.editor.set_hotkey_capture(false);
                    view.error = None;
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if !view.editor.capturing_hotkey() || event.is_held {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
                let key = &event.keystroke;
                if key.key == "escape" {
                    view.editor.set_hotkey_capture(false);
                    view.error = None;
                } else {
                    let m = key.modifiers;
                    let binding = format!(
                        "{}{}{}{}",
                        if m.control { "Ctrl+" } else { "" },
                        if m.alt { "Alt+" } else { "" },
                        if m.shift { "Shift+" } else { "" },
                        key.key.to_ascii_uppercase()
                    );
                    if cfg!(feature = "diagnostics")
                        && crate::platform::parse_hotkey(&binding).is_some()
                        && !crate::platform::settings_shortcut_allowed(&binding)
                    {
                        view.error = Some(
                            view.language()
                                .text(
                                    "F9 и Ctrl+Shift+F9 заняты диагностикой.",
                                    "F9 and Ctrl+Shift+F9 are reserved for diagnostics.",
                                )
                                .into(),
                        );
                    } else if m.platform || !crate::platform::settings_shortcut_allowed(&binding) {
                        view.error = Some(
                            view.language()
                                .text(
                                    "Эта клавиша недоступна. Попробуйте другую.",
                                    "This shortcut is unavailable. Try another.",
                                )
                                .into(),
                        );
                    } else {
                        view.edit(cx, |s| s.settings_hotkey = binding);
                        view.editor.set_hotkey_capture(false);
                    }
                }
                cx.notify();
            }))
            .child(
                Button::new("capture-hotkey")
                    .outline()
                    .small()
                    .label(label)
                    .accessibility_label(accessible_name)
                    .tooltip(if capturing {
                        lang.text(
                            "F1–F11 или буква/цифра с Ctrl, Alt или Shift. Esc отменяет.",
                            "F1–F11 or a letter/digit with Ctrl, Alt, or Shift. Esc cancels.",
                        )
                    } else {
                        change_shortcut
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.editor.set_hotkey_capture(!capturing);
                        view.error = None;
                        if !capturing {
                            focus.focus(window, cx);
                        }
                        cx.notify();
                    })),
            )
    }

    pub fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((Active { settings, icons }, refresh)) = self.editor.profile.take_reload() {
            if refresh == crate::profiles::Refresh::Ritual {
                self.settings = settings;
                cx.notify();
                return;
            }
            self.confirm_preset_delete = false;
            self.preset_name_error = false;
            self.visibility_undo.clear();
            self.invalid_fields.clear();
            self.input_error = None;
            self.atlas_colors.clear();
            self.atlas_sliders.clear();
            self.settings = settings.clone();
            if !self.settings.styles.contains_key(&self.selected) {
                self.selected = "boss".into();
            }
            self.apply_language(window, cx);
            self.sync_size_slider(window, cx);
            for (path, input) in &self.inputs {
                if let Some(text) = path.value(&self.settings) {
                    input.update(cx, |input, cx| input.set_value(text, window, cx));
                }
            }
            self.atlas = icons;
            self.sprites.clear();
            self.picker = None;
            self.error = None;
        }
        cx.notify();
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        let mut next = self.current_settings();
        change(&mut next);
        self.commit_settings(next, cx);
    }

    fn toggle(&mut self, flag: &Flag, checked: bool, cx: &mut Context<Self>) {
        let mut next = self.current_settings();
        if flag.set(&mut next, checked).is_some() {
            next.remember_route_preset();
            self.commit_settings(next, cx);
        }
    }

    fn commit_settings(&mut self, settings: Settings, cx: &mut Context<Self>) -> bool {
        self.publish(settings, None, cx)
    }

    fn publish(
        &mut self,
        settings: Settings,
        field: Option<&TextField>,
        cx: &mut Context<Self>,
    ) -> bool {
        let result = self.editor.profile.publish(&self.settings, settings);
        let published = result.is_ok();
        match result {
            Ok(Active { settings, icons }) => {
                if self.settings.atlas != settings.atlas {
                    self.atlas = icons;
                    self.sprites.clear();
                    self.picker = None;
                }
                self.confirm_preset_delete = false;
                self.settings = settings;
                self.error = None;
                self.input_error = None;
                if let Some(field) = field {
                    self.invalid_fields.remove(field);
                }
            }
            Err(EditError::Invalid(message)) => {
                if let Some(field) = field {
                    self.invalid_input(field, message);
                } else {
                    self.error = Some(message);
                }
            }
            Err(EditError::Superseded) => {
                self.error = Some(
                    self.language()
                        .text(
                            "Профиль обновился. Повторите изменение.",
                            "The profile was reloaded. Try the change again.",
                        )
                        .into(),
                );
            }
        }
        cx.notify();
        published
    }

    fn feedback(&self) -> Option<&str> {
        self.error
            .as_deref()
            .or_else(|| self.input_error.as_ref().map(|(_, text)| text.as_str()))
    }

    fn current_settings(&self) -> Settings {
        (*self.settings).clone()
    }
}

fn panel(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_4()
        .rounded(px(10.))
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(HAIRLINE))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(HEADING_INK))
                .mb_2()
                .child(title.into()),
        )
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.ritual_popup {
            return div()
                .size_full()
                .font_family("Geologica")
                .flex()
                .flex_col()
                .bg(rgb(CANVAS))
                .text_color(rgb(INK))
                .child(TitleBar::new().bg(rgb(CHROME)).child("Head of the King"))
                .child(
                    div()
                        .id("ritual-planner-scroll")
                        .p_3()
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .child(self.ritual_results(cx)),
                )
                .into_any_element();
        }
        let lang = self.language();
        let (status, profile) = self.editor.presentation();
        let (radar_hidden, radar_in_hub) = self.editor.radar_visibility();
        let auto_connect = self.settings.auto_connect;
        let active_section = if self.route_targets { 3 } else { self.page };
        let page_title = if self.route_targets {
            lang.text("Цели маршрута", "Route targets")
        } else {
            lang.text(PAGES[self.page].0, PAGES[self.page].1)
        };
        let (status, indicator) = match status {
            ConnectionStatus::Connected => (lang.text("Подключено", "Connected"), ACCENT),
            ConnectionStatus::Connecting => (lang.text("Подключение…", "Connecting…"), ACCENT),
            ConnectionStatus::WindowOnly => (
                lang.text("Нет данных игры", "Game data unavailable"),
                SECONDARY_INK,
            ),
            ConnectionStatus::Disconnected => {
                (lang.text("Отключено", "Disconnected"), SECONDARY_INK)
            }
        };
        let menu = |pages: std::ops::Range<usize>| {
            div().flex().flex_col().gap_1().children(pages.map(|page| {
                let (ru, en, icon) = PAGES[page];
                Button::new(("settings-section", page))
                    .ghost()
                    .h(px(32.))
                    .accessibility_label(lang.text(ru, en))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(2.))
                                    .h(px(12.))
                                    .flex_shrink_0()
                                    .when(active_section == page, |mark| mark.bg(rgb(ACCENT))),
                            )
                            .text_color(rgb(if active_section == page {
                                ACCENT
                            } else {
                                SECONDARY_INK
                            }))
                            .child(Icon::new(icon).size_4().flex_shrink_0())
                            .child(lang.text(ru, en)),
                    )
                    .selected(active_section == page)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.page = page;
                        view.route_targets = false;
                        view.confirm_preset_delete = false;
                        view.picker = None;
                        cx.notify();
                    }))
            }))
        };
        let radar_menu = menu(0..4);
        let atlas_menu = menu(4..7);
        let expedition_menu = menu(7..PAGES.len());
        let fill_icons = self.page == 2 && self.picker.is_none();
        let content = if let Some(page) = self.picker {
            self.picker(page, cx)
        } else {
            let mut column = div()
                .flex()
                .flex_col()
                .gap_3()
                .when(fill_icons, |column| column.flex_1().min_h(px(0.)));
            column = match self.page {
                0 => column.child(self.card(
                    lang.text("Видимость", "Visibility"),
                    VISIBILITY,
                    window,
                    cx,
                ).child(div().mt_2().flex().child(Button::new("toggle-radar").outline()
                    .label(if radar_hidden {
                        lang.text("Возобновить показ радара", "Resume radar")
                    } else {
                        lang.text("Временно скрыть радар", "Temporarily hide radar")
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.editor.toggle_radar();
                        cx.notify();
                    }))))
                    .when(radar_hidden || (radar_in_hub && self.settings.hide_hubs), |card| {
                        card.child(div().text_sm().child(if radar_hidden {
                            lang.text("Показ радара приостановлен до возобновления или перезапуска.", "Radar is paused until you resume or restart.")
                        } else {
                            lang.text("Радар скрыт настройкой «Скрывать в городах и убежищах».", "Radar is hidden by the Hide in towns and hideouts setting.")
                        }))
                    })),
                1 => column
                    .child(self.calibration_card(true, window, cx))
                    .child(self.calibration_card(false, window, cx)),
                2 => column.child(self.icons(window, cx)),
                3 => column
                    .child(self.preset_controls(window, cx))
                    .child(self.card(
                        lang.text("Режимы маршрута", "Route modes"),
                        ROUTE_MODES,
                        window,
                        cx,
                    ))
                    .child(self.card(
                        lang.text("Общие настройки линий", "Line settings for all presets"),
                        ROUTE_LOOK,
                        window,
                        cx,
                    )),
                7 => column.child(self.expedition_page(window, cx)),
                _ => column.child(self.atlas_page(window, cx)),
            };
            column.into_any_element()
        };
        div()
            .size_full()
            .font_family("Geologica")
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(INK))
            .child(
                div()
                    .relative()
                    .child(
                        TitleBar::new()
                            .pl_2()
                            .bg(rgb(CHROME))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        // Keep the Windows caption drag hitbox off the button.
                                        div().id("connection-control").occlude().child(
                                            Button::new("connection")
                                                .small()
                                                .icon(IconName::Power)
                                                .label(if auto_connect {
                                                    lang.text("Отключить", "Disconnect")
                                                } else {
                                                    lang.text("Подключить", "Connect")
                                                })
                                                .when(auto_connect, |button| button.primary())
                                                .when(!auto_connect, |button| button.outline())
                                                .tooltip(if auto_connect {
                                                    lang.text(
                                                        "Отключить подключение к PoE2",
                                                        "Disable connection to PoE2",
                                                    )
                                                } else {
                                                    lang.text(
                                                        "Включить подключение к PoE2",
                                                        "Enable connection to PoE2",
                                                    )
                                                })
                                                .on_click(cx.listener(|view, _, _, cx| {
                                                    view.edit(cx, |s| {
                                                        s.auto_connect = !s.auto_connect
                                                    });
                                                })),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .size(px(8.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(indicator)),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(SECONDARY_INK))
                                            .whitespace_nowrap()
                                            .child(status),
                                    ),
                            )
                            .child(self.hotkey_control(cx)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .w_full()
                            .h(TITLE_BAR_HEIGHT)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(img(self.header_logo.clone()).size(px(24.))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        div()
                            .id("settings-navigation")
                            .overflow_y_scroll()
                            .w(px(240.))
                            .flex_shrink_0()
                            .bg(rgb(CHROME))
                            .border_r_1()
                            .border_color(rgb(HAIRLINE))
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .px_2()
                                    .pt_2()
                                    .text_sm()
                                    .text_color(rgb(SECONDARY_INK))
                                    .child(lang.text("Радар", "Radar")),
                            )
                            .child(radar_menu)
                            .child(
                                div()
                                    .px_2()
                                    .pt_3()
                                    .text_sm()
                                    .text_color(rgb(SECONDARY_INK))
                                    .child(lang.text("Атлас", "Atlas")),
                            )
                            .child(atlas_menu)
                            .child(
                                div()
                                    .px_2()
                                    .pt_3()
                                    .text_sm()
                                    .text_color(rgb(SECONDARY_INK))
                                    .child(lang.text("Экспедиция", "Expedition")),
                            )
                            .child(expedition_menu)
                            .child(div().flex_1())
                            .child(
                                div()
                                    .px_2()
                                    .pt_2()
                                    .text_sm()
                                    .text_color(rgb(SECONDARY_INK))
                                    .child(lang.text("Язык", "Language"))
                                    .child(div().flex().gap_2().mt_1().children(
                                        [(Language::Ru, "Русский"), (Language::En, "English")].map(
                                            |(language, label)| {
                                                Button::new(label)
                                                    .outline()
                                                    .label(label)
                                                    .selected(lang == language)
                                                    .on_click(cx.listener(
                                                        move |view, _, window, cx| {
                                                            if view.language() != language {
                                                                view.edit(cx, |s| {
                                                                    s.language = language
                                                                });
                                                                view.apply_language(window, cx);
                                                            }
                                                        },
                                                    ))
                                            },
                                        ),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px_6()
                                    .pt_5()
                                    .pb_3()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(HEADING_INK))
                                            .child(page_title),
                                    )
                                    .when(self.page == 3 && !self.route_targets, |header| {
                                        header.child(self.field(
                                            toggle!(show_routes),
                                            lang.text("Показывать маршруты", "Show routes"),
                                            window,
                                            cx,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .id(("settings-scroll", self.page))
                                    .flex_1()
                                    .min_h(px(0.))
                                    .when(fill_icons, |page| page.flex().flex_col())
                                    .when(!fill_icons, |page| page.overflow_y_scroll())
                                    .when(self.page == 5, |page| {
                                        page.track_scroll(&self.atlas_category_scroll)
                                    })
                                    .px_6()
                                    .pb_4()
                                    .child(content),
                            )
                            .child(
                                div()
                                    .px_6()
                                    .py_2()
                                    .border_t_1()
                                    .border_color(rgb(HAIRLINE))
                                    .bg(rgb(PANEL))
                                    .text_sm()
                                    .when(self.feedback().is_none(), |footer| footer.text_xs())
                                    .text_color(rgb(if self.feedback().is_some() {
                                        ERROR_INK
                                    } else {
                                        SECONDARY_INK
                                    }))
                                    .child(self.feedback().unwrap_or(&profile).to_owned()),
                            ),
                    ),
            )
            .into_any_element()
    }
}

const PAGES: [(&str, &str, IconName); 8] = [
    ("Карта и видимость", "Map and visibility", IconName::Map),
    ("Калибровка", "Calibration", IconName::Settings),
    ("Иконки", "Icons", IconName::Star),
    ("Маршруты", "Routes", IconName::ArrowRight),
    ("Atlas Revealer", "Atlas Revealer", IconName::Map),
    ("Категории карт", "Map categories", IconName::ArrowRight),
    ("Ритуал", "Ritual", IconName::Star),
    ("Цены наград", "Reward prices", IconName::Search),
];

const VISIBILITY: Fields = &[
    (
        toggle!(hide_hubs),
        "Скрывать в городах и убежищах",
        "Hide in towns and hideouts",
    ),
    (
        toggle!(hide_sleeping),
        "Скрывать вне сетевой области",
        "Hide objects outside network range",
    ),
    (
        toggle!(auto_coop),
        "Автоцентрирование в кооперативе",
        "Auto-center in co-op",
    ),
    (
        toggle!(contour),
        "Показывать контур зоны",
        "Show area outline",
    ),
];
const LARGE: Fields = &[
    (
        Field::Text(TextField::LargeScale),
        "Масштаб карты",
        "Map scale",
    ),
    (Field::Text(TextField::LargeX), "Смещение X", "X offset"),
    (Field::Text(TextField::LargeY), "Смещение Y", "Y offset"),
    (
        Field::Text(TextField::LargeIconScale),
        "Масштаб иконок",
        "Icon scale",
    ),
];
const MINI: Fields = &[
    (
        Field::Text(TextField::MiniScale),
        "Масштаб карты",
        "Map scale",
    ),
    (Field::Text(TextField::MiniX), "Смещение X", "X offset"),
    (Field::Text(TextField::MiniY), "Смещение Y", "Y offset"),
    (
        Field::Text(TextField::MiniIconScale),
        "Масштаб иконок",
        "Icon scale",
    ),
];
const CLIP: Fields = &[
    (
        Field::Text(TextField::Clip),
        "Слева, сверху, справа, снизу",
        "Left, top, right, bottom",
    ),
    (
        toggle!(contour_in_clip),
        "Обрезать контур",
        "Clip the outline",
    ),
    (
        toggle!(poi_in_clip),
        "Обрезать POI и пути",
        "Clip POIs and routes",
    ),
];
const ROUTE_MODES: Fields = &[
    (
        toggle!(routes.selected),
        "Путь к автоматически выбранной цели",
        "Route to the automatically selected target",
    ),
    (
        toggle!(routes.multiple),
        "Пути к нескольким целям",
        "Routes to multiple targets",
    ),
];
const ROUTE_LOOK: Fields = &[
    (toggle!(routes.smooth), "Сглаживать путь", "Smooth routes"),
    (Field::Text(TextField::LineWidth), "Толщина", "Line width"),
    (
        toggle!(routes.hide_reached),
        "Скрывать достигнутые цели",
        "Hide reached targets",
    ),
];
