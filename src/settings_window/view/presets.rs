use super::*;
use crate::route_presets::Preset;

impl View {
    pub(super) fn preset_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let lang = self.language();
        let profile = self.settings.clone();
        let book = &profile.route_presets;
        let active = book.active;
        let personal = matches!(active, Preset::Personal(_));
        let active_name = match active {
            Preset::Personal(index) => book.personal[index].label(index, lang),
            _ => active.label(lang).to_owned(),
        };
        let target_count = profile.styles.values().filter(|style| style.path).count();
        let delete_name = match active {
            Preset::Personal(index) if self.confirm_preset_delete => {
                Some(book.personal[index].label(index, lang))
            }
            _ => None,
        };
        let name = self.input(TextField::PresetName, window, cx);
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
        let bytes = match self.settings.export_route_preset() {
            Ok(bytes) => bytes,
            Err(error) => {
                self.report_preset_error(error.to_string(), cx);
                return;
            }
        };
        let editor = self.editor.clone();
        editor.set_preset_dialog(true);
        let directory = editor
            .profile
            .path()
            .parent()
            .unwrap_or(editor.profile.path());
        let prompt = cx.prompt_for_new_path(directory, Some("route-preset.json"));
        cx.spawn(async move |view, cx| {
            let result = prompt.await;
            editor.set_preset_dialog(false);
            let _ = view.update(cx, |view, cx| {
                let message = match result {
                    Ok(Ok(Some(path))) => {
                        match crate::profiles::export_preset(
                            &path,
                            editor.profile.path(),
                            &bytes,
                            view.language(),
                        ) {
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
}
