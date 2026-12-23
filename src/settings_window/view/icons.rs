use super::*;

impl View {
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

fn icon_visible(style: &Style) -> bool {
    style.show && style.size != 0
}

fn set_icon_visibility(style: &mut Style, enabled: bool) -> bool {
    style.show = enabled;
    let restore_size = enabled && style.size == 0;
    if restore_size {
        style.size = Style::default().size;
    }
    restore_size
}

fn restore_icon_visibility(style: &mut Style, before: &Style, after: &Style) {
    if style.show == after.show {
        style.show = before.show;
    }
    if style.size == after.size {
        style.size = before.size;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ICON_CATEGORIES, Settings, Style, icon_category, icon_visible, restore_icon_visibility,
        set_icon_visibility,
    };

    #[test]
    fn enabling_a_hidden_icon_with_zero_size_makes_it_visible() {
        let mut style = Style {
            show: false,
            size: 0,
            ..Default::default()
        };
        assert!(!icon_visible(&style));
        assert!(set_icon_visibility(&mut style, true));
        assert!(icon_visible(&style));
        assert!(!set_icon_visibility(&mut style, false));
        assert!(!icon_visible(&style));
        assert_eq!(style.size, 16);
    }

    #[test]
    fn undo_restores_zero_size_and_keeps_route_edits() {
        let before = Style {
            show: false,
            size: 0,
            path: false,
            ..Default::default()
        };
        let mut after = before;
        set_icon_visibility(&mut after, true);
        let mut current = after;
        current.path = true;
        restore_icon_visibility(&mut current, &before, &after);
        assert_eq!(
            current,
            Style {
                path: true,
                ..before
            }
        );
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
        let mut settings = self.current_settings();
        let mut undo = Vec::new();
        for key in keys {
            let Some(style) = settings.styles.get_mut(key) else {
                continue;
            };
            let old = *style;
            set_icon_visibility(style, enabled);
            if old != *style {
                undo.push((key.clone(), old, *style));
            }
        }
        if self.apply_icon_visibility(settings, undo.iter().map(|(key, _, _)| key), window, cx) {
            self.visibility_undo = if bulk { undo } else { Vec::new() };
        }
    }

    fn apply_icon_visibility<'a>(
        &mut self,
        settings: Settings,
        keys: impl Iterator<Item = &'a String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.commit_settings(settings, cx) {
            return false;
        }
        for key in keys {
            if let Some(input) = self.inputs.get(&TextField::IconSize(key.clone())) {
                let text = self.settings.style(key).size.to_string();
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        true
    }

    fn undo_icon_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = self.current_settings();
        let undo = std::mem::take(&mut self.visibility_undo);
        for (key, before, after) in &undo {
            if let Some(style) = settings.styles.get_mut(key) {
                restore_icon_visibility(style, before, after);
            }
        }
        if !self.apply_icon_visibility(settings, undo.iter().map(|(key, _, _)| key), window, cx) {
            self.visibility_undo = undo;
        }
    }

    pub(super) fn icons(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let search = self.input(
            if self.route_targets {
                TextField::TargetSearch
            } else {
                TextField::IconSearch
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
        let mut visible_keys: Vec<_> = self
            .settings
            .styles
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
                    .filter(|key| icon_visible(&self.settings.styles[*key]))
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
            let visible = icon_visible(&self.settings.styles[key]);
            let active = self.selected == *key;
            let route_enabled = self.settings.styles[key].path;
            let sprite = self.settings.styles[key]
                .cell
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
                                    let flag = Flag::RouteTarget(key.clone());
                                    move |view, checked: &bool, _, cx| {
                                        view.toggle(&flag, *checked, cx)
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
        let size = if self.settings.uniform_icons {
            div()
                .text_sm()
                .text_color(rgb(SECONDARY_INK))
                .child(format!(
                    "{} · {}",
                    lang.text("Общий размер", "Shared size"),
                    self.settings.uniform_icon_size
                ))
                .child(div().child(lang.text(
                    "Меняется над списком объектов.",
                    "Adjust it above the object list.",
                )))
                .into_any_element()
        } else {
            self.field(
                Field::Text(TextField::IconSize(self.selected.clone())),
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
                                        Field::Toggle(Flag::RouteTarget(self.selected.clone())),
                                        lang.text("Разрешить маршрут", "Allow route"),
                                        window,
                                        cx,
                                    ))
                                    .when(self.route_targets && !icon_visible(&self.settings.styles[&self.selected]), |panel| {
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

    pub(super) fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(atlas) = &self.atlas {
            let cell = self.settings.style(&self.selected).cell;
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

    pub(super) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        if let Some(focus) = &self.picker_opener {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn picker(&mut self, page: usize, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.language();
        let close_focus = self.picker_focus.clone().unwrap();
        let cells: Vec<_> = self.atlas.as_ref().unwrap().cells().collect();
        let pages = (cells.len()).div_ceil(98);
        let first = page * 98;
        let selected = self.settings.style(&self.selected).cell;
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
                            let key = view.selected.clone();
                            view.edit(cx, |s| {
                                if let Some(style) = s.styles.get_mut(&key) {
                                    style.cell = Some(cell);
                                }
                            });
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
