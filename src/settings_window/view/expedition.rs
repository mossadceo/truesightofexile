use super::*;
use crate::expedition::catalog;

const PAGE_SIZE: usize = 12;

impl View {
    fn expedition_choices(
        &self,
        path: &'static str,
        title: &'static str,
        options: &[(&'static str, Value)],
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .py_1()
            .child(
                div()
                    .w(px(118.))
                    .text_sm()
                    .text_color(rgb(SECONDARY_INK))
                    .child(title),
            );
        for (i, (label, value)) in options.iter().enumerate() {
            let selected = self.data.pointer(path) == Some(value);
            let value = value.clone();
            row = row.child(
                Button::new((path, i))
                    .outline()
                    .selected(selected)
                    .label(*label)
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.edit(path, value.clone(), cx)),
                    ),
            );
        }
        row
    }

    pub(super) fn expedition_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let enabled = self.data["expedition"]["enabled"] == true;
        let scanning = self.data["expedition"]["scan"] == true;
        let status = self.editor.shared.lock().unwrap().expedition.clone();
        let market = &status.market;
        let search = self.input("reward-search", window, cx);
        let query = search
            .read(cx)
            .value()
            .trim()
            .to_lowercase()
            .replace('ё', "е");
        let mut rewards: Vec<_> = catalog()
            .iter()
            .filter(|r| {
                query.is_empty()
                    || [r.en, r.ru, r.runes_en, r.runes_ru]
                        .iter()
                        .any(|s| s.to_lowercase().replace('ё', "е").contains(&query))
            })
            .collect();
        if enabled {
            rewards.sort_by(|a, b| {
                market
                    .total(b)
                    .unwrap_or_default()
                    .total_cmp(&market.total(a).unwrap_or_default())
            });
        }
        let source = if !enabled {
            lang.text(
                "Включите цены, чтобы загрузить котировки с poe.ninja.",
                "Enable prices to load quotes from poe.ninja.",
            )
            .to_owned()
        } else if status.failed && market.updated.is_none() {
            lang.text(
                "Нет связи с poe.ninja. Повтор через 5 минут.",
                "Could not reach poe.ninja. Retrying in 5 minutes.",
            )
            .to_owned()
        } else if let Some((hour, minute)) = market.updated {
            let warning = if status.failed {
                lang.text(" · устаревшие данные", " · stale data")
            } else if market.partial {
                lang.text(" · часть цен недоступна", " · some prices unavailable")
            } else {
                ""
            };
            format!(
                "poe.ninja  ·  {}  ·  {} {hour:02}:{minute:02}{warning}",
                market.league,
                lang.text("загружено в", "loaded at")
            )
        } else {
            lang.text(
                "Загрузка цен с poe.ninja…",
                "Loading prices from poe.ninja…",
            )
            .to_owned()
        };
        let controls = panel(lang.text("Рунотворческие комбинации","Runeshape Combinations"))
            .child(self.field("/expedition/enabled",lang.text("Загружать цены наград","Load reward prices"),window,cx))
            .child(self.expedition_choices("/expedition/league",lang.text("Лига","League"),&[
                (lang.text("Текущая","Current"),json!("current")),("HC",json!("hc")),
                ("Standard",json!("standard")),("Hardcore",json!("hardcore"))
            ],cx))
            .child(div().text_sm().text_color(rgb(SECONDARY_INK)).child(source))
            .when(enabled, |panel| panel
                .child(self.field("/expedition/scan",lang.text("Показывать цены в игре","Show prices in game"),window,cx))
                .when(scanning, |panel| panel
                    .child(self.expedition_choices("/expedition/client",lang.text("Язык игры","Game language"),&[
                        (lang.text("Как в настройках","Match app"),Value::Null),("Русский",json!("ru")),("English",json!("en"))
                    ],cx))
                    .child(div().text_sm().text_color(rgb(if status.ocr_error {ERROR_INK} else {SECONDARY_INK}))
                        .child(if status.ocr_error {
                            lang.text("Не удалось прочитать окно игры. Проверьте язык и пакет OCR в Windows.","Cannot read the game window. Check the game language and Windows OCR pack.")
                        } else if self.data["auto_connect"] != true {
                            lang.text("Нажмите «Подключить», чтобы видеть цены в игре.","Click Connect to see prices in game.")
                        } else {
                            lang.text("Откройте список наград в игре. Золотом отмечена самая дорогая из распознанных наград.","Open the reward list in game. Gold marks the most valuable recognized reward.")
                        }))));
        let pages = rewards.len().div_ceil(PAGE_SIZE).max(1);
        let page = self.reward_page.min(pages - 1);
        let mut list = panel(format!(
            "{}  ·  {}",
            lang.text("Награды", "Rewards"),
            rewards.len()
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w(px(0.)).child(Input::new(&search)))
                .child(
                    Button::new("rewards-prev")
                        .outline()
                        .icon(IconName::ChevronLeft)
                        .disabled(page == 0)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.reward_page = page.saturating_sub(1);
                            cx.notify();
                        })),
                )
                .child(format!("{} / {pages}", page + 1))
                .child(
                    Button::new("rewards-next")
                        .outline()
                        .icon(IconName::ChevronRight)
                        .disabled(page + 1 >= pages)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.reward_page = page + 1;
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .text_sm()
                .py_1()
                .text_color(rgb(SECONDARY_INK))
                .child(lang.text(
                    "Цена за всю награду. Прочерк означает, что точной цены нет.",
                    "Prices include the full stack. A dash means no exact quote.",
                )),
        );
        if rewards.is_empty() {
            list = list.child(
                div()
                    .py_2()
                    .child(lang.text("Совпадений нет", "No matches")),
            );
        }
        for r in rewards.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            let name = format!("{}×  {}", r.count, r.name(lang));
            let price = if enabled {
                market.label(r)
            } else {
                "—".into()
            };
            let ink = if price == "—" {
                SECONDARY_INK
            } else {
                0x9ddbc6
            };
            list = list.child(
                div()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(HAIRLINE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_color(rgb(HEADING_INK))
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(SECONDARY_INK))
                                    .child(format!("{} {}", lang.text("Ур.", "Lv."), r.level)),
                            )
                            .child(
                                div()
                                    .w(px(96.))
                                    .text_right()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(ink))
                                    .child(price),
                            ),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_sm()
                            .text_color(rgb(SECONDARY_INK))
                            .child(lang.text(r.runes_ru, r.runes_en)),
                    ),
            );
        }
        div().flex().flex_col().gap_3().child(controls).child(list)
    }
}
