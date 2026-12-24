use super::*;

impl View {
    pub(super) fn input(
        &mut self,
        field: TextField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = self.inputs.get(&field) {
            return input.clone();
        }
        let text = field.value(&self.settings).unwrap_or_default();
        let placeholder = self.placeholder(&field);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(text)
        });
        let key = field.clone();
        cx.subscribe_in(
            &input,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                match key {
                    TextField::PresetName => view.preset_name_error = false,
                    TextField::RewardSearch => view.reward_page = 0,
                    TextField::IconSearch | TextField::TargetSearch | TextField::NewGroup => (),
                    _ => {
                        let value = input.read(cx).value();
                        view.edit_text(&key, value.as_str(), cx);
                        if key == TextField::UniformSize {
                            view.sync_size_slider(window, cx);
                        }
                    }
                }
                cx.notify();
            },
        )
        .detach();
        self.inputs.insert(field, input.clone());
        input
    }

    pub(super) fn invalid_input(&mut self, field: &TextField, message: String) {
        if field.calibration_hint(self.language()).is_some() {
            self.invalid_fields.insert(field.clone());
        } else {
            self.error = None;
            self.input_error = Some((field.clone(), message));
        }
    }

    fn edit_text(&mut self, field: &TextField, input: &str, cx: &mut Context<Self>) {
        if field.value(&self.settings).as_deref() == Some(input) {
            self.invalid_fields.remove(field);
            if self
                .input_error
                .as_ref()
                .is_some_and(|(key, _)| key == field)
            {
                self.input_error = None;
            }
            return;
        }
        let mut next = self.current_settings();
        if field.set(&mut next, input).is_some() {
            self.publish(next, Some(field), cx);
        } else {
            let message = self
                .language()
                .text("Проверьте формат значения", "Check the value format");
            self.invalid_input(field, message.into());
        }
    }

    pub(super) fn sync_size_slider(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slider) = &self.size_slider {
            let size = self.settings.uniform_icon_size as f32;
            if slider.read(cx).value().start() != size {
                slider.update(cx, |slider, cx| slider.set_value(size, window, cx));
            }
        }
    }

    pub(super) fn uniform_size(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = self.input(TextField::UniformSize, window, cx);
        let enabled = self.settings.uniform_icons;
        let slider = self
            .size_slider
            .get_or_insert_with(|| {
                let size = self.settings.uniform_icon_size as f32;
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
                            view.edit(cx, |s| s.uniform_icon_size = value.start() as u8);
                            view.sync_size_slider(window, cx);
                            let size = view.settings.uniform_icon_size.to_string();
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
                toggle!(uniform_icons),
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

    pub(super) fn field(
        &mut self,
        field: Field,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title: SharedString = label.to_owned().into();
        let key = match field {
            Field::Toggle(flag) => {
                let Some((id, checked)) = flag.read(&self.settings) else {
                    return div().into_any_element();
                };
                return div()
                    .py_1()
                    .child(
                        Switch::new(SharedString::from(id))
                            .label(title)
                            .checked(checked)
                            .on_change(cx.listener(move |view, checked: &bool, _, cx| {
                                view.toggle(&flag, *checked, cx)
                            })),
                    )
                    .into_any_element();
            }
            Field::Color(color) => return self.atlas_color(color, title, window, cx),
            Field::Slider(slider) => return self.atlas_slider(slider, title, window, cx),
            Field::Text(key) => key,
        };
        let input = self.input(key.clone(), window, cx);
        let hint = key.calibration_hint(self.language());
        let invalid = self.invalid_fields.contains(&key);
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
                    .w(px(if key == TextField::Clip { 230. } else { 142. }))
                    .flex_shrink_0()
                    .child(Input::new(&input).aria_label(label.to_owned())),
            )
            .into_any_element()
    }

    pub(super) fn card(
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
                .map(|(path, ru, en)| self.field(path.clone(), lang.text(ru, en), window, cx)),
        )
    }

    pub(super) fn calibration_card(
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
                    CLIP.iter().map(|(path, ru, en)| {
                        self.field(path.clone(), lang.text(ru, en), window, cx)
                    }),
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
                                    let Field::Text(path) = path else { continue };
                                    view.invalid_fields.remove(path);
                                    if let Some(input) = view.inputs.get(path) {
                                        let text = path.value(&view.settings).unwrap_or_default();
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
}
