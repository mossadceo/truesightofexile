use super::*;
use crate::{game::HIVEBLOOD_CAP, tracker::Balances};

const HIVEBLOOD: u32 = 0xe88bac;
const GOLD: u32 = 0xe7be68;
const RESOURCES: Fields = &[
    (toggle!(tracker.hiveblood), "Кровь улья", "Hiveblood"),
    (toggle!(tracker.gold), "Золото", "Gold"),
];

fn amount(value: Option<u32>) -> String {
    let Some(value) = value else {
        return "—".into();
    };
    let mut digits = value.to_string();
    let mut at = digits.len();
    while at > 3 {
        at -= 3;
        digits.insert(at, '\u{202f}');
    }
    digits
}

impl View {
    pub(super) fn tracker_bar(&self, balances: Balances, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let settings = self.settings.tracker;
        let label = lang.text("Настройки трекера", "Tracker settings");
        let counter = |icon, color, name: &'static str, value| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(Icon::new(icon).size(px(14.)).text_color(rgb(color)))
                .child(name)
                .child(
                    div()
                        .ml_1()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(HEADING_INK))
                        .child(amount(value)),
                )
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(24.))
            .pl_3()
            .pr_2()
            .gap_3()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(HAIRLINE))
            .text_xs()
            .whitespace_nowrap()
            .when(settings.hiveblood, |bar| {
                bar.child(
                    counter(
                        IconName::Droplet,
                        HIVEBLOOD,
                        lang.text("Кровь улья", "Hiveblood"),
                        balances.hiveblood,
                    )
                    .child(format!("/ {}", amount(Some(HIVEBLOOD_CAP))))
                    .when_some(balances.hiveblood, |row, value| {
                        row.child(
                            div()
                                .ml_1()
                                .w(px(64.))
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(CONTROL_EDGE))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(rgb(HIVEBLOOD))
                                        .w(relative(value as f32 / HIVEBLOOD_CAP as f32)),
                                ),
                        )
                    })
                    .when(balances.last_known, |row| {
                        row.child(
                            div()
                                .ml_1()
                                .text_color(rgb(SECONDARY_INK))
                                .child(lang.text("последнее значение", "last seen")),
                        )
                    }),
                )
            })
            .when(settings.hiveblood && settings.gold, |bar| {
                bar.child(div().w(px(1.)).h(px(12.)).bg(rgb(CONTROL_EDGE)))
            })
            .when(settings.gold, |bar| {
                bar.child(counter(
                    IconName::Coins,
                    GOLD,
                    lang.text("Золото", "Gold"),
                    balances.gold,
                ))
            })
            .child(div().flex_1())
            .child(
                Button::new("tracker-settings")
                    .ghost()
                    .small()
                    .icon(IconName::Settings)
                    .accessibility_label(label)
                    .tooltip(label)
                    .selected(self.page == TRACKER_PAGE)
                    .on_click(cx.listener(|view, _, _, cx| view.select_page(TRACKER_PAGE, cx))),
            )
    }

    pub(super) fn tracker_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        self.card(lang.text("Показывать на панели", "Show in the tracker"), RESOURCES, window, cx)
            .child(div().mt_2().text_sm().child(lang.text(
                "Кровь улья обновляется в зонах с Разломами и в Монастыре Хранителей. Трекер запоминает баланс каждого персонажа даже после перезапуска. Пометка «последнее значение» означает, что баланс мог измениться. Прочерк — данных пока нет.",
                "Hiveblood updates in Breach areas and the Monastery of the Keepers. The tracker remembers each character’s balance across restarts. “Last seen” means the balance may have changed. A dash means no reading is available yet.",
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::amount;

    #[test]
    fn tracker_distinguishes_missing_balances_from_zero_and_groups_thousands() {
        assert_eq!(amount(None), "—");
        assert_eq!(amount(Some(0)), "0");
        assert_eq!(amount(Some(999)), "999");
        assert_eq!(amount(Some(100_000)), "100\u{202f}000");
        assert_eq!(amount(Some(4_837_750)), "4\u{202f}837\u{202f}750");
    }
}
