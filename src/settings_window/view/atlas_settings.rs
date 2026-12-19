use super::*;
use crate::atlas_revealer::settings::{
    AtlasSettings, BIOME_NAMES, FILTER_BIOMES, Group, GroupKind, city_biomes,
};

const ROOT: &str = "/atlas_revealer";
const SEARCH: &str = "/atlas_revealer/search";
const NEW_GROUP: &str = "atlas-new-group";

const ATLAS_DISPLAY: Fields = &[
    (
        "/atlas_revealer/enabled",
        "Показывать Atlas Revealer",
        "Show Atlas Revealer",
    ),
    (
        "/atlas_revealer/hide_completed",
        "Скрывать завершённые карты",
        "Hide completed maps",
    ),
    (
        "/atlas_revealer/hide_locked",
        "Скрывать недоступные карты",
        "Hide inaccessible maps",
    ),
    (
        "/atlas_revealer/show_badges",
        "Показывать бейджи карт",
        "Show map badges",
    ),
    (
        "/atlas_revealer/show_content",
        "Показывать содержимое",
        "Show content",
    ),
    (
        "/atlas_revealer/show_icons",
        "Показывать иконки содержимого",
        "Show content icons",
    ),
    ("/atlas_revealer/icon_size", "Размер иконок", "Icon size"),
    (
        "/atlas_revealer/show_counts",
        "Счётчики связей и бейджей",
        "Link and badge counts",
    ),
    ("/atlas_revealer/show_index", "Индекс узла", "Node index"),
    (
        "/atlas_revealer/debug_content",
        "Коды содержимого",
        "Raw content codes",
    ),
];

const ATLAS_LAYOUT: Fields = &[
    (
        "/atlas_revealer/text",
        "Цвет текста (RGBA)",
        "Text color (RGBA)",
    ),
    (
        "/atlas_revealer/background",
        "Фон подписи (RGBA)",
        "Label background (RGBA)",
    ),
    (
        "/atlas_revealer/base_size/0",
        "Опорная ширина",
        "Reference width",
    ),
    (
        "/atlas_revealer/base_size/1",
        "Опорная высота",
        "Reference height",
    ),
    (
        "/atlas_revealer/scale",
        "Множитель масштаба",
        "Scale multiplier",
    ),
    (
        "/atlas_revealer/nudge/0",
        "Смещение подписи по X",
        "Label X offset",
    ),
    (
        "/atlas_revealer/nudge/1",
        "Смещение подписи по Y",
        "Label Y offset",
    ),
];

const ATLAS_GRAPH: Fields = &[
    (
        "/atlas_revealer/show_graph",
        "Показывать связи Атласа",
        "Show Atlas graph",
    ),
    (
        "/atlas_revealer/graph_color",
        "Цвет связей (RGBA)",
        "Link color (RGBA)",
    ),
    (
        "/atlas_revealer/graph_offset/0",
        "Смещение графа по X",
        "Graph X offset",
    ),
    (
        "/atlas_revealer/graph_offset/1",
        "Смещение графа по Y",
        "Graph Y offset",
    ),
    (
        "/atlas_revealer/path_thickness",
        "Толщина маршрута",
        "Path thickness",
    ),
];

const ATLAS_SHIPS: Fields = &[
    (
        "/atlas_revealer/show_leylines",
        "Подсвечивать связи корабля под курсором",
        "Highlight hovered ship leylines",
    ),
    (
        "/atlas_revealer/leyline_color",
        "Цвет линий (RGBA)",
        "Leyline color (RGBA)",
    ),
    (
        "/atlas_revealer/leyline_thickness",
        "Толщина линий",
        "Leyline thickness",
    ),
    (
        "/atlas_revealer/show_fog_ships",
        "Показывать корабли в тумане",
        "Show ships in fog",
    ),
    (
        "/atlas_revealer/ship_size",
        "Размер маркера корабля",
        "Ship marker size",
    ),
];

pub(super) const RITUAL: Fields = &[
    (
        "/atlas_revealer/predict_ritual",
        "Предпросмотр модификаторов",
        "Predict Ritual modifiers",
    ),
    (
        "/atlas_revealer/ritual_planner",
        "Планировщик Head of the King",
        "Head of the King planner",
    ),
    (
        "/atlas_revealer/ritual_font_scale",
        "Масштаб шрифта планировщика",
        "Planner text scale",
    ),
];

fn heading(lang: Language, ru: &'static str, en: &'static str) -> Div {
    div()
        .text_sm()
        .mt_2()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(HEADING_INK))
        .child(lang.text(ru, en))
}

impl View {
    pub(super) fn atlas_control(
        &mut self,
        path: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let value = self.data.pointer(path)?;
        let title: SharedString = label.to_owned().into();
        if let Ok(color) = serde_json::from_value::<[u8; 4]>(value.clone()) {
            let picker = self.atlas_colors.entry(path.to_owned()).or_insert_with(|| {
                let picker = cx.new(|cx| {
                    ColorPickerState::new(window, cx).default_value(rgba(u32::from_be_bytes(color)))
                });
                let path = path.to_owned();
                cx.subscribe_in(
                    &picker,
                    window,
                    move |view, _, event: &ColorPickerEvent, _, cx| {
                        if let ColorPickerEvent::Change(Some(color)) = *event {
                            let value = Rgba::from(color);
                            let color = [value.r, value.g, value.b, value.a]
                                .map(|channel| (channel.clamp(0., 1.) * 255.0).round() as u8);
                            view.edit(&path, json!(color), cx);
                        }
                    },
                )
                .detach();
                picker
            });
            return Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .py_1()
                    .child(title.clone())
                    .child(ColorPicker::new(picker).accessibility_label(title))
                    .into_any_element(),
            );
        }
        let (low, high, step) = match path.split('/').next_back()? {
            "max_hops" => (1., 200., 1.),
            "icon_size" => (16., 64., 1.),
            "ship_size" => (16., 96., 1.),
            "path_thickness" => (1., 8., 0.1),
            "border_thickness" => (1., 6., 0.1),
            "leyline_thickness" => (1., 12., 0.1),
            "scale" | "ritual_font_scale" => (0.5, 3., 0.01),
            _ if path.contains("/nudge/") => (-60., 60., 0.5),
            _ if path.contains("/graph_offset/") => (-200., 200., 1.),
            _ => return None,
        };
        let value = value.as_f64()? as f32;
        let slider = self
            .atlas_sliders
            .entry(path.to_owned())
            .or_insert_with(|| {
                let slider = cx.new(|_| {
                    SliderState::new()
                        .min(low)
                        .max(high)
                        .step(step)
                        .default_value(value)
                });
                let integer = path.ends_with("/max_hops");
                let path = path.to_owned();
                cx.subscribe_in(
                    &slider,
                    window,
                    move |view, _, event: &SliderEvent, _, cx| {
                        if let SliderEvent::Change(value) = event {
                            let value = value.start().clamp(low, high);
                            let encoded = if integer {
                                json!(value.round() as u16)
                            } else {
                                json!(value)
                            };
                            view.edit(&path, encoded, cx);
                        }
                    },
                )
                .detach();
                slider
            });
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .py_1()
                .child(title.clone())
                .child(
                    div()
                        .w(px(200.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .child(Slider::new(slider).accessibility_label(title)),
                        )
                        .child(
                            div().w(px(46.)).text_right().child(
                                format!("{value:.2}")
                                    .trim_end_matches('0')
                                    .trim_end_matches('.')
                                    .to_owned(),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn atlas_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        match self.page {
            5 => self.atlas_categories(window, cx),
            6 => self.atlas_ritual(window, cx),
            7 => self.player_hideouts(window, cx),
            _ => {
                let mut filter = panel(lang.text("Фильтр по биомам","Biome filter"))
                  .child(div().flex().gap_2()
                    .child(Button::new("cities-only").outline().label(lang.text("Сити · 4 таблички","Cities · 4 tablets"))
                      .on_click(cx.listener(|view,_,window,cx|{
                          view.edit("/atlas_revealer/biome_filter",json!(city_biomes()),cx);
                          view.edit(SEARCH,json!(""),cx);
                          if let Some(input)=view.inputs.get(SEARCH){input.update(cx,|input,cx|input.set_value("",window,cx));}
                      })))
                    .child(Button::new("all-biomes").outline().label(lang.text("Все биомы","All biomes"))
                      .on_click(cx.listener(|view,_,_,cx|view.edit("/atlas_revealer/biome_filter",json!(vec![false; FILTER_BIOMES.len()]),cx)))))
                  .child(div().text_sm().child(lang.text("Сити выбирает города эзомитов, фаридунов и ваал и очищает поиск. Без отметок видны все биомы.","Cities selects Ezomyte, Faridun and Vaal and clears search. Select none to show all biomes.")));
                for (i, pair) in FILTER_BIOMES.chunks(2).enumerate() {
                    let mut row = div().flex().gap_2();
                    for (j, &(ru, en)) in pair.iter().enumerate() {
                        row = row.child(div().flex_1().child(self.field(
                            &format!("{ROOT}/biome_filter/{}", 2 * i + j),
                            lang.text(ru, en),
                            window,
                            cx,
                        )));
                    }
                    filter = filter.child(row);
                }
                let mut biomes = self.card(
                    lang.text("Рамки биомов", "Biome borders"),
                    &[
                        (
                            "/atlas_revealer/show_border",
                            "Показывать рамки",
                            "Show borders",
                        ),
                        (
                            "/atlas_revealer/border_thickness",
                            "Толщина рамки",
                            "Border thickness",
                        ),
                    ],
                    window,
                    cx,
                );
                if self.data["atlas_revealer"]["show_border"] == true {
                    for (index, (ru, en)) in BIOME_NAMES.iter().copied().enumerate() {
                        let label = lang.text(ru, en);
                        biomes = biomes.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(self.field(
                                    &format!("{ROOT}/biomes/{index}/show"),
                                    label,
                                    window,
                                    cx,
                                ))
                                .child(self.field(
                                    &format!("{ROOT}/biomes/{index}/color"),
                                    "RGBA",
                                    window,
                                    cx,
                                )),
                        );
                    }
                }
                let display = self.card(lang.text("Карта", "Map"), ATLAS_DISPLAY, window, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(display)
                    .child(filter)
                    .child(self.card(
                        lang.text("Связи и маршруты", "Graph and routes"),
                        ATLAS_GRAPH,
                        window,
                        cx,
                    ))
                    .child(self.card("Uncharted Waters", ATLAS_SHIPS, window, cx))
                    .child(self.card(lang.text("Компоновка", "Layout"), ATLAS_LAYOUT, window, cx))
                    .child(biomes)
            }
        }
    }

    fn atlas_category_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let search_hint = lang.text(
            "Поиск по картам и содержимому через запятую",
            "Search maps and content, comma separated",
        );
        let input = self.input(SEARCH, window, cx);
        panel(lang.text("Поиск и фильтрация", "Search and filter"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&input).aria_label(search_hint)),
                    )
                    .child(
                        Button::new("atlas-clear-search")
                            .outline()
                            .label(lang.text("Очистить поиск", "Clear search"))
                            .disabled(self.data.pointer(SEARCH).and_then(Value::as_str) == Some(""))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.edit(SEARCH, json!(""), cx);
                                if let Some(input) = view.inputs.get(SEARCH) {
                                    input.update(cx, |input, cx| input.set_value("", window, cx));
                                }
                            })),
                    ),
            )
            .child(self.field(
                "/atlas_revealer/only_selected_categories",
                lang.text(
                    "Отображать только выбранные категории",
                    "Show only selected categories",
                ),
                window,
                cx,
            ))
            .child(self.field(
                "/atlas_revealer/hide_intermediate_maps",
                lang.text("Скрывать промежуточные карты", "Hide intermediate maps"),
                window,
                cx,
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(SECONDARY_INK))
                    .child(lang.text(
                        "Выбирайте категории переключателями «Маршрут».",
                        "Use the Route switches to select categories.",
                    )),
            )
    }

    fn update_atlas_groups(
        &mut self,
        groups: Vec<Group>,
        selected: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.inputs
            .retain(|path, _| !path.starts_with("/atlas_revealer/groups/"));
        self.atlas_colors
            .retain(|path, _| !path.starts_with("/atlas_revealer/groups/"));
        self.atlas_sliders
            .retain(|path, _| !path.starts_with("/atlas_revealer/groups/"));
        self.edit("/atlas_revealer/groups", json!(groups), cx);
        self.atlas_group = selected;
    }

    fn atlas_categories(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let settings = self.current_settings().atlas_revealer;
        let mut card = panel(lang.text("Приоритет категорий", "Category priority"));
        if self.adding_atlas_group {
            let name = self.input(NEW_GROUP, window, cx);
            let empty = name.read(cx).value().trim().is_empty();
            card = card.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(
                        Input::new(&name).aria_label(lang.text("Новая категория", "New category")),
                    ))
                    .child(
                        Button::new("create-atlas-category")
                            .outline()
                            .label(lang.text("Создать", "Create"))
                            .disabled(empty)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let value = name.read(cx).value().trim().to_owned();
                                if value.is_empty() {
                                    return;
                                }
                                let mut settings = view.current_settings().atlas_revealer;
                                settings.groups.push(settings.custom_group(value));
                                let index = settings.groups.len() - 1;
                                view.update_atlas_groups(settings.groups, Some(index), cx);
                                name.update(cx, |input, cx| input.set_value("", window, cx));
                                view.adding_atlas_group = false;
                                view.atlas_category_scroll.scroll_to_bottom();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cancel-atlas-category")
                            .outline()
                            .label(lang.text("Отмена", "Cancel"))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.adding_atlas_group = false;
                                if let Some(input) = view.inputs.get(NEW_GROUP) {
                                    input.update(cx, |input, cx| input.set_value("", window, cx));
                                }
                                cx.notify();
                            })),
                    ),
            );
        } else {
            card = card.child(
                div().child(
                    Button::new("add-atlas-category")
                        .outline()
                        .label(lang.text("Добавить категорию", "Add category"))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.adding_atlas_group = true;
                            cx.notify();
                        })),
                ),
            );
        }
        for (index, group) in settings.groups.iter().enumerate() {
            let selected = self.atlas_group == Some(index);
            let path = format!("{ROOT}/groups/{index}");
            let mut section = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(rgb(HAIRLINE))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .px_2()
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(CONTROL_EDGE))
                                .bg(rgba(u32::from_be_bytes(group.background)))
                                .text_color(rgba(u32::from_be_bytes(group.text)))
                                .child("Aa"),
                        )
                        .child(
                            Button::new(("atlas-category", index))
                                .outline()
                                .selected(selected)
                                .icon(if selected {
                                    IconName::ChevronUp
                                } else {
                                    IconName::ChevronDown
                                })
                                .label(group_title(group, lang))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.atlas_group = (!selected).then_some(index);
                                    cx.notify();
                                })),
                        )
                        .child(self.field(
                            &format!("{path}/route"),
                            lang.text("Маршрут", "Route"),
                            window,
                            cx,
                        )),
                );
            if selected {
                section =
                    section.child(self.atlas_group_details(&settings, index, &path, window, cx));
            }
            card = card.child(section);
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.atlas_category_search(window, cx))
            .child(card)
    }

    fn player_hideouts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use crate::atlas_revealer::{
            journal::{DiscoveryAction, RouteStatus},
            rewards::{canonical_name, catalogue_names},
        };
        use gpui_kit::component::popover::Popover;

        let lang = self.language();
        let settings = self.current_settings().atlas_revealer;
        let filter = &settings.hideout_rules;
        let journal = self.editor.hideout_view();
        let search = self.input("hideout-reward-search", window, cx);
        let term = canonical_name(search.read(cx).value().as_str());
        let mut catalogue: BTreeMap<_, _> = catalogue_names()
            .map(|name| (canonical_name(name), name))
            .collect();
        for (entry, _) in &journal.discoveries {
            catalogue.insert(filter.key(&entry.reward), &entry.reward.name);
        }
        let mut options: Vec<_> = catalogue
            .into_iter()
            .filter(|(key, name)| key.contains(&term) || name.to_lowercase().contains(&term))
            .map(|(key, name)| {
                let rule = filter.rule(&key);
                (key, name, rule)
            })
            .collect();
        options.sort_by(|a, b| (!a.2.enabled, &a.0).cmp(&(!b.2.enabled, &b.0)));
        let mut list = div()
            .id("hideout-filter-options")
            .w(px(480.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        let show_more = options.len() > self.hideout_filter_limit;
        for (key, name, rule) in options.into_iter().take(self.hideout_filter_limit) {
            let minimum = self.input(&format!("hideout-min:{key}"), window, cx);
            list =
                list.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .child(
                            Switch::new(SharedString::from(format!("hideout-item:{key}")))
                                .label(name.to_owned())
                                .checked(rule.enabled)
                                .on_change(cx.listener(move |view, enabled: &bool, _, cx| {
                                    let mut rules =
                                        view.current_settings().atlas_revealer.hideout_rules;
                                    let mut rule = rules.rule(&key);
                                    rule.enabled = *enabled;
                                    rules.items.insert(key.clone(), rule);
                                    view.edit("/atlas_revealer/hideout_rules", json!(rules), cx);
                                })),
                        )
                        .child(div().w(px(76.)).child(
                            Input::new(&minimum).aria_label(lang.text("Минимум", "Minimum")),
                        )),
                );
        }
        if show_more {
            list = list.child(
                Button::new("hideout-filter-more")
                    .ghost()
                    .label(lang.text("Показать ещё", "Show more"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.hideout_filter_limit += 64;
                        cx.notify();
                    })),
            );
        }

        let mut card = panel("Player Hideouts")
            .child(self.field(
                "/atlas_revealer/show_hideout_rewards",
                lang.text("Показывать награды на Атласе", "Show rewards on the Atlas"),
                window,
                cx,
            ))
            .child(
                Popover::new("hideout-reward-filter")
                    .trigger(
                        Button::new("hideout-reward-filter-trigger")
                            .outline()
                            .dropdown_caret(true)
                            .label(lang.text("Фильтр наград", "Reward filter")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(Input::new(&search).aria_label(
                                lang.text("Поиск по названию награды", "Search reward names"),
                            ))
                            .child(heading(
                                lang,
                                "Предмет и минимальное количество",
                                "Item and minimum quantity",
                            ))
                            .child(list),
                    ),
            );
        if let Some(error) = &journal.error {
            card = card.child(div().text_color(rgb(ERROR_INK)).child(error.clone()));
        }

        if !journal.pending_saved.is_empty() {
            card = card
                .child(heading(
                    lang,
                    "Сохранённые цели · поиск Атласа",
                    "Saved targets · waiting for an Atlas match",
                ))
                .children(journal.pending_saved.iter().map(|(entry, pinned)| {
                    let [x, y] = entry.grid;
                    let mark = if *pinned {
                        lang.text(" · Маршрут", " · Route pinned")
                    } else {
                        ""
                    };
                    div().text_color(rgb(SECONDARY_INK)).child(format!(
                        "{} · {} [{x}, {y}]{mark}",
                        entry.reward.label(),
                        entry.name,
                    ))
                }));
        }

        for favorites in [true, false] {
            let mut entries: Vec<_> = journal
                .discoveries
                .iter()
                .filter(|(entry, _)| {
                    if favorites {
                        journal.favorites.contains(&entry.grid)
                    } else {
                        !journal.dismissed.contains(&entry.grid)
                            && (journal.routes.contains(&entry.grid) || filter.show(&entry.reward))
                    }
                })
                .collect();
            entries.sort_by_key(|(entry, state)| {
                (
                    !journal.routes.contains(&entry.grid),
                    match state {
                        RouteStatus::Accessible => 0,
                        RouteStatus::Route(hops) => *hops,
                        _ => usize::MAX,
                    },
                    entry.grid,
                )
            });
            card = card.child(heading(
                lang,
                if favorites {
                    "Избранные"
                } else {
                    "Найденные награды"
                },
                if favorites {
                    "Favorites"
                } else {
                    "Found rewards"
                },
            ));
            if !favorites {
                card = card.child(
                    div().child(
                        Button::new("clear-found-hideouts")
                            .outline()
                            .label(lang.text("Очистить найденные", "Clear found rewards"))
                            .disabled(
                                journal
                                    .discoveries
                                    .iter()
                                    .all(|(entry, _)| journal.dismissed.contains(&entry.grid)),
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.editor.edit_hideout(DiscoveryAction::ClearFound);
                                cx.notify();
                            })),
                    ),
                );
            }
            if entries.is_empty() {
                card = card.child(div().text_color(rgb(SECONDARY_INK)).child(if favorites {
                    lang.text("Сохранённых маршрутов пока нет", "No saved routes yet")
                } else {
                    lang.text(
                        "Убежища с выбранными наградами пока не найдены",
                        "No hideouts with selected rewards yet",
                    )
                }));
            }
            for (entry, state) in entries {
                let grid = entry.grid;
                let pinned = journal.routes.contains(&grid);
                let saved = journal.favorites.contains(&grid);
                let status = match state {
                    RouteStatus::Route(hops) => format!(
                        "{hops} {}",
                        lang.text("карт по маршруту", "maps along route")
                    ),
                    RouteStatus::Accessible => {
                        lang.text("Цель доступна", "Target accessible").into()
                    }
                    RouteStatus::NoPath => lang
                        .text(
                            "Нет пути по загруженным связям",
                            "No path through loaded links",
                        )
                        .into(),
                    RouteStatus::Completed => {
                        lang.text("Убежище завершено", "Hideout completed").into()
                    }
                    RouteStatus::Replaced => lang
                        .text("На этом месте другая карта", "Another map is here")
                        .into(),
                    RouteStatus::Unloaded => {
                        lang.text("Область не загружена", "Area not loaded").into()
                    }
                };
                card = card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(HAIRLINE))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(entry.reward.label())
                                .child(format!("{} [{}, {}]", entry.name, grid[0], grid[1]))
                                .child(div().text_color(rgb(SECONDARY_INK)).child(status)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_2()
                                .ml_auto()
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "hideout-pin-{favorites}-{}-{}",
                                        grid[0], grid[1]
                                    )))
                                    .outline()
                                    .disabled(!pinned && *state == RouteStatus::Replaced)
                                    .selected(pinned)
                                    .label(if pinned {
                                        lang.text("Снять маршрут", "Clear route")
                                    } else {
                                        lang.text("Показать маршрут", "Show route")
                                    })
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.editor
                                            .edit_hideout(DiscoveryAction::Route(grid, !pinned));
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "hideout-save-{favorites}-{}-{}",
                                        grid[0], grid[1]
                                    )))
                                    .outline()
                                    .disabled(!favorites && saved)
                                    .label(if favorites {
                                        lang.text("Удалить", "Remove")
                                    } else if saved {
                                        lang.text("Сохранено", "Saved")
                                    } else {
                                        lang.text("Сохранить", "Save")
                                    })
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.editor.edit_hideout(DiscoveryAction::Favorite(
                                            grid, !favorites,
                                        ));
                                        cx.notify();
                                    })),
                                ),
                        ),
                );
            }
        }
        card
    }

    fn atlas_group_details(
        &mut self,
        settings: &AtlasSettings,
        index: usize,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.language();
        let group = &settings.groups[index];
        let mut buttons = div().flex().items_center().gap_2().flex_wrap();
        for (direction, (target, label)) in [
            (index.checked_sub(1), lang.text("Вверх", "Up")),
            (
                (index + 1 < settings.groups.len()).then_some(index + 1),
                lang.text("Вниз", "Down"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            buttons = buttons.child(
                Button::new(("atlas-move-group", direction))
                    .outline()
                    .label(label)
                    .disabled(target.is_none())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(target) = target {
                            let mut groups = view.current_settings().atlas_revealer.groups;
                            groups.swap(index, target);
                            view.update_atlas_groups(groups, Some(target), cx);
                        }
                    })),
            );
        }
        let mut body = div().px_2().flex().flex_col().gap_1().child(buttons);
        if group.kind == GroupKind::Custom {
            body = body.child(self.field(
                &format!("{path}/name"),
                lang.text("Название", "Name"),
                window,
                cx,
            ));
        }
        for (key, ru, en) in [
            ("text", "Цвет текста (RGBA)", "Text color (RGBA)"),
            ("background", "Фон (RGBA)", "Background (RGBA)"),
            ("max_hops", "Предел переходов", "Maximum hops"),
        ] {
            body = body.child(self.field(&format!("{path}/{key}"), lang.text(ru, en), window, cx));
        }
        if !group.stock.is_empty() {
            body = body.child(heading(lang, "Штатные цели", "Built-in targets"));
            for name in group.stock.keys() {
                let key = name.replace('~', "~0").replace('/', "~1");
                body = body.child(self.field(&format!("{path}/stock/{key}"), name, window, cx));
            }
        }
        body = body.child(heading(lang, "Дополнительные карты", "Additional maps"));
        for (map, _) in group.maps.iter().enumerate() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(self.field(
                        &format!("{path}/maps/{map}"),
                        lang.text("Имя карты", "Map name"),
                        window,
                        cx,
                    ))
                    .child(
                        Button::new(("atlas-delete-map", map))
                            .outline()
                            .label(lang.text("Убрать", "Remove"))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                let mut groups = view.current_settings().atlas_revealer.groups;
                                groups[index].maps.remove(map);
                                view.update_atlas_groups(groups, Some(index), cx);
                            })),
                    ),
            );
        }
        let actions = div()
            .flex()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new("atlas-add-map")
                    .outline()
                    .label(lang.text("Добавить карту", "Add map"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let mut groups = view.current_settings().atlas_revealer.groups;
                        groups[index].maps.push(String::new());
                        view.update_atlas_groups(groups, Some(index), cx);
                    })),
            )
            .when(group.kind == GroupKind::Custom, |actions| {
                actions.child(
                    Button::new("atlas-delete-category")
                        .outline()
                        .label(lang.text("Удалить категорию", "Delete category"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let mut groups = view.current_settings().atlas_revealer.groups;
                            groups.remove(index);
                            view.update_atlas_groups(groups, None, cx);
                        })),
                )
            });
        body.child(actions)
    }
}

fn group_title(group: &Group, lang: Language) -> String {
    if group.kind == GroupKind::Custom || lang == Language::En {
        return group.name.clone();
    }
    match group.name.as_str() {
        "Search" => "Поиск",
        "Lineage Maps" => "Карты родословной",
        "Corrupted Nexus" => "Осквернённый Нексус",
        "Grand Mirror" => "Великое зеркало",
        "Atlas Progression" => "Прогресс Атласа",
        "Quests" => "Задания",
        "Ritual" => "Ритуал",
        "Breach" => "Разлом",
        "Expedition" => "Экспедиция",
        "Abyss" => "Бездна",
        "Temple" => "Храм",
        "Citadels" => "Цитадели",
        "Towers" => "Башни",
        "Good" => "Избранные",
        "Unique Maps" => "Уникальные карты",
        "Special" => "Особые",
        _ => &group.name,
    }
    .to_owned()
}
