use super::*;
use crate::atlas_revealer::ritual::{self, COLORS, TWO_MODS};
use gpui_kit::component::popover::Popover;

fn reward_label(lang: Language, reward: &str) -> &str {
    if reward == TWO_MODS {
        lang.text("Два модификатора", "Two modifiers")
    } else {
        reward
    }
}

impl View {
    pub(super) fn atlas_ritual(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let options = ritual::reward_names();
        let mut config = self
            .card(
                lang.text("Линия Ритуала", "Ritual line"),
                super::atlas_settings::RITUAL,
                window,
                cx,
            )
            .child(
                Button::new("atlas-reward-weights")
                    .ghost()
                    .label(lang.text("Веса наград", "Reward weights"))
                    .selected(self.atlas_reward_weights)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.atlas_reward_weights = !view.atlas_reward_weights;
                        cx.notify();
                    })),
            );
        if self.atlas_reward_weights {
            for &reward in options.iter().skip(1) {
                config = config.child(self.field(
                    Field::Text(TextField::RitualWeight(reward.to_owned())),
                    reward,
                    window,
                    cx,
                ));
            }
        }
        div().flex().flex_col().gap_3().child(config)
    }
}

// The floating planner has no settings form. Hold exactly the snapshot
// displayed by its last draw until the next render or accepted edit.
pub(in crate::settings_window) struct RitualWindow {
    editor: Editor,
    shown: Arc<Settings>,
    error: Option<String>,
}

impl Render for RitualWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shown = self.editor.profile.current();
        div()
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
    }
}

impl RitualWindow {
    pub(in crate::settings_window) fn new(editor: Editor) -> Self {
        Self {
            shown: editor.profile.current(),
            editor,
            error: None,
        }
    }

    pub(in crate::settings_window) fn close(&mut self, cx: &mut Context<Self>) {
        self.apply(
            self.editor.profile.set_ritual_planner(&self.shown, false),
            cx,
        );
    }

    fn edit_ritual_filter(&mut self, filters: Vec<String>, cx: &mut Context<Self>) {
        self.apply(
            self.editor.profile.set_ritual_filter(&self.shown, filters),
            cx,
        );
    }

    fn apply(&mut self, result: Result<Active, EditError>, cx: &mut Context<Self>) {
        match result {
            Ok(active) => {
                self.shown = active.settings;
                self.error = None;
            }
            Err(error) => self.error = Some(edit_message(error, self.shown.language)),
        }
        cx.notify();
    }

    fn ritual_results(&self, cx: &mut Context<Self>) -> Div {
        let lang = self.shown.language;
        let settings = &self.shown.atlas_revealer;
        let ritual::Selection {
            planner,
            paths: selected,
        } = self.editor.ritual();
        let filters = &settings.ritual_reward_filter;
        let filter_label = if filters.is_empty() {
            lang.text("Фильтр наград", "Reward filter").to_owned()
        } else {
            filters
                .iter()
                .map(|reward| reward_label(lang, reward))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let filter_options =
            div()
                .id("atlas-reward-options")
                .max_h(px(280.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .children(ritual::reward_names().iter().copied().enumerate().map(
                    |(index, reward)| {
                        Switch::new(("atlas-reward-checkbox", index))
                            .label(reward_label(lang, reward))
                            .checked(filters.iter().any(|name| name == reward))
                            .on_change(cx.listener(move |view, checked: &bool, _, cx| {
                                let mut filters =
                                    view.shown.atlas_revealer.ritual_reward_filter.clone();
                                filters.retain(|name| name != reward);
                                if *checked {
                                    filters.push(reward.into());
                                }
                                view.edit_ritual_filter(filters, cx);
                            }))
                    },
                ));
        let mut results = panel("Head of the King").child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(
                    Popover::new("atlas-reward-filter")
                        .trigger(
                            Button::new("atlas-reward-filter-trigger")
                                .outline()
                                .max_w(px(300.))
                                .dropdown_caret(true)
                                .label(filter_label),
                        )
                        .child(filter_options),
                )
                .child(
                    Button::new("atlas-clear-rewards")
                        .ghost()
                        .label(lang.text("Очистить", "Clear"))
                        .disabled(settings.ritual_reward_filter.is_empty())
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.edit_ritual_filter(Vec::new(), cx);
                        })),
                ),
        );
        if let Some(error) = &self.error {
            results = results.child(
                div()
                    .text_sm()
                    .text_color(rgb(ERROR_INK))
                    .child(error.clone()),
            );
        }
        if let Some(planner) = planner.filter(|planner| planner.ready) {
            let start = planner.active.as_ref().map_or_else(
                || {
                    format!(
                        "{} {}",
                        lang.text("Возможных стартов", "Possible starts"),
                        planner.starts
                    )
                },
                |start| format!("{} {start}", lang.text("Старт", "Start")),
            );
            results = results.child(div().text_sm().child(start));
            let mut rows: Vec<_> = planner
                .paths
                .iter()
                .filter(|chain| {
                    selected.contains_key(&chain.grid)
                        || chain.matches(&settings.ritual_reward_filter)
                })
                .map(|chain| (chain.weight(&settings.ritual_weights), chain))
                .collect();
            rows.sort_unstable_by(|(a, left), (b, right)| {
                b.cmp(a).then_with(|| left.label.cmp(&right.label))
            });
            let matches = rows.len();
            let capped = if planner.capped {
                lang.text(" · достигнут предел", " · capped")
            } else {
                ""
            };
            rows = rows
                .into_iter()
                .enumerate()
                .filter(|(index, (_, chain))| *index < 200 || selected.contains_key(&chain.grid))
                .map(|(_, row)| row)
                .collect();
            results = results.child(div().text_sm().child(format!(
                "{} {}/{matches} · {} {}{capped}",
                lang.text("Показано", "Shown"),
                rows.len(),
                lang.text("Цепочек", "Chains"),
                planner.paths.len()
            )));
            for (index, (score, chain)) in rows.into_iter().enumerate() {
                let color = selected
                    .get(&chain.grid)
                    .map(|&slot| rgba(u32::from_be_bytes(COLORS[slot])));
                let path = chain.grid.clone();
                let text = if score == 0 {
                    chain.label.clone()
                } else {
                    format!("{} [{score:+}]", chain.label)
                };
                let rewards = chain
                    .rewards
                    .iter()
                    .map(|pair| {
                        pair.iter()
                            .flatten()
                            .map(|&index| ritual::reward_name(index))
                            .collect::<Vec<_>>()
                            .join(" + ")
                    })
                    .collect::<Vec<_>>()
                    .join(" → ");
                results = results.child(
                    div()
                        .py_1()
                        .border_t_1()
                        .border_color(rgb(HAIRLINE))
                        .child(
                            Switch::new(("atlas-ritual-chain", index))
                                .label(text)
                                .checked(color.is_some())
                                .on_change(cx.listener(move |view, _: &bool, _, cx| {
                                    view.editor.toggle_ritual_path(&path);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .pl_8()
                                .text_size(px(12.0 * settings.ritual_font_scale))
                                .text_color(color.unwrap_or(rgb(SECONDARY_INK)))
                                .child(rewards),
                        ),
                );
            }
        } else {
            results = results.child(div().text_sm().child(lang.text(
                "Данные линии Ритуала пока недоступны.",
                "Ritual line data is not available yet.",
            )));
        }
        results
    }
}
