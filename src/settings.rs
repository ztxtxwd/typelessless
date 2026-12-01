//! Settings window: audio device, Doubao key/model/language, system prompt,
//! and a rebindable global shortcut. A utility window with native chrome and
//! GPUI Kit controls.

use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    form::{Field, Form},
    h_flex,
    input::{Input, InputContentType, InputEvent, InputState, Textarea, TextareaState},
    scroll::ScrollableElement as _,
    searchable_list::SearchableListItem,
    select::{Select, SelectState},
    v_flex, ActiveTheme as _, IndexPath, WindowExt as _,
};
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window,
};

use crate::audio;
use crate::config::{self, AppConfig};
use crate::dictation::Dictation;
use crate::hotkey;
use crate::stt;

#[derive(Clone)]
struct ChoiceItem {
    value: String,
    title: SharedString,
}

impl SearchableListItem for ChoiceItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

fn language_items(current: &str) -> Vec<ChoiceItem> {
    let mut items: Vec<ChoiceItem> = [
        ("auto", "自动检测"),
        ("zh", "中文"),
        ("en", "English"),
        ("fr", "Français"),
    ]
    .into_iter()
    .map(|(value, title)| ChoiceItem {
        value: value.to_string(),
        title: title.into(),
    })
    .collect();
    if !items.iter().any(|item| item.value == current) && !current.is_empty() {
        items.push(ChoiceItem {
            value: current.to_string(),
            title: current.into(),
        });
    }
    items
}

fn device_items(current: &str) -> Vec<ChoiceItem> {
    let mut items = vec![ChoiceItem {
        value: "default".to_string(),
        title: "默认设备（系统默认）".into(),
    }];
    for name in audio::list_input_devices() {
        if name != "default" {
            items.push(ChoiceItem {
                value: name.clone(),
                title: name.into(),
            });
        }
    }
    if current != "default"
        && !current.is_empty()
        && !items.iter().any(|item| item.value == current)
    {
        items.push(ChoiceItem {
            value: current.to_string(),
            title: current.into(),
        });
    }
    items
}

pub struct SettingsView {
    model: Entity<Dictation>,
    devices: Entity<SelectState<Vec<ChoiceItem>>>,
    api_key: Entity<InputState>,
    model_name: Entity<InputState>,
    language: Entity<SelectState<Vec<ChoiceItem>>>,
    system_prompt: Entity<TextareaState>,
    shortcut_focus: FocusHandle,
    shortcut_display: SharedString,
    shortcut_listening: bool,
    shortcut_error: Option<SharedString>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        model: Entity<Dictation>,
        config: AppConfig,
        initial_error: Option<String>,
    ) -> Self {
        let devices = device_items(&config.audio_device);
        let device_index = devices
            .iter()
            .position(|item| item.value == config.audio_device)
            .unwrap_or(0);
        let devices = cx.new(|cx| {
            SelectState::new(
                devices,
                Some(IndexPath::default().row(device_index)),
                window,
                cx,
            )
        });

        let languages = language_items(&config.language);
        let language_index = languages
            .iter()
            .position(|item| item.value == config.language)
            .unwrap_or(0);
        let language = cx.new(|cx| {
            SelectState::new(
                languages,
                Some(IndexPath::default().row(language_index)),
                window,
                cx,
            )
        });

        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("sk-...")
                .default_value(config.api_key.clone())
        });
        let model_name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("doubao-seed-2-0-lite-260428")
                .default_value(config.model.clone())
        });
        let system_prompt_text = if config.system_prompt.trim().is_empty() {
            stt::DEFAULT_SYSTEM_PROMPT.to_string()
        } else {
            config.system_prompt.clone()
        };
        let system_prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("系统提示词…")
                .default_value(system_prompt_text)
        });

        cx.defer_in(window, |this, window, cx| {
            this.api_key.focus_handle(cx).focus(window, cx);
        });

        let mut subscriptions = Vec::new();
        for input in [&api_key, &model_name] {
            subscriptions.push(
                cx.subscribe_in(input, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save(window, cx);
                    }
                }),
            );
        }

        Self {
            model,
            devices,
            api_key,
            model_name,
            language,
            system_prompt,
            shortcut_focus: cx.focus_handle(),
            shortcut_display: hotkey::format_shortcut(&config.shortcut).into(),
            shortcut_listening: false,
            shortcut_error: None,
            error: initial_error.map(SharedString::from),
            _subscriptions: subscriptions,
        }
    }

    pub fn set_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    fn start_shortcut_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcut_listening = true;
        self.shortcut_error = None;
        self.shortcut_focus.focus(window, cx);
        cx.notify();
    }

    fn cancel_shortcut_capture(&mut self, cx: &mut Context<Self>) {
        self.shortcut_listening = false;
        self.shortcut_error = None;
        cx.notify();
    }

    fn apply_shortcut(&mut self, shortcut: String, cx: &mut Context<Self>) {
        let result = self
            .model
            .update(cx, |model, _| model.change_shortcut(shortcut.clone()));
        match result {
            Ok(()) => {
                self.shortcut_display = hotkey::format_shortcut(&shortcut).into();
                self.shortcut_error = None;
            }
            Err(error) => {
                self.shortcut_error = Some(error.into());
            }
        }
        cx.notify();
    }

    fn on_shortcut_key(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shortcut_listening {
            return;
        }
        cx.stop_propagation();
        match hotkey::keystroke_to_shortcut(&event.keystroke) {
            Ok(Some(shortcut)) => {
                self.shortcut_listening = false;
                self.apply_shortcut(shortcut, cx);
            }
            Ok(None) => {
                // Modifier-only press: keep listening for the actual key.
            }
            Err(error) => {
                self.shortcut_listening = false;
                self.shortcut_error = Some(error.into());
                cx.notify();
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut config = self.model.read(cx).config().clone();

        config.audio_device = self
            .devices
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| "default".to_string());
        config.language = self
            .language
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| "auto".to_string());
        config.api_key = self.api_key.read(cx).value().trim().to_string();
        config.model = self.model_name.read(cx).value().trim().to_string();
        let prompt = self.system_prompt.read(cx).value().trim().to_string();
        config.system_prompt = if prompt.is_empty() {
            stt::DEFAULT_SYSTEM_PROMPT.to_string()
        } else {
            prompt
        };

        match config::save_config_to_disk(&config) {
            Ok(()) => {
                self.error = None;
                self.model.update(cx, |model, _| model.apply_config(config));
                window.push_notification("设置已保存", cx);
            }
            Err(error) => {
                self.error = Some(format!("无法保存设置：{error}").into());
            }
        }
        cx.notify();
    }

    fn section_title(text: &'static str, color: gpui_kit::Hsla) -> impl IntoElement {
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .child(text)
    }

    fn render_shortcut_row(
        &self,
        listening: bool,
        theme_primary: gpui_kit::Hsla,
        border: gpui_kit::Hsla,
        input_bg: gpui_kit::Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let capture_border = if listening { theme_primary } else { border };
        let display = if listening {
            SharedString::from("按下快捷键…")
        } else {
            self.shortcut_display.clone()
        };

        let mut row = h_flex().gap_2().w_full();
        row = row.child(
            div()
                .id("shortcut-capture")
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .px_3()
                .flex()
                .items_center()
                .rounded(cx.theme().radius)
                .bg(input_bg)
                .border_1()
                .border_color(capture_border)
                .text_sm()
                .track_focus(&self.shortcut_focus)
                .on_key_down(cx.listener(Self::on_shortcut_key))
                .child(display),
        );
        if listening {
            row = row.child(
                Button::new("cancel-shortcut")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_shortcut_capture(cx))),
            );
        } else {
            row = row.child(
                Button::new("assign-shortcut")
                    .outline()
                    .label("设置")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.start_shortcut_capture(window, cx)),
                    ),
            );
        }
        row.child(
            Button::new("default-shortcut")
                .ghost()
                .label("恢复默认")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.apply_shortcut(hotkey::DEFAULT_SHORTCUT.to_string(), cx)
                })),
        )
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let foreground = cx.theme().foreground;
        let muted_foreground = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let danger = cx.theme().danger;
        let primary = cx.theme().primary;
        let input_bg = cx.theme().input;

        let (status, status_color) = match &self.error {
            Some(error) => (error.clone(), danger),
            None => (
                SharedString::from(format!("按 {} 开始或停止听写。", self.shortcut_display)),
                muted_foreground,
            ),
        };
        let listening = self.shortcut_listening;

        let shortcut_row = self.render_shortcut_row(listening, primary, border, input_bg, cx);

        let mut prompt_field = v_flex()
            .gap_2()
            .child(Textarea::new(&self.system_prompt).h(px(220.)));
        prompt_field = prompt_field.child(
            h_flex().justify_end().child(
                Button::new("reset-prompt")
                    .ghost()
                    .label("恢复默认")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.system_prompt.update(cx, |state, cx| {
                            state.set_value(stt::DEFAULT_SYSTEM_PROMPT, window, cx);
                        });
                        cx.notify();
                    })),
            ),
        );

        let mut shortcut_field = v_flex().gap_2().child(shortcut_row);
        if let Some(error) = &self.shortcut_error {
            shortcut_field =
                shortcut_field.child(div().text_sm().text_color(danger).child(error.clone()));
        }

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(background)
            .text_color(foreground)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .min_w_0()
                            .p_6()
                            .gap_6()
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("设置"),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(muted_foreground)
                                            .child("配置语音输入、转写服务与快捷键。"),
                                    ),
                            )
                            .child(Self::section_title("语音输入", muted_foreground))
                            .child(
                                Form::horizontal()
                                    .label_width(px(96.))
                                    .child(
                                        Field::new()
                                            .label("音频设备")
                                            .description("选择麦克风；默认使用系统输入设备。")
                                            .child(Select::new(&self.devices).w_full()),
                                    )
                                    .child(
                                        Field::new()
                                            .label("快捷键")
                                            .description("点击“设置”后按下新的组合键，立即生效。")
                                            .child(shortcut_field),
                                    ),
                            )
                            .child(Self::section_title("转写服务", muted_foreground))
                            .child(
                                Form::horizontal()
                                    .label_width(px(96.))
                                    .child(
                                        Field::new()
                                            .label("API Key")
                                            .description(
                                                "Volcengine ARK API Key，保存在 config.json。",
                                            )
                                            .child(
                                                Input::new(&self.api_key)
                                                    .content_type(InputContentType::Password)
                                                    .mask_toggle(),
                                            ),
                                    )
                                    .child(
                                        Field::new()
                                            .label("模型")
                                            .description("默认 doubao-seed-2-0-lite-260428。")
                                            .child(Input::new(&self.model_name)),
                                    )
                                    .child(
                                        Field::new()
                                            .label("语言")
                                            .description("自动检测或指定语言，会作为提示词发送。")
                                            .child(Select::new(&self.language).w_full()),
                                    ),
                            )
                            .child(Self::section_title("系统提示词", muted_foreground))
                            .child(
                                Form::horizontal().label_width(px(96.)).child(
                                    Field::new()
                                        .label("提示词")
                                        .description("控制转写与润色；留空使用内置默认。")
                                        .child(prompt_field),
                                ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .px_6()
                    .py_4()
                    .gap_3()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(status_color)
                            .child(status),
                    )
                    .child(
                        Button::new("save-settings")
                            .primary()
                            .label("保存")
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}
