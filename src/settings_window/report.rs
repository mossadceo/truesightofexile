use super::*;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use std::path::PathBuf;

impl Editor {
    pub fn report_open(&self) -> bool {
        self.shared.lock().unwrap().report_open
    }

    pub fn offer_report(&self, path: PathBuf, lang: Language) {
        let mut state = self.shared.lock().unwrap();
        state.report = Some((path, lang));
        state.report_open = true;
        state.revision += 1;
    }

    pub fn offer_report_error(&self, message: String) {
        let mut state = self.shared.lock().unwrap();
        state.report_error = Some(message);
        state.revision += 1;
    }

    pub(super) fn open_report(&self, cx: &mut App) {
        let error = self.shared.lock().unwrap().report_error.take();
        if let Some(error) = error {
            crate::platform::settings_error(&error);
        }
        let Some((path, lang)) = self.shared.lock().unwrap().report.take() else {
            return;
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(520.), px(234.)),
                cx,
            ))),
            window_min_size: Some(size(px(420.), px(210.))),
            is_minimizable: false,
            kind: WindowKind::Floating,
            ..TitleBar::window_options()
        };
        let editor = self.clone();
        if let Err(error) = gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title(lang.text("Сообщить о проблеме", "Report a problem"));
            if let Ok(handle) = HasWindowHandle::window_handle(window)
                && let RawWindowHandle::Win32(native) = handle.as_raw()
            {
                let hwnd = native.hwnd.get() as HWND;
                unsafe {
                    if SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                    ) != 0
                    {
                        SetForegroundWindow(hwnd);
                    }
                }
            }
            let close = editor.clone();
            window.on_window_should_close(cx, move |_, _| {
                close.shared.lock().unwrap().report_open = false;
                true
            });
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(lang.text(
                    "Что произошло и чего вы ожидали?",
                    "What happened, and what did you expect?",
                ))
            });
            input.read(cx).focus_handle(cx).focus(window, cx);
            cx.new(|cx: &mut Context<Report>| {
                cx.subscribe_in(
                    &input,
                    window,
                    |report, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            report.save(window, cx);
                        }
                    },
                )
                .detach();
                Report {
                    editor,
                    path,
                    lang,
                    input,
                    error: None,
                }
            })
        }) {
            self.shared.lock().unwrap().report_open = false;
            crate::platform::settings_error(&error.to_string());
        }
    }
}

struct Report {
    editor: Editor,
    path: PathBuf,
    lang: Language,
    input: Entity<InputState>,
    error: Option<String>,
}

impl Report {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let description = self.input.read(cx).value();
        let description = description.trim();
        self.error = Some(
            if description.is_empty() || description.chars().count() > 2_000 {
                self.lang
                    .text(
                        "Введите от 1 до 2000 символов.",
                        "Enter 1 to 2000 characters.",
                    )
                    .into()
            } else {
                match std::fs::write(self.path.join("description.txt"), description) {
                    Ok(()) => {
                        self.editor.shared.lock().unwrap().report_open = false;
                        window.remove_window();
                        return;
                    }
                    Err(error) => error.to_string(),
                }
            },
        );
        cx.notify();
    }
}

impl Render for Report {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(INK))
            .child(
                TitleBar::new()
                    .bg(rgb(CHROME))
                    .child(lang.text("Сообщить о проблеме", "Report a problem")),
            )
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(lang.text(
                        "Диагностический отчёт сохранён локально.",
                        "The diagnostic report is saved locally.",
                    ))
                    .child(
                        Input::new(&self.input)
                            .aria_label(lang.text("Описание проблемы", "Problem description")),
                    )
                    .child(
                        Button::new("save-description")
                            .primary()
                            .label(lang.text("Сохранить описание", "Save description"))
                            .on_click(cx.listener(|report, _, window, cx| report.save(window, cx))),
                    )
                    .children(
                        self.error
                            .as_ref()
                            .map(|message| div().text_sm().child(message.clone())),
                    ),
            )
    }
}
