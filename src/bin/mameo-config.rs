//! mameo-config: 設定 GUI for mameo (voice input daemon)
//!
//! config.toml / llm-*.md を読み込み、Iced GUI で編集して保存する。
//! タブ: 「設定」（トリガーキー / 言語 / API キー / 貼り付けモード / アプリ別ルール）
//!       「プロンプト」（指示ファイルの選択・新規作成・編集）

#![windows_subsystem = "windows"]

use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, text, text_editor, text_input,
};
use iced::{Element, Length, Task, Theme};

#[path = "../config_ui/single_instance.rs"]
mod single_instance;
#[path = "../config_ui/theme.rs"]
mod theme;

use mameo::microphone::{microphones, Microphone};
use mameo::{with_config_write_lock, AppRule, Config, MicrophoneMode};
use theme::{ACCENT, BORDER};

/// 起動引数で設定またはプロンプトのタブを選ぶ。
fn parse_start_tab() -> Option<Tab> {
    let mut args = std::env::args().skip(1);
    let mut selected = None;
    while let Some(arg) = args.next() {
        let value = if arg == "--tab" || arg == "--open" {
            args.next().unwrap_or_default()
        } else {
            arg.strip_prefix("--tab=")
                .or_else(|| arg.strip_prefix("--open="))
                .unwrap_or(&arg)
                .to_string()
        };
        match value.to_ascii_lowercase().as_str() {
            "settings" => selected = Some(Tab::Settings),
            "prompt" | "prompts" => selected = Some(Tab::Prompt),
            _ => {}
        }
    }
    selected
}

fn main() -> iced::Result {
    let _instance = match single_instance::SingleInstance::acquire() {
        Ok(Some(instance)) => instance,
        Ok(None) => return Ok(()),
        Err(error) => {
            eprintln!("Cannot acquire config instance: {error}");
            return Ok(());
        }
    };
    iced::application(State::boot, State::update, State::view)
        .title(window_title)
        .window(iced::window::Settings {
            size: iced::Size::new(560.0, 720.0),
            position: iced::window::Position::Centered,
            min_size: Some(iced::Size::new(540.0, 480.0)),
            exit_on_close_request: false,
            icon: Some(
                iced::window::icon::from_rgba(
                    mameo::app_icon::RGBA.to_vec(),
                    mameo::app_icon::SIZE,
                    mameo::app_icon::SIZE,
                )
                .expect("Invalid embedded window icon"),
            ),
            ..iced::window::Settings::default()
        })
        .theme(aqua_theme)
        .subscription(|_| {
            iced::Subscription::batch([
                iced::Subscription::run(refresh_events),
                iced::window::close_requests().map(|_| Message::CloseRequested),
            ])
        })
        .run()
}

fn window_title(_state: &State) -> String {
    "mameo 設定".to_string()
}

fn aqua_theme(_state: &State) -> Theme {
    Theme::custom("AquaDark", theme::aqua_dark())
}

// ---------------------------------------------------------------
// 状態
// ---------------------------------------------------------------

/// タブ種別
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Settings,
    Prompt,
}

impl Tab {
    const ALL: [Tab; 2] = [Tab::Settings, Tab::Prompt];

    fn label(&self) -> &'static str {
        match self {
            Tab::Settings => "設定",
            Tab::Prompt => "プロンプト",
        }
    }
}

struct State {
    base_dir: std::path::PathBuf,
    config_path: std::path::PathBuf,

    active_tab: Tab,

    // --- 設定タブ: 編集中の値（確定時に config.toml へ書き出す） ---
    trigger_key: TriggerKey,
    microphone_devices: Vec<Microphone>,
    microphone_device: String,
    microphone_device_edited: bool,
    microphone_mode: MicrophoneMode,
    microphone_keepalive: String,
    language: Language,
    transcription_provider: TranscriptionProvider,
    groq_model: String,
    gemini_model: String,
    soniox_model: String,
    ollama_formatting: bool,
    ollama_model: String,
    test_status: String,
    test_log_path: Option<std::path::PathBuf>,
    restore_clipboard: bool,
    default_paste_mode: PasteMode,
    app_rules: Vec<RuleRow>,

    prompt_files: Vec<String>,
    selected_prompt: Option<String>,
    prompt_editor: text_editor::Content,
    prompt_dirty: bool,
    new_prompt_name: String,

    status: String,
    dirty: bool,
    confirm_close: bool,
}

/// pick_list 用トリガーキー
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // config.toml の値名と一致させるため接頭辞 Right を維持
enum TriggerKey {
    RightAlt,
    RightControl,
    RightShift,
}

impl TriggerKey {
    const ALL: [TriggerKey; 3] = [
        TriggerKey::RightAlt,
        TriggerKey::RightControl,
        TriggerKey::RightShift,
    ];

    fn as_str(&self) -> &'static str {
        match self {
            TriggerKey::RightAlt => "RightAlt",
            TriggerKey::RightControl => "RightControl",
            TriggerKey::RightShift => "RightShift",
        }
    }

    fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "rightcontrol" | "rcontrol" => TriggerKey::RightControl,
            "rightshift" | "rshift" => TriggerKey::RightShift,
            _ => TriggerKey::RightAlt,
        }
    }
}

impl std::fmt::Display for TriggerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// pick_list 用言語
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Language {
    Ja,
    Auto,
    En,
}

impl Language {
    const ALL: [Language; 3] = [Language::Ja, Language::Auto, Language::En];

    fn as_str(&self) -> &'static str {
        match self {
            Language::Ja => "ja",
            Language::Auto => "auto",
            Language::En => "en",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "auto" => Language::Auto,
            "en" => Language::En,
            _ => Language::Ja,
        }
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// pick_list 用文字起こしプロバイダー
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TranscriptionProvider {
    Groq,
    Gemini,
    Soniox,
    Local,
}

impl TranscriptionProvider {
    const ALL: [Self; 4] = [Self::Groq, Self::Gemini, Self::Soniox, Self::Local];

    fn as_str(self) -> &'static str {
        match self {
            Self::Groq => "groq",
            Self::Gemini => "gemini",
            Self::Soniox => "soniox",
            Self::Local => "local",
        }
    }

    fn parse(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "gemini" => Self::Gemini,
            "soniox" => Self::Soniox,
            "local" => Self::Local,
            _ => Self::Groq,
        }
    }
}

impl std::fmt::Display for TranscriptionProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Groq => "Groq",
            Self::Gemini => "Gemini",
            Self::Soniox => "Soniox",
            Self::Local => "ローカル（Whisper）",
        })
    }
}

/// pick_list 用貼り付けモード
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasteMode {
    Auto,
    CopyOnly,
    CtrlY,
}

impl PasteMode {
    const ALL: [PasteMode; 3] = [PasteMode::Auto, PasteMode::CopyOnly, PasteMode::CtrlY];

    fn as_str(&self) -> &'static str {
        match self {
            PasteMode::Auto => "auto",
            PasteMode::CopyOnly => "copy_only",
            PasteMode::CtrlY => "ctrl_y",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "copy_only" => PasteMode::CopyOnly,
            "ctrl_y" => PasteMode::CtrlY,
            _ => PasteMode::Auto,
        }
    }
}

impl std::fmt::Display for PasteMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "自動（Ctrl+V）",
            Self::CopyOnly => "コピーのみ",
            Self::CtrlY => "Ctrl+Y",
        })
    }
}

/// アプリ別ルール 1 行分の編集状態
struct RuleRow {
    process_name: String,
    paste_mode: PasteMode,
}

impl RuleRow {
    fn new(process_name: String, paste_mode: PasteMode) -> Self {
        Self {
            process_name,
            paste_mode,
        }
    }
}

// ---------------------------------------------------------------
// ロード / セーブ
// ---------------------------------------------------------------

impl State {
    /// iced の boot 関数（引数なし）。
    /// core (mameo.exe) と同じ場所の config.toml を探し、無ければ %APPDATA%\mameo。
    fn boot() -> Self {
        let start_tab = parse_start_tab();
        Self::load(
            mameo::get_base_dir().expect("設定フォルダを解決できません"),
            start_tab,
        )
    }

    fn load(base_dir: std::path::PathBuf, start_tab: Option<Tab>) -> Self {
        let config_path = base_dir.join("config.toml");
        let cfg = Config::load_or_default(&base_dir);
        let mut prompt_status = String::new();
        if let Err(error) = ensure_builtin_prompts(&base_dir) {
            prompt_status = format!("標準プロンプト作成エラー: {error}");
        }
        let _ = mameo::load_transcription_prompt(&base_dir, &cfg.llm_prompt_file);
        let prompt_files = list_prompts(&base_dir, &cfg.llm_prompt_file);
        let selected_prompt =
            (!cfg.llm_prompt_file.is_empty()).then(|| cfg.llm_prompt_file.clone());
        let prompt_text = selected_prompt
            .as_ref()
            .and_then(|name| std::fs::read_to_string(base_dir.join(name)).ok())
            .unwrap_or_default();
        Self {
            prompt_files,
            selected_prompt,
            prompt_editor: text_editor::Content::with_text(&prompt_text),
            prompt_dirty: false,
            new_prompt_name: String::new(),
            base_dir,
            config_path,
            active_tab: start_tab.unwrap_or(Tab::Settings),
            trigger_key: TriggerKey::parse(&cfg.trigger_key),
            microphone_devices: microphones(&cpal::default_host(), &cfg.microphone_device),
            microphone_device: cfg.microphone_device,
            microphone_device_edited: false,
            microphone_mode: cfg.microphone_mode,
            microphone_keepalive: cfg.microphone_keepalive_minutes.to_string(),
            language: Language::parse(&cfg.language),
            transcription_provider: TranscriptionProvider::parse(&cfg.transcription_provider),
            groq_model: cfg.groq_model,
            gemini_model: cfg.gemini_model,
            soniox_model: cfg.soniox_model,
            ollama_formatting: cfg.ollama_formatting,
            ollama_model: cfg.ollama_model,
            test_status: "未検証".into(),
            test_log_path: None,
            restore_clipboard: cfg.restore_clipboard,
            default_paste_mode: PasteMode::parse(&cfg.default_paste_mode),
            app_rules: cfg
                .app_rules
                .into_iter()
                .map(|r| RuleRow::new(r.process_name, PasteMode::parse(&r.paste_mode)))
                .collect(),
            status: prompt_status,
            dirty: false,
            confirm_close: false,
        }
    }

    fn to_config(&self) -> Config {
        let current = Config::load_or_default(&self.base_dir);
        Config {
            microphone_device: if self.microphone_device_edited {
                self.microphone_device.clone()
            } else {
                current.microphone_device.clone()
            },
            microphone_mode: self.microphone_mode,
            microphone_keepalive_minutes: self
                .microphone_keepalive
                .trim()
                .parse()
                .unwrap_or(current.microphone_keepalive_minutes),
            trigger_key: self.trigger_key.as_str().to_string(),
            language: self.language.as_str().to_string(),
            transcription_provider: self.transcription_provider.as_str().to_string(),
            groq_model: self.groq_model.clone(),
            gemini_model: self.gemini_model.clone(),
            soniox_model: self.soniox_model.clone(),
            ollama_formatting: self.ollama_formatting,
            ollama_model: self.ollama_model.clone(),
            // API キーは環境変数から取得し、設定ファイルへ保存しない。
            groq_api_key: String::new(),
            restore_clipboard: self.restore_clipboard,
            default_paste_mode: self.default_paste_mode.as_str().to_string(),
            app_rules: self
                .app_rules
                .iter()
                .map(|r| AppRule {
                    process_name: r.process_name.trim().to_string(),
                    paste_mode: r.paste_mode.as_str().to_string(),
                })
                .collect(),
            ..current
        }
    }

    fn current_model_mut(&mut self) -> &mut String {
        match self.transcription_provider {
            TranscriptionProvider::Groq => &mut self.groq_model,
            TranscriptionProvider::Gemini => &mut self.gemini_model,
            TranscriptionProvider::Soniox => &mut self.soniox_model,
            TranscriptionProvider::Local => &mut self.ollama_model,
        }
    }

    fn current_model(&self) -> &str {
        match self.transcription_provider {
            TranscriptionProvider::Groq => &self.groq_model,
            TranscriptionProvider::Gemini => &self.gemini_model,
            TranscriptionProvider::Soniox => &self.soniox_model,
            TranscriptionProvider::Local => &self.ollama_model,
        }
    }

    fn save(&mut self) {
        if self.microphone_mode == MicrophoneMode::Timeout
            && !self
                .microphone_keepalive
                .trim()
                .parse::<u32>()
                .is_ok_and(|minutes| minutes > 0)
        {
            self.status = "マイクの維持時間は1以上の整数（分）で入力してください。".into();
            return;
        }
        let result = with_config_write_lock(|| {
            let cfg = self.to_config();
            cfg.save(&self.config_path)?;
            Ok(cfg)
        });
        match result {
            Ok(cfg) => {
                self.status = format!("保存しました: {}", self.config_path.display());
                self.dirty = false;
                self.microphone_device = cfg.microphone_device;
                self.microphone_device_edited = false;
                self.microphone_keepalive = cfg.microphone_keepalive_minutes.to_string();
            }
            Err(e) => {
                self.status = format!("保存エラー: {e}");
            }
        }
    }
}

// ---------------------------------------------------------------
// メッセージ / update
// ---------------------------------------------------------------

#[derive(Debug, Clone)]
enum Message {
    TabSelected(Tab),

    TriggerKeySelected(TriggerKey),
    MicrophoneSelected(Microphone),
    MicrophoneModeSelected(MicrophoneMode),
    MicrophoneKeepaliveChanged(String),
    LanguageSelected(Language),
    TranscriptionProviderSelected(TranscriptionProvider),
    ModelChanged(String),
    OllamaFormattingToggled(bool),
    TestConnection,
    TestFinished(Result<(String, std::path::PathBuf), String>),
    RestoreClipboardToggled(bool),
    PasteModeSelected(PasteMode),

    AddRule,
    RemoveRule(usize),
    RuleProcessChanged(usize, String),
    RulePasteModeSelected(usize, PasteMode),

    Save,
    CloseRequested,
    CancelClose,
    DiscardAndClose,
    RefreshPrompts,
    PromptSelected(String),
    PromptEdited(text_editor::Action),
    NewPromptNameChanged(String),
    CreatePrompt,
    SavePrompt,
}

impl State {
    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::TabSelected(t) => {
                self.active_tab = t;
            }
            Message::TriggerKeySelected(k) => {
                self.trigger_key = k;
                self.dirty = true;
            }
            Message::MicrophoneSelected(device) => {
                self.microphone_device = device.id;
                self.microphone_device_edited = true;
                self.dirty = true;
            }
            Message::MicrophoneModeSelected(mode) => {
                self.microphone_mode = mode;
                self.dirty = true;
            }
            Message::MicrophoneKeepaliveChanged(minutes) => {
                self.microphone_keepalive = minutes;
                self.dirty = true;
            }
            Message::LanguageSelected(l) => {
                self.language = l;
                self.dirty = true;
            }
            Message::TranscriptionProviderSelected(provider) => {
                self.transcription_provider = provider;
                self.test_status = "未検証".into();
                self.dirty = true;
            }
            Message::ModelChanged(model) => {
                self.current_model_mut().clone_from(&model);
                self.test_status = "未検証".into();
                self.dirty = true;
            }
            Message::OllamaFormattingToggled(enabled) => {
                self.ollama_formatting = enabled;
                self.test_status = "未検証".into();
                self.dirty = true;
            }
            Message::TestConnection => {
                let mut config = self.to_config();
                config.llm_prompt_file.clear();
                let base = self.base_dir.clone();
                self.test_status = "テスト中…".into();
                return Task::perform(
                    async move {
                        let model = match config.transcription_provider.as_str() {
                            "groq" => &config.groq_model,
                            "gemini" => &config.gemini_model,
                            "local" if config.ollama_formatting => &config.ollama_model,
                            "local" => "ggml-base.bin",
                            _ => &config.soniox_model,
                        };
                        let wav = include_bytes!("../../test-data/transcriptiontest.wav").to_vec();
                        let result = mameo::transcription::test_transcription(&config, wav);
                        let success = result.is_ok();
                        let log = format!(
                            "provider={}\nmodel={}\nresult={:?}\n",
                            config.transcription_provider, model, result
                        );
                        let dir = base.join("diagnostics");
                        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        let path = dir.join(format!(
                            "api-test-{}-{stamp}.log",
                            config.transcription_provider
                        ));
                        std::fs::write(&path, log).map_err(|e| e.to_string())?;
                        if success {
                            Ok(("成功".into(), path))
                        } else {
                            Ok(("失敗".into(), path))
                        }
                    },
                    Message::TestFinished,
                );
            }
            Message::TestFinished(result) => match result {
                Ok((status, path)) => {
                    self.test_status = status;
                    self.test_log_path = Some(path);
                }
                Err(error) => {
                    self.test_status = format!("失敗: {error}");
                }
            },
            Message::RestoreClipboardToggled(v) => {
                self.restore_clipboard = v;
                self.dirty = true;
            }
            Message::PasteModeSelected(m) => {
                self.default_paste_mode = m;
                self.dirty = true;
            }
            Message::AddRule => {
                self.app_rules
                    .push(RuleRow::new(String::new(), PasteMode::Auto));
                self.dirty = true;
            }
            Message::RemoveRule(i) => {
                if i < self.app_rules.len() {
                    self.app_rules.remove(i);
                    self.dirty = true;
                }
            }
            Message::RuleProcessChanged(i, s) => {
                if let Some(r) = self.app_rules.get_mut(i) {
                    r.process_name = s;
                    self.dirty = true;
                }
            }
            Message::RulePasteModeSelected(i, m) => {
                if let Some(r) = self.app_rules.get_mut(i) {
                    r.paste_mode = m;
                    self.dirty = true;
                }
            }
            Message::PromptSelected(name) => {
                if self.prompt_dirty {
                    self.status = "先にプロンプトを保存してください。".into();
                } else {
                    match std::fs::read_to_string(self.base_dir.join(&name)) {
                        Ok(body) => {
                            let result = with_config_write_lock(|| {
                                let mut cfg = Config::load_or_default(&self.base_dir);
                                cfg.llm_prompt_file = name.clone();
                                cfg.save(&self.config_path)
                            });
                            match result {
                                Ok(()) => {
                                    self.selected_prompt = Some(name);
                                    self.prompt_editor = text_editor::Content::with_text(&body);
                                    self.status = "使用するプロンプトを保存しました。次回の録音から反映されます。".into();
                                }
                                Err(e) => self.status = format!("設定保存エラー: {e}"),
                            }
                        }
                        Err(e) => self.status = format!("読み込みエラー: {e}"),
                    }
                }
            }
            Message::PromptEdited(action) => {
                if self.selected_prompt.is_some() {
                    self.prompt_dirty |= action.is_edit();
                    self.prompt_editor.perform(action);
                }
            }
            Message::NewPromptNameChanged(name) => self.new_prompt_name = name,
            Message::CreatePrompt => {
                let name = self.new_prompt_name.trim().to_string();
                if self.prompt_dirty {
                    self.status = "先にプロンプトを保存してください。".into();
                } else if !valid_prompt_name(&name) {
                    self.status = "llm-en-normal.md のようなファイル名を入力してください。".into();
                } else {
                    use std::io::Write;
                    let result = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(self.base_dir.join(&name))
                        .and_then(|mut file| {
                            file.write_all(if name.starts_with("llm-en-") {
                                mameo::DEFAULT_ENGLISH_LLM_PROMPT.as_bytes()
                            } else {
                                mameo::DEFAULT_LLM_PROMPT.as_bytes()
                            })
                        });
                    match result {
                        Ok(()) => {
                            self.prompt_files = list_prompts(&self.base_dir, &name);
                            self.new_prompt_name.clear();
                            return self.update(Message::PromptSelected(name));
                        }
                        Err(e) => self.status = format!("新規作成エラー: {e}"),
                    }
                }
            }
            Message::SavePrompt => {
                if let Some(name) = &self.selected_prompt {
                    match std::fs::write(self.base_dir.join(name), self.prompt_editor.text()) {
                        Ok(()) => {
                            self.prompt_dirty = false;
                            self.status =
                                "プロンプトを保存しました。次回の録音から反映されます。".into();
                        }
                        Err(e) => self.status = format!("プロンプト保存エラー: {e}"),
                    }
                }
            }
            Message::Save => {
                self.save();
            }
            Message::CloseRequested => {
                if self.dirty || self.prompt_dirty {
                    self.confirm_close = true;
                } else {
                    return iced::exit();
                }
            }
            Message::CancelClose => self.confirm_close = false,
            Message::DiscardAndClose => return iced::exit(),
            Message::RefreshPrompts => {
                self.prompt_files = list_prompts(&self.base_dir, "");
                if self.active_tab == Tab::Settings {
                    if !self.microphone_device_edited {
                        self.microphone_device =
                            Config::load_or_default(&self.base_dir).microphone_device;
                    }
                    self.microphone_devices =
                        microphones(&cpal::default_host(), &self.microphone_device);
                }
            }
        }
        Task::none()
    }

    // ---------------------------------------------------------------
    // view
    // ---------------------------------------------------------------

    fn view(&self) -> Element<'_, Message> {
        let tabs = row(Tab::ALL.map(|tab| {
            let selected = tab == self.active_tab;
            let label = text(tab.label()).size(15);
            let tab_button = button(container(label).center_x(104))
                .padding([10, 0])
                .on_press(Message::TabSelected(tab))
                .style(move |theme, status| theme::tab(theme, status, selected));
            let underline = container(iced::widget::Space::new().height(2))
                .width(104)
                .style(move |_| {
                    container::Style::default().background(if selected { ACCENT } else { BORDER })
                });
            column![tab_button, underline].into()
        }))
        .spacing(4)
        .padding([0, 20]);

        let content: Element<'_, Message> = match self.active_tab {
            Tab::Settings => scrollable(
                container(self.view_settings())
                    .width(Length::Fill)
                    .padding([14, 20]),
            )
            .height(Length::Fill)
            .into(),
            Tab::Prompt => container(self.view_prompt())
                .padding([14, 20])
                .height(Length::Fill)
                .into(),
        };
        column![
            tabs,
            iced::widget::rule::horizontal(1),
            content,
            self.view_footer()
        ]
        .height(Length::Fill)
        .into()
    }

    fn view_footer(&self) -> Element<'_, Message> {
        let footer = if self.confirm_close {
            row![
                text("未保存の変更を破棄しますか？")
                    .size(13)
                    .width(Length::Fill),
                button("戻る")
                    .style(button::secondary)
                    .on_press(Message::CancelClose),
                button("破棄して閉じる")
                    .style(button::danger)
                    .on_press(Message::DiscardAndClose),
            ]
        } else {
            let (label, save) = match self.active_tab {
                Tab::Settings => ("保存", Some(Message::Save)),
                Tab::Prompt => (
                    "プロンプトを保存",
                    self.selected_prompt.as_ref().map(|_| Message::SavePrompt),
                ),
            };
            let mut status = column![text(&self.status).size(12)].spacing(3);
            if self.dirty || self.prompt_dirty {
                status = status.push(text("未保存の変更があります").size(12).color(ACCENT));
            }
            row![
                status.width(Length::Fill),
                button("閉じる")
                    .style(button::secondary)
                    .on_press(Message::CloseRequested),
                button(label).padding([7, 16]).on_press_maybe(save),
            ]
        };

        column![
            iced::widget::rule::horizontal(1),
            footer
                .spacing(10)
                .padding([10, 20])
                .align_y(iced::Alignment::Center),
        ]
        .into()
    }

    // --- 設定タブ ---
    fn view_settings(&self) -> Element<'_, Message> {
        let trigger_row = labeled_row(
            "録音キー",
            pick_list(
                TriggerKey::ALL,
                Some(self.trigger_key),
                Message::TriggerKeySelected,
            )
            .width(Length::Fill),
        );

        let language_row = labeled_row(
            "言語",
            pick_list(
                Language::ALL,
                Some(self.language),
                Message::LanguageSelected,
            )
            .width(Length::Fill),
        );

        let provider_row = labeled_row(
            "サービス",
            pick_list(
                TranscriptionProvider::ALL,
                Some(self.transcription_provider),
                Message::TranscriptionProviderSelected,
            )
            .width(Length::Fill),
        );
        let local = self.transcription_provider == TranscriptionProvider::Local;
        let model_label = if local {
            "Ollama モデル名"
        } else {
            "モデル名"
        };
        let model_row = labeled_row(
            model_label,
            text_input("モデル名", self.current_model())
                .on_input(Message::ModelChanged)
                .width(Length::Fill),
        );
        let test_row = row![
            button(if local {
                "ローカル動作テスト"
            } else {
                "接続テスト"
            })
            .style(button::secondary)
            .on_press(Message::TestConnection),
            text(if let Some(path) = &self.test_log_path {
                format!("{} — {}", self.test_status, path.display())
            } else {
                self.test_status.clone()
            })
            .size(12)
            .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center);
        let provider_note = text(if local {
            "同梱のサンプル音声でローカル動作を確認します。Whisper はインストール済みの多言語 base を使用します。"
        } else {
            "API キーは GROQ_API_KEY / GEMINI_API_KEY / SONIOX_API_KEY 環境変数で設定します。接続テストでは test-data/transcriptiontest.wav を送信します。"
        }).size(11);

        let clipboard_row = labeled_row(
            "",
            checkbox(self.restore_clipboard)
                .label("貼り付け後にクリップボードを復元")
                .on_toggle(Message::RestoreClipboardToggled),
        );

        let paste_mode_row = labeled_row(
            "既定の動作",
            pick_list(
                PasteMode::ALL,
                Some(self.default_paste_mode),
                Message::PasteModeSelected,
            )
            .width(Length::Fill),
        );

        // --- アプリ別ルール ---
        let mut rules_col = column![].spacing(8).width(Length::Fill);

        for (i, rule) in self.app_rules.iter().enumerate() {
            rules_col = rules_col.push(
                row![
                    text_input("process.exe", &rule.process_name)
                        .on_input(move |s| Message::RuleProcessChanged(i, s))
                        .width(Length::Fill),
                    pick_list(PasteMode::ALL, Some(rule.paste_mode), move |m| {
                        Message::RulePasteModeSelected(i, m)
                    })
                    .width(128),
                    button(text("削除").size(12))
                        .on_press(Message::RemoveRule(i))
                        .style(button::subtle)
                        .padding(6),
                ]
                .spacing(10)
                .align_y(iced::Alignment::Center),
            );
        }

        rules_col = rules_col.push(
            button(text("＋ ルールを追加").size(13))
                .style(button::secondary)
                .on_press(Message::AddRule),
        );

        let microphone_device = labeled_row(
            "入力マイク",
            pick_list(
                self.microphone_devices.as_slice(),
                self.microphone_devices
                    .iter()
                    .find(|device| device.id == self.microphone_device),
                Message::MicrophoneSelected,
            )
            .width(Length::Fill),
        );
        let microphone_mode = labeled_row(
            "マイクの起動方式",
            pick_list(
                MicrophoneMode::ALL,
                Some(self.microphone_mode),
                Message::MicrophoneModeSelected,
            )
            .width(Length::Fill),
        );
        let mut recording = column![trigger_row, microphone_device, microphone_mode];
        if self.microphone_mode == MicrophoneMode::Timeout {
            recording = recording.push(labeled_row(
                "維持時間（分）",
                text_input("5", &self.microphone_keepalive)
                    .on_input(Message::MicrophoneKeepaliveChanged)
                    .width(100),
            ));
        }
        let mut transcription = column![provider_row];
        if local {
            transcription = transcription.push(labeled_row(
                "",
                checkbox(self.ollama_formatting)
                    .label("Ollama で句読点と改行を整える")
                    .on_toggle(Message::OllamaFormattingToggled),
            ));
        }
        if !local || self.ollama_formatting {
            transcription = transcription.push(model_row);
        }
        transcription = transcription
            .push(language_row)
            .push(labeled_row("", test_row))
            .push(provider_note);

        column![
            settings_group("録音", recording),
            settings_group("文字起こし", transcription),
            settings_group(
                "貼り付け",
                column![
                    paste_mode_row,
                    clipboard_row,
                    labeled_row("アプリ別ルール", rules_col)
                ],
            ),
        ]
        .spacing(12)
        .width(Length::Fill)
        .into()
    }

    fn view_prompt(&self) -> Element<'_, Message> {
        column![
            text(format!("保存先: {}", self.base_dir.display())).size(12),
            text("選択は自動保存され、起動時と次回の録音に使用されます。本文は編集後に保存してください。").size(12),
            pick_list(self.prompt_files.as_slice(), self.selected_prompt.as_ref(), Message::PromptSelected)
                .placeholder("プロンプトを選択").width(Length::Fill),
            row![
                text_input("llm-en-lecture.md", &self.new_prompt_name)
                    .on_input(Message::NewPromptNameChanged).width(Length::Fill),
                button("新規作成").style(button::secondary).on_press(Message::CreatePrompt),
            ].spacing(10),
            text("ファイル名では認識言語は変わりません。「設定」の言語を指定してください。").size(12),
            text_editor(&self.prompt_editor).on_action(Message::PromptEdited)
                .height(Length::Fill).placeholder("文字起こしの指示や専門用語を入力してください"),
        ].spacing(10).height(Length::Fill).into()
    }
}

fn labeled_row<'a>(
    label: &'a str,
    widget: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    row![text(label).size(14).width(150), widget.into()]
        .width(Length::Fill)
        .spacing(14)
        .align_y(iced::Alignment::Center)
        .into()
}

fn settings_group<'a>(
    title: &'a str,
    fields: iced::widget::Column<'a, Message>,
) -> Element<'a, Message> {
    container(column![text(title).size(16), fields.spacing(8)].spacing(10))
        .padding(14)
        .width(Length::Fill)
        .style(theme::group)
        .into()
}

fn valid_prompt_name(name: &str) -> bool {
    name.starts_with("llm-")
        && name.ends_with(".md")
        && name.len() > 7
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\\/\"|?*".contains(c))
}

fn ensure_builtin_prompts(base: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(base)?;
    for (name, body) in [
        ("llm-jp-normal.md", mameo::DEFAULT_LLM_PROMPT),
        ("llm-en-normal.md", mameo::DEFAULT_ENGLISH_LLM_PROMPT),
    ] {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(base.join(name))
        {
            Ok(mut file) => file.write_all(body.as_bytes())?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_preserve_files_and_provider_settings() {
        let base = std::env::temp_dir().join(format!(
            "mameo-config-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let mut cfg = Config::default();
        cfg.transcription_provider = "soniox".into();
        cfg.soniox_model = "custom-model".into();
        cfg.debug_transcription = true;
        cfg.save(&base.join("config.toml")).unwrap();
        std::fs::write(base.join("llm-jp-normal.md"), "custom Japanese prompt").unwrap();
        let mut state = State::load(base.clone(), None);
        assert_eq!(
            std::fs::read_to_string(base.join("llm-jp-normal.md")).unwrap(),
            "custom Japanese prompt"
        );
        assert_eq!(
            std::fs::read_to_string(base.join("llm-en-normal.md")).unwrap(),
            mameo::DEFAULT_ENGLISH_LLM_PROMPT
        );
        let _ = state.update(Message::PromptSelected("llm-en-normal.md".into()));
        state.save();
        let saved = Config::load_or_default(&base);
        assert_eq!(saved.llm_prompt_file, "llm-en-normal.md");
        assert_eq!(saved.transcription_provider, "soniox");
        assert_eq!(saved.soniox_model, "custom-model");
        assert!(saved.debug_transcription);
        state.prompt_editor = text_editor::Content::with_text("edited English prompt");
        state.prompt_dirty = true;
        let _ = state.update(Message::PromptSelected("llm-jp-normal.md".into()));
        assert_eq!(state.selected_prompt.as_deref(), Some("llm-en-normal.md"));
        let _ = state.update(Message::SavePrompt);
        assert_eq!(
            std::fs::read_to_string(base.join("llm-en-normal.md")).unwrap(),
            "edited English prompt"
        );
        std::fs::write(base.join("llm-external.md"), "external").unwrap();
        let _ = state.update(Message::RefreshPrompts);
        assert!(state
            .prompt_files
            .iter()
            .any(|name| name == "llm-external.md"));
        std::fs::remove_file(base.join("llm-external.md")).unwrap();
        let _ = state.update(Message::RefreshPrompts);
        assert!(!state
            .prompt_files
            .iter()
            .any(|name| name == "llm-external.md"));
        assert_eq!(state.prompt_editor.text().trim(), "edited English prompt");
        state.new_prompt_name = "llm-en-lecture.md".into();
        let _ = state.update(Message::CreatePrompt);
        assert_eq!(
            Config::load_or_default(&base).llm_prompt_file,
            "llm-en-lecture.md"
        );
        state.new_prompt_name = "llm-en-lecture.md".into();
        let _ = state.update(Message::CreatePrompt);
        assert!(state.status.contains("エラー"));
        assert!(!valid_prompt_name("llm-../escape.md"));
        assert!(!valid_prompt_name("llm-en:stream.md"));
        std::fs::remove_dir_all(base).unwrap();
    }
}

fn list_prompts(base: &std::path::Path, _selected: &str) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| valid_prompt_name(name))
        .collect();
    files.sort();
    files
}

/// GUIを開いている間、外部から追加・削除したプロンプトも一覧に反映する。
fn refresh_events() -> impl iced::futures::Stream<Item = Message> {
    let (mut sender, receiver) = iced::futures::channel::mpsc::channel(1);
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if sender.is_closed() {
            break;
        }
        let _ = sender.try_send(Message::RefreshPrompts);
    });
    receiver
}
