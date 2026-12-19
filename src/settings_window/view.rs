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
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::Arc,
};

use super::{
    ACCENT, CANVAS, CHROME, CONTROL_EDGE, ERROR_INK, Editor, HAIRLINE, HEADING_INK, INK, PANEL,
    RAISED, SECONDARY_INK, icon_matches, icon_name,
};
use crate::{
    atlas::Atlas,
    branding::HEADER_LOGO,
    connection::ConnectionStatus,
    route_presets::{Preset, PresetBook},
    settings::{Language, Settings, Style},
};

mod atlas_settings;
mod ritual_settings;

pub struct View {
    editor: Editor,
    header_logo: Arc<Image>,
    page: usize,
    data: Value,
    inputs: HashMap<String, Entity<InputState>>,
    selected: String,
    picker: Option<usize>,
    picker_focus: Option<FocusHandle>,
    picker_opener: Option<FocusHandle>,
    atlas: Option<Atlas>,
    sprites: BTreeMap<[u8; 2], Arc<Image>>,
    error: Option<String>,
    hotkey_focus: Option<FocusHandle>,
    size_slider: Option<Entity<SliderState>>,
    confirm_preset_delete: bool,
    route_targets: bool,
    preset_name_error: bool,
    visibility_undo: Vec<(String, Value, Value)>,
    invalid_fields: std::collections::HashSet<String>,
    atlas_group: Option<usize>,
    adding_atlas_group: bool,
    atlas_category_scroll: ScrollHandle,
    atlas_colors: HashMap<String, Entity<ColorPickerState>>,
    atlas_sliders: HashMap<String, Entity<SliderState>>,
    atlas_reward_weights: bool,
    hideout_filter_limit: usize,
    ritual_popup: bool,
}

impl View {
    fn language(&self) -> Language {
        if self.data["language"] == "en" {
            Language::En
        } else {
            Language::Ru
        }
    }

    fn placeholder(&self, path: &str) -> &'static str {
        let lang = self.language();
        match path {
            "search" | "target-search" => lang.text("Поиск по названию", "Search by name"),
            "preset-name" => lang.text("Имя личного пресета", "Personal preset name"),
            "hideout-reward-search" => {
                lang.text("Поиск по названию награды", "Search reward names")
            }
            "atlas-new-group" => lang.text("Новая категория", "New category"),
            "/atlas_revealer/search" => lang.text(
                "Поиск по картам и содержимому через запятую",
                "Search maps and content, comma separated",
            ),
            "/large_clip" => lang.text("По умолчанию", "Default"),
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

    pub fn new(editor: Editor, settings: &Settings, path: PathBuf) -> Self {
        Self::create(editor, settings, path, false)
    }
    fn create(editor: Editor, settings: &Settings, path: PathBuf, ritual_popup: bool) -> Self {
        Self {
            editor,
            header_logo: Arc::new(Image::from_bytes(ImageFormat::Png, HEADER_LOGO.to_vec())),
            page: 0,
            data: json!(settings),
            inputs: HashMap::new(),
            selected: "boss".into(),
            picker: None,
            picker_focus: None,
            picker_opener: None,
            atlas: if ritual_popup {
                None
            } else {
                settings.load_atlas(&path).ok().flatten()
            },
            sprites: BTreeMap::new(),
            error: None,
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
            hideout_filter_limit: 64,
            ritual_popup,
        }
    }

    pub(super) fn ritual_popup(editor: Editor, settings: &Settings) -> Self {
        let path = editor.path().to_owned();
        Self::create(editor, settings, path, true)
    }

    fn hotkey_control(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self
            .hotkey_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let capturing = self.editor.capturing_hotkey();
        let lang = self.language();
        let hotkey = self.data["settings_hotkey"].as_str().unwrap_or("F10");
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
                        && crate::overlay::parse_hotkey(&binding).is_some()
                        && !crate::overlay::settings_shortcut_allowed(&binding)
                    {
                        view.error = Some(
                            view.language()
                                .text(
                                    "F9 и Ctrl+Shift+F9 заняты диагностикой.",
                                    "F9 and Ctrl+Shift+F9 are reserved for diagnostics.",
                                )
                                .into(),
                        );
                    } else if m.platform || !crate::overlay::settings_shortcut_allowed(&binding) {
                        view.error = Some(
                            view.language()
                                .text(
                                    "Эта клавиша недоступна. Попробуйте другую.",
                                    "This shortcut is unavailable. Try another.",
                                )
                                .into(),
                        );
                    } else {
                        view.edit("/settings_hotkey", json!(binding), cx);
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
        if let Some((settings, full)) = self.editor.take_reload() {
            if !full {
                self.data["atlas_revealer"]["ritual_reward_filter"] =
                    json!(settings.atlas_revealer.ritual_reward_filter);
                self.data["atlas_revealer"]["ritual_planner"] =
                    json!(settings.atlas_revealer.ritual_planner);
                cx.notify();
                return;
            }
            self.confirm_preset_delete = false;
            self.preset_name_error = false;
            self.visibility_undo.clear();
            self.invalid_fields.clear();
            self.atlas_colors.clear();
            self.atlas_sliders.clear();
            self.data = json!(settings);
            if self.data["styles"].get(&self.selected).is_none() {
                self.selected = "boss".into();
            }
            self.apply_language(window, cx);
            self.sync_size_slider(window, cx);
            for (path, input) in &self.inputs {
                if let Some(text) = input_text(&self.data, path) {
                    input.update(cx, |input, cx| input.set_value(text, window, cx));
                }
            }
            self.reload_atlas(&settings);
            self.error = None;
        }
        cx.notify();
    }

    fn reload_atlas(&mut self, settings: &Settings) {
        self.atlas = settings.load_atlas(self.editor.path()).ok().flatten();
        self.sprites.clear();
        self.picker = None;
    }

    fn edit(&mut self, path: &str, value: Value, cx: &mut Context<Self>) {
        let mut candidate = self.data.clone();
        let Some(field) = candidate.pointer_mut(path) else {
            return;
        };
        *field = value;
        match Settings::from_value(candidate) {
            Ok(mut settings) => {
                self.invalid_fields.remove(path);
                settings.remember_route_preset();
                self.commit_settings(settings, cx);
            }
            Err(_) if calibration_hint(path, self.language()).is_some() => {
                self.invalid_fields.insert(path.to_owned());
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }

    fn commit_settings(&mut self, settings: Settings, cx: &mut Context<Self>) -> bool {
        self.confirm_preset_delete = false;
        let data = json!(settings);
        let published = self.editor.publish(settings);
        if published {
            self.data = data;
            self.error = None;
        } else {
            self.error = Some(
                self.language()
                    .text(
                        "Профиль обновился. Повторите изменение.",
                        "The profile was reloaded. Try the change again.",
                    )
                    .into(),
            );
        }
        cx.notify();
        published
    }

    fn preset_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let book: PresetBook = serde_json::from_value(self.data["route_presets"].clone())
            .expect("the editor displays validated settings");
        let active = book.active;
        let personal = matches!(active, Preset::Personal(_));
        let active_name = match active {
            Preset::Personal(index) => book.personal[index].label(index, lang),
            _ => active.label(lang).to_owned(),
        };
        let target_count = self.data["styles"]
            .as_object()
            .unwrap()
            .values()
            .filter(|style| style["path"] == true)
            .count();
        let delete_name = match active {
            Preset::Personal(index) if self.confirm_preset_delete => {
                Some(book.personal[index].label(index, lang))
            }
            _ => None,
        };
        let name = self.input("preset-name", window, cx);
        let entries = [Preset::Acts, Preset::BossRush, Preset::Full]
            .into_iter()
            .map(|preset| (preset, preset.label(lang).to_owned()))
            .chain(
                book.personal
                    .iter()
                    .enumerate()
                    .map(|(index, preset)| (Preset::Personal(index), preset.label(index, lang))),
            );
        let heading = format!(
            "{} · {active_name}",
            lang.text("Активный пресет", "Active preset")
        );
        panel(heading)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(entries.enumerate().map(|(index, (preset, title))| {
                        let is_active = preset == active;
                        let accessible_name = is_active.then(|| format!(
                            "{} · {title}", lang.text("Активный пресет", "Active preset"),
                        ));
                        Button::new(("route-preset", index))
                            .outline()
                            .label(title)
                            .selected(is_active)
                            .when_some(accessible_name, |button, name| button.accessibility_label(name))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if !is_active {
                                    let mut settings = view.current_settings();
                                    settings.apply_route_preset(preset);
                                    view.commit_settings(settings, cx);
                                }
                            }))
                    })),
            )
            .when(personal, |panel| panel.child(div().text_sm().child(lang.text(
                "Цели и режимы личного пресета сохраняются автоматически.",
                "Target types and route modes are saved automatically for personal presets.",
            ))))
            .when(!personal, |panel| {
                panel.child(div().text_sm().text_color(rgb(SECONDARY_INK)).child(lang.text(
                    "Цели и режимы встроенного пресета действуют до смены пресета или перезапуска.",
                    "Changes to target types and route modes last until you switch presets or restart.",
                )))
            })
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(Button::new("route-targets").primary().label(lang.text("Цели маршрута", "Route targets"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.route_targets = true;
                        view.page = 2;
                        cx.notify();
                    })))
                .child(div().text_sm().child(if target_count == 0 {
                    lang.text("В пресете не настроены типы целей", "No target types configured in this preset").to_owned()
                } else {
                    format!("{} {target_count}", lang.text("Настроено типов целей:", "Configured target types:"))
                })))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mt_2()
                    .child(div().flex_1().min_w(px(0.)).child(Input::new(&name)))
                    .child(
                        Button::new("save-personal-preset")
                            .outline()
                            .label(lang.text("Создать личную копию", "Create personal copy"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let mut settings = view.current_settings();
                                match settings
                                    .save_personal_route_preset(name.read(cx).value().as_str())
                                {
                                    Ok(()) => {
                                        if view.commit_settings(settings, cx) {
                                            view.preset_name_error = false;
                                            name.update(cx, |input, cx| {
                                                input.set_value("", window, cx)
                                            });
                                        }
                                    }
                                    Err(_) => {
                                        view.preset_name_error = true;
                                        cx.notify();
                                    }
                                }
                            })),
                    ),
            )
            .when(self.preset_name_error, |panel| {
                panel.child(div().text_sm().text_color(rgb(ERROR_INK)).child(
                    lang.text("Введите имя личной копии длиной от 1 до 80 символов.", "Enter a name between 1 and 80 characters."),
                ))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .mt_2()
                    .child(
                        Button::new("import-preset")
                            .outline()
                            .label(lang.text("Импортировать", "Import"))
                            .on_click(cx.listener(|view, _, _, cx| view.import_preset(cx))),
                    )
                    .child(
                        Button::new("export-preset")
                            .outline()
                            .label(lang.text("Экспортировать", "Export"))
                            .disabled(!personal)
                            .on_click(cx.listener(|view, _, _, cx| view.export_preset(cx))),
                    )
                    .when(personal, |actions| {
                        actions.child(
                            Button::new("delete-preset")
                                .outline()
                                .label(lang.text("Удалить", "Delete"))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.confirm_preset_delete = true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when_some(delete_name, |panel, name| {
                panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .mt_2()
                        .child(format!(
                            "{} «{name}»?",
                            lang.text("Удалить пресет", "Delete preset")
                        ))
                        .child(
                            Button::new("confirm-preset-delete")
                                .danger()
                                .label(lang.text("Удалить пресет", "Delete preset"))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    if view.confirm_preset_delete {
                                        let mut settings = view.current_settings();
                                        if settings.delete_active_personal_preset() {
                                            view.commit_settings(settings, cx);
                                        }
                                    }
                                })),
                        )
                        .child(
                            Button::new("cancel-preset-delete")
                                .outline()
                                .label(lang.text("Отмена", "Cancel"))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.confirm_preset_delete = false;
                                    cx.notify();
                                })),
                        ),
                )
            })
    }

    fn current_settings(&self) -> Settings {
        Settings::from_value(self.data.clone()).expect("the editor displays validated settings")
    }

    fn report_preset_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(message);
        cx.notify();
    }

    fn import_preset(&mut self, cx: &mut Context<Self>) {
        if self.editor.preset_dialog_active() {
            return;
        }
        let editor = self.editor.clone();
        editor.set_preset_dialog(true);
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.language()
                    .text("Импорт пресета маршрутов", "Import route preset")
                    .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let result = prompt.await;
            editor.set_preset_dialog(false);
            let _ = view.update(cx, |view, cx| match result {
                Ok(Ok(Some(paths))) => {
                    let Some(path) = paths.first() else { return };
                    let mut settings = view.current_settings();
                    match settings.import_route_preset(path) {
                        Ok(skipped) => {
                            if view.commit_settings(settings, cx) && skipped > 0 {
                                view.report_preset_error(
                                    format!(
                                        "{}: {skipped}",
                                        view.language().text(
                                            "Неизвестные POI пропущены",
                                            "Unknown POIs skipped",
                                        )
                                    ),
                                    cx,
                                );
                            }
                        }
                        Err(error) => view.report_preset_error(error.to_string(), cx),
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(error)) => view.report_preset_error(error.to_string(), cx),
                Err(error) => view.report_preset_error(error.to_string(), cx),
            });
        })
        .detach();
    }

    fn export_preset(&mut self, cx: &mut Context<Self>) {
        if self.editor.preset_dialog_active() {
            return;
        }
        let bytes = match self.current_settings().export_route_preset() {
            Ok(bytes) => bytes,
            Err(error) => {
                self.report_preset_error(error.to_string(), cx);
                return;
            }
        };
        let editor = self.editor.clone();
        editor.set_preset_dialog(true);
        let directory = editor.path().parent().unwrap_or(editor.path());
        let prompt = cx.prompt_for_new_path(directory, Some("route-preset.json"));
        cx.spawn(async move |view, cx| {
            let result = prompt.await;
            editor.set_preset_dialog(false);
            let _ = view.update(cx, |view, cx| {
                let message = match result {
                    Ok(Ok(Some(path))) => {
                        match super::export_preset(&path, editor.path(), &bytes, view.language()) {
                            Ok(()) => view
                                .language()
                                .text("Пресет экспортирован.", "Preset exported.")
                                .to_owned(),
                            Err(error) => error.to_string(),
                        }
                    }
                    Ok(Ok(None)) => return,
                    Ok(Err(error)) => error.to_string(),
                    Err(error) => error.to_string(),
                };
                view.report_preset_error(message, cx);
            });
        })
        .detach();
    }

    fn input(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = self.inputs.get(path) {
            return input.clone();
        }
        let text = input_text(&self.data, path).unwrap_or_default();
        let placeholder = self.placeholder(path);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(text)
        });
        let path = path.to_owned();
        let input_path = path.clone();
        cx.subscribe_in(
            &input,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                if input_path == "preset-name" {
                    view.preset_name_error = false;
                }
                if matches!(
                    input_path.as_str(),
                    "search"
                        | "target-search"
                        | "preset-name"
                        | "atlas-new-group"
                        | "hideout-reward-search"
                ) {
                    cx.notify();
                    return;
                }
                let text = input.read(cx).value();
                if let Some(key) = input_path.strip_prefix("hideout-min:") {
                    if let Ok(minimum) = text.parse::<u32>()
                        && minimum > 0
                    {
                        let mut rules = view.current_settings().atlas_revealer.hideout_rules;
                        let mut rule = rules.rule(key);
                        rule.minimum = minimum;
                        rules.items.insert(key.into(), rule);
                        view.edit("/atlas_revealer/hideout_rules", json!(rules), cx);
                    }
                    return;
                }
                let value = if view.data.pointer(&input_path).is_some_and(Value::is_string) {
                    json!(text.as_str())
                } else if text.trim().is_empty() {
                    Value::Null
                } else if let Some(value) = input_value(&input_path, text.as_str()) {
                    value
                } else if calibration_hint(&input_path, view.language()).is_some() {
                    view.invalid_fields.insert(input_path.clone());
                    cx.notify();
                    return;
                } else {
                    view.error = Some(
                        view.language()
                            .text("Проверьте формат значения", "Check the value format")
                            .into(),
                    );
                    cx.notify();
                    return;
                };
                view.edit(&input_path, value, cx);
                if input_path == "/uniform_icon_size" {
                    view.sync_size_slider(window, cx);
                }
            },
        )
        .detach();
        self.inputs.insert(path, input.clone());
        input
    }

    fn sync_size_slider(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slider) = &self.size_slider
            && let Some(size) = self.data["uniform_icon_size"].as_u64()
        {
            let size = size as f32;
            if slider.read(cx).value().start() != size {
                slider.update(cx, |slider, cx| slider.set_value(size, window, cx));
            }
        }
    }

    fn uniform_size(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = self.input("/uniform_icon_size", window, cx);
        let enabled = self.data["uniform_icons"] == true;
        let slider = self
            .size_slider
            .get_or_insert_with(|| {
                let size = self.data["uniform_icon_size"].as_u64().unwrap_or(32) as f32;
                let slider = cx.new(|_| {
                    SliderState::new()
                        .min(1.)
                        .max(255.)
                        .step(1.)
                        .default_value(size)
                });
                let input = input.clone();
                cx.subscribe_in(
                    &slider,
                    window,
                    move |view, _, event: &SliderEvent, window, cx| {
                        if let SliderEvent::Change(value) = event {
                            view.edit("/uniform_icon_size", json!(value.start() as u8), cx);
                            view.sync_size_slider(window, cx);
                            let size = field_text(&view.data["uniform_icon_size"]);
                            input.update(cx, |input, cx| input.set_value(size, window, cx));
                        }
                    },
                )
                .detach();
                slider
            })
            .clone();
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_4()
            .p_4()
            .rounded(px(10.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(HAIRLINE))
            .child(self.field(
                "/uniform_icons",
                self.language().text("Одинаковый размер", "Uniform size"),
                window,
                cx,
            ))
            .child(
                div().flex_1().min_w(px(40.)).child(
                    Slider::new(&slider)
                        .disabled(!enabled)
                        .accessibility_label(self.language().text("Размер иконок", "Icon size")),
                ),
            )
            .child(
                div()
                    .w(px(74.))
                    .flex_shrink_0()
                    .child(Input::new(&input).disabled(!enabled)),
            )
    }

    fn field(
        &mut self,
        path: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if path.starts_with("/atlas_revealer/") {
            if let Some(control) = self.atlas_control(path, label, window, cx) {
                return control;
            }
        }
        let key: SharedString = path.to_owned().into();
        let title: SharedString = label.to_owned().into();
        if let Some(checked) = self.data.pointer(path).and_then(Value::as_bool) {
            return div()
                .py_1()
                .child(
                    Switch::new(key.clone())
                        .label(title)
                        .checked(checked)
                        .on_change(cx.listener(move |view, checked: &bool, _, cx| {
                            view.edit(&key, json!(checked), cx)
                        })),
                )
                .into_any_element();
        }
        let input = self.input(path, window, cx);
        let hint = calibration_hint(path, self.language());
        let invalid = self.invalid_fields.contains(path);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .py_1()
            .child(
                div()
                    .min_w(px(0.))
                    .child(title)
                    .when_some(hint, |label, hint| {
                        let message = if invalid {
                            format!(
                                "{} {hint}",
                                self.language()
                                    .text("Проверьте значение.", "Check the value.")
                            )
                        } else {
                            hint.to_owned()
                        };
                        label.child(
                            div()
                                .text_sm()
                                .text_color(rgb(if invalid { ERROR_INK } else { SECONDARY_INK }))
                                .child(message),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(if path == "/large_clip" { 230. } else { 142. }))
                    .flex_shrink_0()
                    .child(Input::new(&input).aria_label(label.to_owned())),
            )
            .into_any_element()
    }

    fn card(
        &mut self,
        title: &'static str,
        fields: Fields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.language();
        panel(title).children(
            fields
                .iter()
                .map(|(path, ru, en)| self.field(path, lang.text(ru, en), window, cx)),
        )
    }

    fn calibration_card(
        &mut self,
        large: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.language();
        let fields = if large { LARGE } else { MINI };
        let title = if large {
            lang.text("Большая карта", "Large map")
        } else {
            lang.text("Миникарта", "Minimap")
        };
        self.card(title, fields, window, cx)
            .when(large, |card| {
                card.child(
                    div()
                        .mt_2()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(HEADING_INK))
                        .child(lang.text("Границы большой карты", "Large map clipping")),
                )
                .children(
                    CLIP.iter()
                        .map(|(path, ru, en)| self.field(path, lang.text(ru, en), window, cx)),
                )
            })
            .child(
                div().mt_2().child(
                    Button::new(("reset-map", usize::from(large)))
                        .outline()
                        .label(if large {
                            lang.text("Сбросить большую карту", "Reset large map")
                        } else {
                            lang.text("Сбросить миникарту", "Reset minimap")
                        })
                        .on_click(cx.listener(move |view, _, window, cx| {
                            let mut settings = view.current_settings();
                            let defaults = Settings::default();
                            if large {
                                settings.large = defaults.large;
                                settings.large_clip = defaults.large_clip;
                                settings.contour_in_clip = defaults.contour_in_clip;
                                settings.poi_in_clip = defaults.poi_in_clip;
                            } else {
                                settings.mini = defaults.mini;
                            }
                            if view.commit_settings(settings, cx) {
                                for (path, _, _) in
                                    fields.iter().chain(CLIP.iter().filter(|_| large))
                                {
                                    view.invalid_fields.remove(*path);
                                    if let Some(input) = view.inputs.get(*path) {
                                        let text = field_text(view.data.pointer(path).unwrap());
                                        input.update(cx, |input, cx| {
                                            input.set_value(text, window, cx)
                                        });
                                    }
                                }
                            }
                        })),
                ),
            )
    }

    fn sprite(&mut self, cell: [u8; 2]) -> Option<Arc<Image>> {
        let atlas = self.atlas.as_ref().filter(|atlas| atlas.contains(cell))?;
        if let Some(image) = self.sprites.get(&cell) {
            return Some(image.clone());
        }
        let bitmap: Vec<u8> = (0..64)
            .flat_map(|y| (0..64).flat_map(move |x| atlas.sample(cell, x, y)))
            .collect();
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .ok()?
            .write_image_data(&bitmap)
            .ok()?;
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, bytes));
        self.sprites.insert(cell, image.clone());
        Some(image)
    }
}

fn input_value(path: &str, text: &str) -> Option<Value> {
    if path == "/large_clip" {
        let coords = text.trim().trim_start_matches('[').trim_end_matches(']');
        let coords: Vec<i32> = coords
            .split(',')
            .map(|part| part.trim().parse())
            .collect::<Result<_, _>>()
            .ok()?;
        let [left, top, right, bottom]: [i32; 4] = coords.try_into().ok()?;
        return (left < right && top < bottom).then(|| json!([left, top, right, bottom]));
    }
    serde_json::from_str(text).ok()
}

fn calibration_hint(path: &str, lang: Language) -> Option<&'static str> {
    Some(match path {
        "/large/scale" | "/mini/scale" => lang.text("0.01–3 · 1 = масштаб игры", "0.01–3 · 1 = game scale"),
        "/large/icon_scale" | "/mini/icon_scale" => lang.text("0–4 · исходное значение 1", "0–4 · default 1"),
        "/large/offset/0" | "/mini/offset/0" => lang.text("От −8192 до 8192 px · плюс вправо", "−8192 to 8192 px · positive moves right"),
        "/large/offset/1" | "/mini/offset/1" => lang.text("От −8192 до 8192 px · плюс вниз", "−8192 to 8192 px · positive moves down"),
        "/large_clip" => lang.text(
            "От верхнего левого угла окна, в px. Пример 0, 0, 1200, 700. Пустое поле — границы игры.",
            "Pixels from the upper-left corner of the window. Example 0, 0, 1200, 700. Blank uses game bounds.",
        ),
        _ => return None,
    })
}

fn input_text(data: &Value, path: &str) -> Option<String> {
    if let Some(key) = path.strip_prefix("hideout-min:") {
        return Some(
            data["atlas_revealer"]["hideout_rules"]["items"][key]["minimum"]
                .as_u64()
                .unwrap_or(1)
                .to_string(),
        );
    }
    data.pointer(path).map(field_text)
}

fn field_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(value) => value.clone(),
        value => value.to_string(),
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

const ICON_CATEGORIES: [(&str, &str); 13] = [
    ("Навигация", "Navigation"),
    ("Квесты и NPC", "Quests and NPCs"),
    ("Боссы", "Bosses"),
    ("Монстры", "Monsters"),
    ("Сундуки и ларцы", "Chests and Strongboxes"),
    ("Брич", "Breach"),
    ("Экспедиция", "Expedition"),
    ("Делириум", "Delirium"),
    ("Бездна", "Abyss"),
    ("Азмери", "Azmeri"),
    ("Ритуал", "Ritual"),
    ("Эссенции", "Essences"),
    ("Прочее", "Other"),
];

fn icon_category(key: &str) -> usize {
    match key {
        "waypoint" | "checkpoint" | "exit" | "stairs" | "landmark" => 0,
        "quest" | "npc" | "special_npc" => 1,
        "boss" | "boss_arena" | "pinnacle_inactive" => 2,
        "normal" | "magic" | "rare" | "unique" | "hidden_monster" | "friendly" => 3,
        "chest" | "magic_chest" | "rare_chest" | "strongbox" | "research_strongbox"
        | "armourer_strongbox" | "supplies_chest" => 4,
        key if key.starts_with("breach") => 5,
        key if key.starts_with("expedition_")
            || matches!(key, "runestone" | "runestone_encounter") =>
        {
            6
        }
        key if key.starts_with("delirium_") || key == "loathsome_mire" => 7,
        key if key.starts_with("abyss_") => 8,
        key if key.starts_with("azmeri_") => 9,
        "ritual" => 10,
        "essence" => 11,
        _ => 12,
    }
}

fn icon_visible(style: &Value) -> bool {
    style["show"] == true && style["size"].as_u64().is_some_and(|size| size != 0)
}

fn style_pointer(key: &str) -> String {
    format!("/styles/{}", key.replace('~', "~0").replace('/', "~1"))
}

fn set_icon_visibility(style: &mut Value, enabled: bool) -> bool {
    style["show"] = json!(enabled);
    let restore_size = enabled && style["size"] == 0;
    if restore_size {
        style["size"] = json!(Style::default().size);
    }
    restore_size
}

fn restore_icon_visibility(style: &mut Value, before: &Value, after: &Value) {
    for field in ["show", "size"] {
        if style[field] == after[field] {
            style[field] = before[field].clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ICON_CATEGORIES, Settings, icon_category, icon_visible, input_text, input_value,
        restore_icon_visibility, set_icon_visibility,
    };
    use serde_json::json;

    #[test]
    fn reward_minimum_input_reads_the_reloaded_profile_and_defaults_to_one() {
        let mut data = json!(Settings::default());
        let input = "hideout-min:divine orb";
        assert_eq!(input_text(&data, input).as_deref(), Some("1"));
        data["atlas_revealer"]["hideout_rules"]["items"]["divine orb"] =
            json!({ "enabled": true, "minimum": 5 });
        assert_eq!(input_text(&data, input).as_deref(), Some("5"));
        assert!(input_text(&data, "hideout-reward-search").is_none());
    }

    #[test]
    fn calibration_accepts_plain_clip_coordinates_and_keeps_the_other_offset() {
        assert_eq!(
            input_value("/large_clip", "0, 0, 1200, 700"),
            Some(json!([0, 0, 1200, 700]))
        );
        assert_eq!(
            input_value("/large_clip", "[0, 0, 1200, 700]"),
            Some(json!([0, 0, 1200, 700]))
        );
        assert_eq!(input_value("/large_clip", "10, 0, 5, 700"), None);
        assert_eq!(input_value("/large_clip", "0, 0, 1200"), None);

        let mut profile = json!(Settings::default());
        profile["large"]["offset"] = json!([3.25, -4.5]);
        *profile.pointer_mut("/large/offset/0").unwrap() =
            input_value("/large/offset/0", "-10.25").unwrap();
        assert_eq!(
            Settings::from_value(profile.clone()).unwrap().large.offset,
            [-10.25, -4.5]
        );
        profile["large"]["offset"][0] = json!(8193);
        assert!(Settings::from_value(profile).is_err());
    }
    #[test]
    fn enabling_a_hidden_icon_with_zero_size_makes_it_visible() {
        let mut style = json!({"show": false, "size": 0});
        assert!(!icon_visible(&style));
        assert!(set_icon_visibility(&mut style, true));
        assert!(icon_visible(&style));
        assert!(!set_icon_visibility(&mut style, false));
        assert!(!icon_visible(&style));
        assert_eq!(style["size"], 16);
    }

    #[test]
    fn undo_restores_zero_size_and_keeps_route_edits() {
        let before = json!({"show": false, "size": 0, "path": false});
        let mut after = before.clone();
        set_icon_visibility(&mut after, true);
        let mut current = after.clone();
        current["path"] = json!(true);
        restore_icon_visibility(&mut current, &before, &after);
        assert_eq!(current, json!({"show": false, "size": 0, "path": true}));
        assert!(!icon_visible(&current));
    }

    #[test]
    fn icon_groups_include_all_default_objects_and_their_mechanics() {
        let mut populated = [false; ICON_CATEGORIES.len()];
        for key in Settings::default().styles.keys() {
            populated[icon_category(key)] = true;
        }
        assert!(populated.into_iter().all(|populated| populated));
        for (key, name) in [
            ("breach_chest", "Брич"),
            ("expedition_cavern", "Экспедиция"),
            ("quest", "Квесты и NPC"),
            ("delirium_boss", "Делириум"),
        ] {
            assert_eq!(ICON_CATEGORIES[icon_category(key)].0, name);
        }
    }
}

impl View {
    fn change_icon_visibility(
        &mut self,
        keys: &[String],
        enabled: bool,
        bulk: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut styles = self.data["styles"].clone();
        let mut undo = Vec::new();
        for key in keys {
            let old = styles[key].clone();
            set_icon_visibility(&mut styles[key], enabled);
            if old != styles[key] {
                undo.push((key.clone(), old, styles[key].clone()));
            }
        }
        if self.apply_icon_visibility(styles, undo.iter().map(|(key, _, _)| key), window, cx) {
            self.visibility_undo = if bulk { undo } else { Vec::new() };
        }
    }

    fn apply_icon_visibility<'a>(
        &mut self,
        styles: Value,
        keys: impl Iterator<Item = &'a String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut candidate = self.data.clone();
        candidate["styles"] = styles;
        let mut settings =
            Settings::from_value(candidate).expect("visibility edits preserve valid styles");
        settings.remember_route_preset();
        if !self.commit_settings(settings, cx) {
            return false;
        }
        for key in keys {
            if let Some(input) = self.inputs.get(&format!("{}/size", style_pointer(key))) {
                let text = field_text(&self.data["styles"][key]["size"]);
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        true
    }

    fn undo_icon_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut styles = self.data["styles"].clone();
        let undo = std::mem::take(&mut self.visibility_undo);
        for (key, before, after) in &undo {
            restore_icon_visibility(&mut styles[key], before, after);
        }
        if !self.apply_icon_visibility(styles, undo.iter().map(|(key, _, _)| key), window, cx) {
            self.visibility_undo = undo;
        }
    }

    fn icons(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let search = self.input(
            if self.route_targets {
                "target-search"
            } else {
                "search"
            },
            window,
            cx,
        );
        let query = search.read(cx).value().trim().to_lowercase();
        let mut list = div()
            .id(SharedString::from(format!("poi-list-{query}")))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        let mut visible_keys: Vec<_> = self.data["styles"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|key| {
                query.is_empty() || icon_matches(key, &query) || {
                    let (ru, en) = ICON_CATEGORIES[icon_category(key)];
                    ru.to_lowercase().contains(&query) || en.to_lowercase().contains(&query)
                }
            })
            .cloned()
            .collect();
        visible_keys.sort_by_key(|key| icon_category(key));
        if visible_keys.is_empty() {
            list = list.child(
                div().p_2().text_sm().text_color(rgb(SECONDARY_INK)).child(
                    self.language()
                        .text("Объекты не найдены", "No objects found"),
                ),
            );
        }
        let mut previous_category = None;
        let selected_in_results = visible_keys.contains(&self.selected);
        for key in &visible_keys {
            let category = icon_category(&key);
            if previous_category != Some(category) {
                let (ru, en) = ICON_CATEGORIES[category];
                let title = lang.text(ru, en);
                previous_category = Some(category);
                let members: Vec<_> = visible_keys
                    .iter()
                    .filter(|key| icon_category(key) == category)
                    .cloned()
                    .collect();
                let visible_count = members
                    .iter()
                    .filter(|key| icon_visible(&self.data["styles"][*key]))
                    .count();
                let all_visible = visible_count == members.len();
                let scope = if query.is_empty() {
                    lang.text("группу", "group")
                } else {
                    lang.text("результаты", "results")
                };
                let action = if all_visible {
                    lang.text("Скрыть", "Hide")
                } else {
                    lang.text("Показать", "Show")
                };
                list = list.child(
                    div()
                        .pl_2()
                        .pt_2()
                        .pb_1()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .justify_between()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(HEADING_INK))
                        .child(if self.route_targets {
                            title.to_owned()
                        } else {
                            format!("{title} · {visible_count}/{}", members.len())
                        })
                        .when(!self.route_targets, |heading| {
                            heading.child(
                                Button::new(("category-visible", category))
                                    .small()
                                    .outline()
                                    .label(format!("{action} {scope}"))
                                    .accessibility_label(format!("{action} {scope} · {title}"))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.change_icon_visibility(
                                            &members,
                                            !all_visible,
                                            true,
                                            window,
                                            cx,
                                        )
                                    })),
                            )
                        }),
                );
            }
            let visible = icon_visible(&self.data["styles"][key]);
            let active = self.selected == *key;
            let route_enabled = self.data["styles"][key]["path"] == true;
            let sprite = serde_json::from_value(self.data["styles"][key]["cell"].clone())
                .ok()
                .and_then(|cell| self.sprite(cell));
            let picker_key = key.clone();
            let row_key = key.clone();
            let mut button = Button::new(SharedString::from(format!("sprite-{key}")))
                .ghost()
                .accessibility_label(format!(
                    "{} · {}",
                    if self.route_targets {
                        lang.text("Выбрать объект", "Select object")
                    } else {
                        lang.text("Изменить иконку", "Change icon")
                    },
                    icon_name(key, lang)
                ));
            button = if let Some(sprite) = sprite {
                button.child(img(sprite).size(px(23.)))
            } else {
                button.icon(IconName::Star)
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .bg(rgb(if active { RAISED } else { PANEL }))
                    .child(button.on_click(cx.listener(move |view, _, window, cx| {
                        view.selected = picker_key.clone();
                        if view.route_targets {
                            cx.notify();
                        } else {
                            view.open_picker(window, cx);
                        }
                    })))
                    .child(
                        Button::new(SharedString::from(format!("object-{key}")))
                            .ghost()
                            .label(icon_name(key, lang))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.selected = row_key.clone();
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .when(self.route_targets, |row| {
                        row.child(
                            Switch::new(SharedString::from(format!("route-{key}")))
                                .tooltip(lang.text("Разрешить маршрут", "Allow route"))
                                .accessibility_label(format!(
                                    "{} · {}",
                                    lang.text("Цель маршрута", "Route target"),
                                    icon_name(key, lang)
                                ))
                                .checked(route_enabled)
                                .on_change(cx.listener({
                                    let path = format!("{}/path", style_pointer(key));
                                    move |view, checked: &bool, _, cx| {
                                        view.edit(&path, json!(checked), cx)
                                    }
                                })),
                        )
                    })
                    .when(!self.route_targets, |row| {
                        row.child(
                            Switch::new(SharedString::from(format!("visible-{key}")))
                                .tooltip(lang.text("Видимость иконки", "Icon visibility"))
                                .accessibility_label(format!(
                                    "{} · {}",
                                    lang.text("Видимость иконки", "Icon visibility"),
                                    icon_name(key, lang)
                                ))
                                .checked(visible)
                                .on_change(cx.listener({
                                    let key = key.clone();
                                    move |view, checked: &bool, window, cx| {
                                        view.change_icon_visibility(
                                            std::slice::from_ref(&key),
                                            *checked,
                                            false,
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                        )
                    }),
            );
        }
        let prefix = style_pointer(&self.selected);
        let size = if self.data["uniform_icons"] == true {
            div()
                .text_sm()
                .text_color(rgb(SECONDARY_INK))
                .child(format!(
                    "{} · {}",
                    lang.text("Общий размер", "Shared size"),
                    field_text(&self.data["uniform_icon_size"])
                ))
                .child(div().child(lang.text(
                    "Меняется над списком объектов.",
                    "Adjust it above the object list.",
                )))
                .into_any_element()
        } else {
            self.field(
                &format!("{prefix}/size"),
                self.language().text("Размер", "Size"),
                window,
                cx,
            )
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap_3()
            .when(self.route_targets, |column| {
                column.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            Button::new("back-to-routes")
                                .outline()
                                .label(lang.text("Назад к маршрутам", "Back to routes"))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.route_targets = false;
                                    view.page = 3;
                                    cx.notify();
                                })),
                        )
                        .child(div().text_sm().child(lang.text(
                            "Путь строится к видимым объектам выбранных типов.",
                            "Routes use visible objects of enabled types.",
                        ))),
                )
            })
            .when(!self.route_targets, |column| {
                column.child(self.uniform_size(window, cx))
            })
            .when(
                !self.route_targets && !self.visibility_undo.is_empty(),
                |column| {
                    column.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(format!(
                                "{} {}",
                                lang.text("Изменено объектов:", "Objects changed:"),
                                self.visibility_undo.len()
                            ))
                            .child(
                                Button::new("undo-visibility")
                                    .small()
                                    .outline()
                                    .label(lang.text("Отменить", "Undo"))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.undo_icon_visibility(window, cx)
                                    })),
                            ),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .gap_3()
                    .child(
                        panel(if self.route_targets {
                            lang.text("Типы целей", "Target types")
                        } else {
                            lang.text("Объекты", "Objects")
                        })
                        .flex_1()
                        .min_w(px(0.))
                            .child(Input::new(&search).aria_label(lang.text("Поиск объектов", "Search objects")))
                            .child(div().text_sm().text_color(rgb(SECONDARY_INK)).text_right().child(
                                if self.route_targets { lang.text("Разрешить маршрут", "Allow route") }
                                else { lang.text("Видимость иконки", "Icon visibility") },
                            ))
                        .child(list),
                    )
                    .child(
                        panel(icon_name(&self.selected,lang))
                            .w(px(265.))
                            .self_start()
                            .when(!selected_in_results, |panel| {
                                panel.child(div().text_sm().child(lang.text(
                                    "Выберите объект из результатов.",
                                    "Select an object from the results.",
                                )))
                            })
                            .when(selected_in_results, |panel| {
                                panel
                                    .child(self.field(
                                        &format!("{prefix}/path"),
                                        lang.text("Разрешить маршрут", "Allow route"),
                                        window,
                                        cx,
                                    ))
                                    .when(self.route_targets && !icon_visible(&self.data["styles"][&self.selected]), |panel| {
                                        panel.child(div().text_sm().text_color(rgb(SECONDARY_INK)).child(lang.text(
                                            "Включите видимость объекта во вкладке «Иконки», чтобы строить к нему путь.",
                                            "Enable this object's visibility in Icons to route to it.",
                                        )))
                                    })
                                    .when(!self.route_targets, |panel| {
                                        panel.child(size).child(
                                            Button::new("change-sprite")
                                                .outline()
                                                .track_focus(self.picker_opener.get_or_insert_with(|| cx.focus_handle()))
                                                .label(lang.text("Изменить иконку", "Change icon"))
                                                .on_click(cx.listener(|view, _, window, cx| {
                                                    view.open_picker(window, cx)
                                                })),
                                        )
                                    })
                            }),
                    ),
            )
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(atlas) = &self.atlas {
            let cell = serde_json::from_value::<[u8; 2]>(
                self.data["styles"][&self.selected]["cell"].clone(),
            )
            .ok();
            self.picker = Some(
                atlas
                    .cells()
                    .position(|candidate| Some(candidate) == cell)
                    .unwrap_or_default()
                    / 98,
            );
            self.picker_focus
                .get_or_insert_with(|| cx.focus_handle())
                .focus(window, cx);
        } else {
            self.error = Some(
                self.language()
                    .text(
                        "Файл PNG-атласа недоступен",
                        "The PNG atlas file is unavailable",
                    )
                    .into(),
            );
        }
        cx.notify();
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        if let Some(focus) = &self.picker_opener {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn picker(&mut self, page: usize, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.language();
        let close_focus = self.picker_focus.clone().unwrap();
        let cells: Vec<_> = self.atlas.as_ref().unwrap().cells().collect();
        let pages = (cells.len()).div_ceil(98);
        let first = page * 98;
        let selected =
            serde_json::from_value::<[u8; 2]>(self.data["styles"][&self.selected]["cell"].clone())
                .ok();
        let grid = div().flex().flex_wrap().gap_1().max_w(px(630.)).children(
            (first..(first + 98).min(cells.len())).filter_map(|index| {
                let cell = cells[index];
                let current = selected == Some(cell);
                let label = if current {
                    lang.text("Текущий спрайт", "Current sprite")
                } else {
                    lang.text("Спрайт", "Sprite")
                };
                Some(
                    Button::new(("atlas-cell", index))
                        .outline()
                        .selected(current)
                        .accessibility_label(format!(
                            "{label} {} · {}",
                            cell[0] as usize + 1,
                            cell[1] as usize + 1
                        ))
                        .size(px(41.))
                        .child(img(self.sprite(cell)?).size(px(32.)))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.edit(
                                &format!("{}/cell", style_pointer(&view.selected)),
                                json!(cell),
                                cx,
                            );
                            view.close_picker(window, cx);
                        })),
                )
            }),
        );
        panel(format!(
            "{} · {}",
            self.language().text("Атлас", "Atlas"),
            icon_name(&self.selected, lang)
        ))
        .id("sprite-picker")
        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                view.close_picker(window, cx);
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("previous")
                        .disabled(page == 0)
                        .label(self.language().text("Назад", "Previous"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.picker = Some(page.saturating_sub(1));
                            cx.notify();
                        })),
                )
                .child(format!("{} / {pages}", page + 1))
                .child(
                    Button::new("next")
                        .disabled(page + 1 >= pages)
                        .label(self.language().text("Далее", "Next"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.picker = Some((page + 1).min(pages - 1));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cancel")
                        .ghost()
                        .track_focus(&close_focus)
                        .label(self.language().text("Закрыть", "Close"))
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.close_picker(window, cx);
                        })),
                ),
        )
        .child(grid)
        .into_any_element()
    }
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
        let auto_connect = self.data["auto_connect"] == true;
        let active_section = if self.route_targets { 3 } else { self.page };
        let page_title = if self.route_targets {
            lang.text("Цели маршрута", "Route targets")
        } else {
            lang.text(PAGES[self.page].0, PAGES[self.page].1)
        };
        let (status, indicator) = match status {
            ConnectionStatus::Connected => (lang.text("Подключено", "Connected"), ACCENT),
            ConnectionStatus::Connecting => (lang.text("Подключение…", "Connecting…"), ACCENT),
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
        let atlas_menu = menu(4..PAGES.len());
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
                    .when(radar_hidden || (radar_in_hub && self.data["hide_hubs"] == true), |card| {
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
                                                    let enabled = view.data["auto_connect"] != true;
                                                    view.edit("/auto_connect", json!(enabled), cx);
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
                                                                view.edit(
                                                                    "/language",
                                                                    json!(language),
                                                                    cx,
                                                                );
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
                                            "/show_routes",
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
                                    .when(self.error.is_none(), |footer| footer.text_xs())
                                    .text_color(rgb(if self.error.is_some() {
                                        ERROR_INK
                                    } else {
                                        SECONDARY_INK
                                    }))
                                    .child(self.error.as_deref().unwrap_or(&profile).to_owned()),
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
    ("Убежища игроков", "Player Hideouts", IconName::Map),
];

pub type Fields = &'static [(&'static str, &'static str, &'static str)];
pub const VISIBILITY: Fields = &[
    (
        "/hide_hubs",
        "Скрывать в городах и убежищах",
        "Hide in towns and hideouts",
    ),
    (
        "/hide_sleeping",
        "Скрывать вне сетевой области",
        "Hide objects outside network range",
    ),
    (
        "/auto_coop",
        "Автоцентрирование в кооперативе",
        "Auto-center in co-op",
    ),
    ("/contour", "Показывать контур зоны", "Show area outline"),
];
pub const LARGE: Fields = &[
    ("/large/scale", "Масштаб карты", "Map scale"),
    ("/large/offset/0", "Смещение X", "X offset"),
    ("/large/offset/1", "Смещение Y", "Y offset"),
    ("/large/icon_scale", "Масштаб иконок", "Icon scale"),
];
pub const MINI: Fields = &[
    ("/mini/scale", "Масштаб карты", "Map scale"),
    ("/mini/offset/0", "Смещение X", "X offset"),
    ("/mini/offset/1", "Смещение Y", "Y offset"),
    ("/mini/icon_scale", "Масштаб иконок", "Icon scale"),
];
pub const CLIP: Fields = &[
    (
        "/large_clip",
        "Слева, сверху, справа, снизу",
        "Left, top, right, bottom",
    ),
    ("/contour_in_clip", "Обрезать контур", "Clip the outline"),
    (
        "/poi_in_clip",
        "Обрезать POI и пути",
        "Clip POIs and routes",
    ),
];
const ROUTE_MODES: Fields = &[
    (
        "/routes/selected",
        "Путь к автоматически выбранной цели",
        "Route to the automatically selected target",
    ),
    (
        "/routes/multiple",
        "Пути к нескольким целям",
        "Routes to multiple targets",
    ),
];
pub const ROUTE_LOOK: Fields = &[
    ("/routes/smooth", "Сглаживать путь", "Smooth routes"),
    ("/routes/thickness", "Толщина", "Line width"),
    (
        "/routes/hide_reached",
        "Скрывать достигнутые цели",
        "Hide reached targets",
    ),
];
