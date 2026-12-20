mod checkup;
mod subtitles;
mod updates;
use crate::{
    audio,
    config::Config,
    labels::{LANGUAGES, Lang, lang_name_for, or},
    osc::{self, Action},
    platform,
    runtime::{Caption, Phase, Route},
    setup::Cable,
    theme::*,
};
use eframe::egui::*;
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, task::JoinHandle};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Live,
    Setup(usize),
}
pub struct Studio {
    cfg: Config,
    draft: Config,
    path: PathBuf,
    page: Page,
    lang: Lang,
    checks: checkup::Checkup,
    osc_health: Arc<std::sync::atomic::AtomicU8>,
    running: bool,
    mic_muted: bool,
    vr_system_redirect: Option<usize>,
    vr_system_error: String,
    pending_volume: Option<(i32, Instant)>,
    rt: Runtime,
    routes: [Option<Route>; 2],
    past_captions: [VecDeque<(Instant, Caption)>; 2],
    conversation_cleared_at: Option<Instant>,
    echo: Arc<Mutex<Option<Instant>>>,
    provider_override: Arc<Mutex<Option<String>>>,
    install_rx: Option<Receiver<std::result::Result<(), String>>>,
    install_progress_rx: Option<Receiver<crate::audio::install::InstallProgress>>,
    install_progress: crate::audio::install::InstallProgress,
    install_started_at: Option<Instant>,
    install_progress_sample_at: Option<Instant>,
    install_progress_sample_bytes: u64,
    install_speed_bytes_per_sec: f64,
    install_name: String,
    install_status: String,
    piper_catalog: Vec<crate::audio::local_tts::PiperVoiceInfo>,
    piper_catalog_rx: Option<Receiver<std::result::Result<Vec<crate::audio::local_tts::PiperVoiceInfo>, String>>>,
    piper_catalog_error: String,
    events: Receiver<Action>,
    tx: Sender<Action>,
    osc: Option<JoinHandle<()>>,
    chatbox: Option<osc::Chatbox>,
    devices_rx: Option<Receiver<anyhow::Result<crate::setup::Environment>>>,
    devices: crate::setup::Environment,
    devices_ready: bool,
    error: String,
    load_error: bool,
    exiting: bool,
    about: bool,
    updates: crate::update::Updater,
    updates_open: bool,
    held: bool,
    tray: Option<TrayIcon>,
    overlay: subtitles::DesktopOverlay,
    vr: Option<crate::vr::Vr>,
    hotkeys: Option<crate::hotkeys::Hotkeys>,
}

fn install_stage_label(stage: &str, lang: Lang) -> String {
    use crate::audio::local_tts::localized_voice_name;

    let kokoro_voice = stage.strip_prefix("Загрузка голоса Kokoro: ");
    let piper_model = stage.strip_prefix("Загрузка Piper: ")
        .and_then(|value| value.strip_suffix(" (модель)"));
    let piper_config = stage.strip_prefix("Загрузка Piper: ")
        .and_then(|value| value.strip_suffix(" (настройки)"));

    if lang == Lang::Ru {
        if let Some(name) = kokoro_voice {
            return format!("Загрузка голоса Kokoro: {}", localized_voice_name(name, lang));
        }
        if let Some(name) = piper_model {
            return format!("Загрузка модели Piper: {}", localized_voice_name(name, lang));
        }
        if let Some(name) = piper_config {
            return format!("Загрузка настроек Piper: {}", localized_voice_name(name, lang));
        }
        return stage.to_owned();
    }

    if let Some(name) = kokoro_voice {
        return format!("Downloading Kokoro voice: {name}");
    }
    if let Some(name) = piper_model {
        return format!("Downloading Piper model: {name}");
    }
    if let Some(name) = piper_config {
        return format!("Downloading Piper configuration: {name}");
    }

    match stage {
        "Подготовка Kokoro" => "Preparing Kokoro".to_owned(),
        "Подготовка Piper" => "Preparing Piper".to_owned(),
        "Подготовка Whisper" => "Preparing Whisper".to_owned(),
        "Загрузка модели Whisper" => "Downloading Whisper model".to_owned(),
        "Загрузка Whisper CPU" => "Downloading Whisper CPU runtime".to_owned(),
        "Загрузка Whisper CUDA" => "Downloading Whisper CUDA runtime".to_owned(),
        "Распаковка движка Whisper" => "Extracting Whisper runtime".to_owned(),
        "Проверка голоса Kokoro" => "Checking Kokoro voice".to_owned(),
        "Проверка голоса Piper" => "Checking Piper voice".to_owned(),
        "Голос Kokoro установлен" => "Kokoro voice installed".to_owned(),
        "Голос Piper установлен" => "Piper voice installed".to_owned(),
        "Проверка установленного Python-движка" => "Checking the installed Python engine".to_owned(),
        "Движок установлен" => "Engine installed".to_owned(),
        "Загрузка модели Kokoro" => "Downloading Kokoro model".to_owned(),
        "Загрузка китайской модели Kokoro" => "Downloading Kokoro Chinese model".to_owned(),
        "Установка движка Kokoro: поиск Python 3.10–3.13" => "Kokoro setup: locating Python 3.10–3.13".to_owned(),
        "Установка движка Piper: поиск Python 3.9–3.13" => "Piper setup: locating Python 3.9–3.13".to_owned(),
        "Установка движка Kokoro: загрузка библиотек через pip" => "Kokoro setup: installing Python packages with pip".to_owned(),
        "Установка движка Piper: загрузка библиотек через pip" => "Piper setup: installing Python packages with pip".to_owned(),
        _ if stage.starts_with("Установка движка Kokoro:") => "Installing Kokoro runtime".to_owned(),
        _ if stage.starts_with("Установка движка Piper:") => "Installing Piper runtime".to_owned(),
        _ => stage.to_owned(),
    }
}

fn duration_label(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        format!("{:02}:{:02}:{:02}", seconds / 3600, (seconds / 60) % 60, seconds % 60)
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

impl Studio {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        path: PathBuf,
        profile: Option<String>,
        icon: IconData,
    ) -> Self {
        let ctx = &cc.egui_ctx;
        platform::register_console(cc);
        setup(ctx);
        let recovery_error = audio::recover_interrupted_installs()
            .err()
            .map(|error| format!("Не удалось завершить очистку прошлой установки: {error:#}"))
            .unwrap_or_default();
        let config = Config::load(&path);
        let error = config
            .as_ref()
            .err()
            .map(|e| format!("{}  ({})", e, path.display()))
            .unwrap_or_default();
        let mut cfg = config.unwrap_or_default();
        if let Some(mode) = profile {
            cfg.profile(&mode);
        }
        let lang = cfg.lang(&platform::locale());
        apply_scripts(ctx, Scripts::of(&cfg, lang));
        let (tx, events) = mpsc::channel();

        // The native tray menu is shown by the OS on right-click.
        let menu = Menu::new();
        let open_item = MenuItem::new(lang.t("Открыть VRCLT", "Open VRCLT", "", ""), true, None);
        let settings_item = MenuItem::new(lang.t("Параметры", "Settings", "", ""), true, None);
        let start_item = MenuItem::new(lang.t("Начать перевод", "Start translation", "", ""), true, None);
        let stop_item = MenuItem::new(lang.t("Остановить перевод", "Stop translation", "", ""), true, None);
        let quit_item = MenuItem::new(lang.t("Выйти", "Quit", "", ""), true, None);
        let _ = menu.append(&open_item);
        let _ = menu.append(&settings_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&start_item);
        let _ = menu.append(&stop_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);

        let open_id = open_item.id().clone();
        let settings_id = settings_item.id().clone();
        let start_id = start_item.id().clone();
        let stop_id = stop_item.id().clone();
        let quit_id = quit_item.id().clone();
        let menu_notify = tx.clone();
        let menu_paint = ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let action = if event.id == open_id {
                Some(Action::Show)
            } else if event.id == settings_id {
                Some(Action::OpenSettings)
            } else if event.id == start_id {
                Some(Action::StartSession)
            } else if event.id == stop_id {
                Some(Action::StopSession)
            } else if event.id == quit_id {
                Some(Action::Quit)
            } else {
                None
            };
            if let Some(action) = action {
                let quitting = matches!(&action, Action::Quit);
                let _ = menu_notify.send(action);
                if !quitting {
                    menu_paint.send_viewport_cmd(ViewportCommand::Visible(true));
                    menu_paint.send_viewport_cmd(ViewportCommand::Focus);
                    platform::restore_console(&menu_paint);
                } else {
                    platform::wake_console(&menu_paint);
                }
            }
        }));

        let (notify, paint) = (tx.clone(), ctx.clone());
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            ) {
                let _ = notify.send(Action::Show);
                paint.send_viewport_cmd(ViewportCommand::Visible(true));
                paint.send_viewport_cmd(ViewportCommand::Focus);
                platform::restore_console(&paint);
            }
        }));
        let tray = tray_icon::Icon::from_rgba(icon.rgba, icon.width, icon.height)
            .ok()
            .and_then(|icon| {
                TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    // tray-icon 0.21.3 keeps the context menu on right-click by default.
                    .with_menu_on_left_click(false)
                    .with_icon(icon)
                    .with_tooltip("VRCLT")
                    .build()
                    .ok()
            });
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("async runtime");
        let overlay = subtitles::DesktopOverlay::load(&path);
        let mut app = Self {
            draft: cfg.clone(),
            cfg,
            path,
            page: Page::Live,
            lang,
            checks: Default::default(),
            osc_health: Default::default(),
            running: false,
            mic_muted: false,
            vr_system_redirect: None,
            vr_system_error: String::new(),
            pending_volume: None,
            rt,
            routes: [None, None],
            past_captions: Default::default(),
            conversation_cleared_at: None,
            echo: Arc::default(),
            provider_override: Arc::new(Mutex::new(None)),
            install_rx: None,
            install_progress_rx: None,
            install_progress: Default::default(),
            install_started_at: None,
            install_progress_sample_at: None,
            install_progress_sample_bytes: 0,
            install_speed_bytes_per_sec: 0.0,
            install_name: String::new(),
            install_status: recovery_error,
            piper_catalog: Vec::new(),
            piper_catalog_rx: None,
            piper_catalog_error: String::new(),
            events,
            tx,
            osc: None,
            chatbox: None,
            devices_rx: None,
            devices: Default::default(),
            devices_ready: false,
            load_error: !error.is_empty(),
            error,
            exiting: false,
            about: false,
            updates: Default::default(),
            updates_open: false,
            held: false,
            tray,
            overlay,
            vr: None,
            hotkeys: None,
        };
        app.discover(ctx);
        // Translation is deliberately not auto-started on application launch.
        // Keep the VR UI available; session activation is an explicit user action.
        if !app.load_error {
            app.start_vr(ctx);
        }
        app
    }
    fn discover(&mut self, ctx: &Context) {
        let (tx, rx) = mpsc::channel();
        self.devices_rx = Some(rx);
        self.checks.last_scan = Some(Instant::now());
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(audio::devices());
            ctx.request_repaint();
        });
    }
    fn cable(&self) -> Cable {
        if self.devices_ready {
            self.devices.cable()
        } else {
            Cable::Unknown
        }
    }
    fn setup_page(&mut self, n: usize) {
        if self.page == Page::Live {
            self.flush_volume();
            self.draft = self.cfg.clone();
        }
        self.page = Page::Setup(n);
    }
    fn volume(&self) -> i32 {
        self.pending_volume
            .map_or_else(|| self.cfg.voice_volume(), |(v, _)| v)
    }
    fn preview_volume(&mut self, volume: i32) {
        let volume = volume.clamp(0, 200);
        self.pending_volume = Some((volume, Instant::now()));
        if let Some(route) = &self.routes[0] {
            route.lane.set_voice_volume(volume);
        }
    }
    fn flush_volume(&mut self) {
        let Some((volume, _)) = self.pending_volume.take() else {
            return;
        };
        let mut cfg = self.cfg.clone();
        cfg.data["outbound"]["tts_gain"] = (f64::from(volume) / 100.).into();
        if self.save(cfg) {
            self.draft.data["outbound"]["tts_gain"] = self.cfg.data["outbound"]["tts_gain"].clone();
            self.update_vr();
        } else if let Some(route) = &self.routes[0] {
            route.lane.set_voice_volume(self.cfg.voice_volume());
        }
    }
    fn change_monitor(&mut self, name: String) {
        if name == self.cfg.s("/outbound/monitor_device") {
            return;
        }
        let mut cfg = self.cfg.clone();
        cfg.data["outbound"]["monitor_device"] = name.clone().into();
        if self.save(cfg) {
            self.draft.data["outbound"]["monitor_device"] = name.into();
            if self.cable() == Cable::Ready
                && let Some(route) = &mut self.routes[0]
            {
                route.set_monitor(&self.cfg);
            }
            self.update_vr();
        }
    }
    fn select_installed_voice(cfg: &mut Config, lang: Lang) {
        let provider = cfg.s("/tts/provider").to_owned();
        if !matches!(provider.as_str(), "kokoro" | "piper") {
            return;
        }
        let target = cfg.s("/outbound/target_language").to_owned();
        if target.is_empty() || target.eq_ignore_ascii_case("ru") {
            return;
        }
        let voice_path = if provider == "kokoro" {
            "/tts/kokoro_voice"
        } else {
            "/tts/piper_voice"
        };
        let language_path = if provider == "kokoro" {
            "/tts/kokoro_language"
        } else {
            "/tts/piper_language"
        };
        let current_voice = cfg.s(voice_path).to_owned();
        let available = crate::audio::local_tts::installed_voices_for_language(
            &provider,
            &target,
            lang,
        );
        if !available.iter().any(|voice| voice.id == current_voice)
            && let Some(voice) = available.first()
        {
            *cfg.data.pointer_mut(voice_path).unwrap() = voice.id.clone().into();
            *cfg.data.pointer_mut(language_path).unwrap() = voice.language.clone().into();
        }
    }

    fn save(&mut self, mut c: Config) -> bool {
        if self.load_error {
            return false;
        }
        Self::select_installed_voice(&mut c, self.lang);
        let translation_provider_changed =
            c.s("/translation/provider") != self.cfg.s("/translation/provider");
        match c.save(&self.path) {
            Ok(()) => {
                self.cfg = c;
                if translation_provider_changed {
                    *self.provider_override.lock() = None;
                }
                self.error.clear();
                true
            }
            Err(e) => {
                self.error = e.to_string();
                false
            }
        }
    }
    fn validate(c: &Config, l: Lang, cable: Cable) -> Result<(), (usize, String)> {
        if !c.b("/outbound/enabled")
            && !c.b("/inbound/enabled")
            && matches!(cable, Cable::Missing | Cable::Inactive)
        {
            return Err((
                0,
                l.t(
                    "통역 방향을 하나 이상 선택하세요.",
                    "Select at least one direction.",
                    "通訳の方向を選んでください。",
                    "请至少选择一个翻译方向。",
                )
                .into(),
            ));
        }
        if c.translation_active(true) && c.s("/inbound/process").is_empty() {
            return Err((
                0,
                l.t(
                    "자막을 받을 앱의 실행 파일 이름을 입력하세요.",
                    "Enter the app’s executable name.",
                    "対象アプリの実行ファイル名を入力してください。",
                    "请输入目标应用的可执行文件名。",
                )
                .into(),
            ));
        }
        if (c.translation_active(false) || c.translation_active(true))
            && c.s("/stt/provider") == "whisper"
            && !crate::audio::local_whisper::LocalWhisper::is_installed(
                crate::audio::local_whisper::Backend::from_setting(c.s("/stt/whisper_backend")),
            ).unwrap_or(false)
        {
            return Err((1, "Whisper не установлен. Открой «Сервисы» и нажми «Установить Whisper».".into()));
        }
        let mut voicekit_required = false;
        for inbound in [false, true] {
            if !c.translation_active(inbound) { continue; }
            let target_language = c.s(Config::target_path(inbound));
            let target_language_normalized = target_language.trim().to_ascii_lowercase();
            let target_base = target_language_normalized
                .split(['-', '_']).next().unwrap_or("");
            // Russian TTS is deliberately not offered by local Kokoro/Piper.
            let text_only = c.s("/app/mode") != "vrchat" && c.b("/outbound/text_only");
            let speaks = (if inbound {
                c.b("/inbound/play_audio")
            } else {
                !text_only && c.b("/outbound/voice_output")
            }) && target_base != "ru";
            let stt = c.s("/stt/provider");
            voicekit_required |= stt == "voicekit"
                || (speaks && c.s("/tts/provider") == "voicekit");
            let fixed_source_required =
                inbound && c.s("/translation/provider") == "argos" && stt != "whisper";
            if fixed_source_required {
                let source = c.s(Config::source_path(inbound));
                if !matches!(source, "ru" | "en") {
                    return Err((1, "Для локального Argos укажи исходный язык: русский или английский.".into()));
                }
            }
            if speaks && matches!(c.s("/tts/provider"), "kokoro" | "piper") {
                let (language, _voice, installed) = if c.s("/tts/provider") == "kokoro" {
                    let voice = c.s("/tts/kokoro_voice");
                    (c.s("/tts/kokoro_language"), voice, crate::audio::local_tts::kokoro_voice_installed(voice))
                } else {
                    let voice = c.s("/tts/piper_voice");
                    (c.s("/tts/piper_language"), voice, crate::audio::local_tts::piper_voice_installed_id(voice))
                };
                let voice_language_normalized = language.trim().to_ascii_lowercase();
                let voice_base = voice_language_normalized
                    .split(['-', '_']).next().unwrap_or("");
                if voice_base != target_base {
                    return Err((1, format!("Выбранный голос {} не подходит для языка перевода {}. Выбери голос для этого языка.", c.s("/tts/provider"), target_language)));
                }
                if !installed {
                    return Err((1, format!("Выбранный голос {} ещё не установлен. Установи его в разделе озвучки.", c.s("/tts/provider"))));
                }
            }
            if speaks
                && c.s("/tts/provider") == "voicekit"
                && !Config::voicekit_tts_supports(c.s(Config::target_path(inbound)))
            {
                return Err((1, "Voice Kit TTS не поддерживает выбранный язык. Выбери Kokoro, Piper или отключи озвучку.".into()));
            }
        }
        if voicekit_required && c.key("voicekit").is_empty() {
            return Err((1, format!("Voice Kit — {}", l.key_needed())));
        }
        Ok(())
    }
    fn save_session_settings(&mut self, cfg: Config) -> bool {
        let rebuild_vr = crate::vr::creation_settings_changed(&self.cfg, &cfg);
        if !self.save(cfg) {
            return false;
        }
        if rebuild_vr {
            self.vr.take();
        }
        true
    }
    fn persist_translation_provider(&mut self) {
        let Some(provider) = self.provider_override.lock().clone() else {
            return;
        };
        if provider == self.cfg.s("/translation/provider") {
            *self.provider_override.lock() = None;
            return;
        }
        let mut next = self.cfg.clone();
        next.data["translation"]["provider"] = provider.into();
        if self.save(next) {
            self.draft.data["translation"]["provider"] =
                self.cfg.data["translation"]["provider"].clone();
        }
    }
    fn retire_route(&mut self, i: usize) {
        if let Some(route) = self.routes[i].take() {
            let lane = route.lane.clone();
            drop(route);
            let mut transcript = lane.captions.lock();
            let past = &mut self.past_captions[i];
            past.extend(
                transcript
                    .history
                    .drain(..)
                    .map(|line| (line.started, line.caption)),
            );
            past.extend(transcript.pending.drain(..).map(|p| (p.started, p.caption)));
            past.drain(..past.len().saturating_sub(20));
        }
    }
    fn request_quit(&mut self, ctx: &Context) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        self.stop();
        crate::platform::terminate_child_processes();
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    fn stop(&mut self) {
        self.persist_translation_provider();
        for i in 0..2 {
            self.retire_route(i);
        }
        if let Some(t) = self.osc.take() {
            t.abort();
        }
        self.hotkeys.take();
        self.chatbox.take();
        self.held = false;
        self.osc_health = Arc::default();
        self.running = false;
        self.update_vr();
    }
    fn start(&mut self, ctx: &Context) {
        self.vr_system_redirect = None;
        self.vr_system_error.clear();
        self.update_vr();
        if let Err((n, e)) = Self::validate(&self.cfg, self.lang, self.cable()) {
            self.start_vr(ctx);
            self.setup_page(n);
            self.error = e.clone();
            if n == 1 {
                self.vr_system_error = e.chars().take(120).collect();
                self.vr_system_redirect = Some(
                    crate::vr::settings_page_for_issue(&e, &self.cfg),
                );
                self.update_vr();
            }
            return;
        }
        self.stop();
        self.echo = Arc::default();
        self.running = true;
        for i in 0..2 {
            if i == 0 && !self.devices_ready && self.devices_rx.is_some() {
                continue;
            }
            self.route(i, ctx);
        }
        if self.cfg.b("/control/enabled") {
            self.osc = Some(self.rt.spawn(osc::listen(
                self.osc_health.clone(),
                self.cfg.clone(),
                self.tx.clone(),
                ctx.clone(),
            )));
        }
        self.hotkeys = crate::hotkeys::Hotkeys::start(&self.cfg, self.tx.clone(), ctx.clone());
        self.start_vr(ctx);
    }
    fn start_vr(&mut self, ctx: &Context) {
        if self.vr.is_some() {
            self.update_vr();
            return;
        }
        self.vr = crate::vr::Vr::start(self.vr_view(), self.tx.clone(), ctx.clone());
    }
    fn vr_view(&self) -> crate::vr::View {
        let installing = self.install_rx.is_some();
        let install_status = if installing {
            let progress = &self.install_progress;
            let stage = install_stage_label(&progress.stage, self.lang);
            match progress.total {
                Some(total) if total > 0 => format!(
                    "{} · {}%",
                    stage,
                    (progress.downloaded.saturating_mul(100) / total).min(100)
                ),
                _ => stage,
            }
        } else {
            self.install_status.clone()
        };
        crate::vr::View {
            cfg: self.cfg.clone(),
            cable: self.cable(),
            outputs: self.devices.outputs.clone(),
            routes: self
                .routes
                .each_ref()
                .map(|r| r.as_ref().map(|r| r.lane.clone())),
            running: self.running,
            mic_muted: self.mic_muted,
            tts_voices: crate::audio::local_tts::installed_voices_for_language(
                self.cfg.s("/tts/provider"),
                self.cfg.s("/outbound/target_language"),
                self.lang,
            ),
            installing,
            install_name: self.install_name.clone(),
            install_status,
            system_redirect: self.vr_system_redirect,
            system_error: self.vr_system_error.clone(),
        }
    }
    fn route(&mut self, i: usize, ctx: &Context) {
        self.flush_volume();
        let inbound = i == 1;
        self.retire_route(i);
        let mut captions = None;
        if !inbound {
            if self.running
                && self.cfg.b("/outbound/enabled")
                && self.cfg.b("/outbound/chatbox")
            {
                let mut chat_cfg = self.cfg.clone();
                let text_only = self.cfg.s("/app/mode") != "vrchat"
                    && self.cfg.b("/outbound/text_only");
                chat_cfg.data["outbound"]["text_only"] = text_only.into();
                let chat = self
                    .chatbox
                    .get_or_insert_with(|| osc::Chatbox::start(self.rt.handle(), &chat_cfg));
                chat.sync(&chat_cfg, self.lang);
                captions = Some(chat.captions.clone());
            } else {
                self.chatbox.take();
            }
        }
        if self.running
            && let Some(route) =
                crate::runtime::AudioRoute::select(&self.cfg, inbound, self.held, &self.devices)
        {
            self.routes[i] = Some(Route::start(
                &self.rt,
                self.cfg.clone(),
                inbound,
                route,
                ctx.clone(),
                self.echo.clone(),
                captions,
                self.provider_override.clone(),
                self.mic_muted,
            ));
        }
        self.update_vr();
    }
    fn update_vr(&self) {
        if let Some(vr) = &self.vr {
            vr.update(self.vr_view());
        }
    }
    fn change_lane(&mut self, i: usize, path: &str, value: serde_json::Value, ctx: &Context) {
        let mut cfg = self.cfg.clone();
        if let Some(v) = cfg.data.pointer_mut(path) {
            if *v == value {
                return;
            }
            *v = value.clone();
        }
        if self.save(cfg) {
            self.vr_system_error.clear();
            if self.page != Page::Live {
                if let Some(draft) = self.draft.data.pointer_mut(path) {
                    *draft = self.cfg.data.pointer(path).unwrap().clone();
                }
                for key in [
                    "/tts/kokoro_voice",
                    "/tts/kokoro_language",
                    "/tts/piper_voice",
                    "/tts/piper_language",
                ] {
                    if let Some(draft) = self.draft.data.pointer_mut(key) {
                        *draft = self.cfg.data.pointer(key).unwrap().clone();
                    }
                }
            }
            self.route(i, ctx);
        }
    }
    fn set_microphone_muted(&mut self, muted: bool) {
        if self.mic_muted == muted {
            return;
        }
        self.mic_muted = muted;
        if let Some(route) = &self.routes[0] {
            route.lane.set_microphone_muted(muted);
        }
        self.update_vr();
    }
    fn microphone_mute_button(&mut self, ui: &mut Ui) {
        let muted = self.mic_muted;
        let tooltip = if muted {
            self.lang.t("Включить микрофон", "Unmute microphone", "マイクをオン", "打开麦克风")
        } else {
            self.lang.t("Выключить микрофон", "Mute microphone", "マイクをミュート", "静音麦克风")
        };
        let (rect, response) = ui.allocate_exact_size(vec2(34., 30.), Sense::click());
        let background = if muted { SOFT } else { PAPER };
        let border = if muted { ALERT } else { LINE };
        let icon = if muted { ALERT } else { SKY };
        let painter = ui.painter();
        painter.rect_filled(rect, 7., background);
        painter.rect_stroke(
            rect,
            7.,
            Stroke::new(1., border),
            StrokeKind::Outside,
        );

        let center = rect.center();
        painter.rect_filled(
            Rect::from_center_size(pos2(center.x, center.y - 3.), vec2(7., 13.)),
            3.5,
            icon,
        );
        let arc = [
            pos2(center.x - 8., center.y - 1.),
            pos2(center.x - 7., center.y + 3.),
            pos2(center.x - 4., center.y + 6.),
            pos2(center.x, center.y + 7.),
            pos2(center.x + 4., center.y + 6.),
            pos2(center.x + 7., center.y + 3.),
            pos2(center.x + 8., center.y - 1.),
        ];
        for segment in arc.windows(2) {
            painter.line_segment([segment[0], segment[1]], Stroke::new(1.8, icon));
        }
        painter.line_segment(
            [pos2(center.x, center.y + 7.), pos2(center.x, center.y + 10.)],
            Stroke::new(1.8, icon),
        );
        painter.line_segment(
            [pos2(center.x - 4., center.y + 10.), pos2(center.x + 4., center.y + 10.)],
            Stroke::new(1.8, icon),
        );
        if muted {
            painter.line_segment(
                [pos2(center.x - 10., center.y - 10.), pos2(center.x + 10., center.y + 10.)],
                Stroke::new(2.2, ALERT),
            );
        }

        if response.on_hover_text(tooltip).clicked() {
            self.set_microphone_muted(!muted);
        }
    }
    fn set_system_setting(&mut self, path: &'static str, value: serde_json::Value, ctx: &Context) {
        let mut cfg = self.cfg.clone();
        let Some(current) = cfg.data.pointer_mut(path) else {
            return;
        };
        if *current == value {
            return;
        }
        *current = value;
        if self.save(cfg) {
            self.vr_system_error.clear();
            if self.page != Page::Live {
                for key in [
                    path,
                    "/tts/kokoro_voice",
                    "/tts/kokoro_language",
                    "/tts/piper_voice",
                    "/tts/piper_language",
                ] {
                    if let Some(draft) = self.draft.data.pointer_mut(key) {
                        *draft = self.cfg.data.pointer(key).unwrap().clone();
                    }
                }
            }
            for i in 0..2 {
                self.route(i, ctx);
            }
        }
    }
    fn set_tts_voice(&mut self, voice: String, language: String, ctx: &Context) {
        let provider = self.cfg.s("/tts/provider");
        let (voice_path, language_path) = match provider {
            "kokoro" => ("/tts/kokoro_voice", "/tts/kokoro_language"),
            "piper" => ("/tts/piper_voice", "/tts/piper_language"),
            _ => return,
        };
        let mut cfg = self.cfg.clone();
        *cfg.data.pointer_mut(voice_path).unwrap() = voice.into();
        *cfg.data.pointer_mut(language_path).unwrap() = language.into();
        if self.save(cfg) {
            self.vr_system_error.clear();
            if self.page != Page::Live {
                for key in [voice_path, language_path] {
                    *self.draft.data.pointer_mut(key).unwrap() =
                        self.cfg.data.pointer(key).unwrap().clone();
                }
            }
            for i in 0..2 {
                self.route(i, ctx);
            }
        }
    }
    fn toggle_filter_option(&mut self, inbound: bool) {
        let path = Config::speech_filter_path(inbound);
        let mut cfg = self.cfg.clone();
        let enabled = !cfg.b(path);
        *cfg.data.pointer_mut(path).unwrap() = enabled.into();
        if self.save(cfg) {
            if let Some(draft) = self.draft.data.pointer_mut(path) {
                *draft = enabled.into();
            }
            if let Some(route) = &self.routes[usize::from(inbound)] {
                route.lane.speech_filter.store(enabled, std::sync::atomic::Ordering::Relaxed);
            }
            self.update_vr();
        }
    }
    fn set_interface_language(&mut self, code: &str) {
        let mut cfg = self.cfg.clone();
        cfg.data["ui"]["lang"] = code.into();
        if self.save(cfg) {
            self.lang = Lang::new(code);
            self.draft.data["ui"]["lang"] = code.into();
            self.update_vr();
        }
    }
    fn finish_setup(&mut self, ctx: &Context) {
        Self::select_installed_voice(&mut self.draft, self.lang);
        if let Err((n, e)) = Self::validate(&self.draft, self.lang, self.cable()) {
            self.error = e;
            self.page = Page::Setup(n);
            return;
        }
        self.draft.data["meta"]["setup_done"] = true.into();
        if self.save_session_settings(self.draft.clone()) {
            self.page = Page::Live;
            self.start(ctx);
        }
    }
    fn title(&mut self, ctx: &Context) {
        TopBottomPanel::top("window-header")
            .exact_height(49.)
            .frame(
                Frame::new()
                    .fill(INK)
                    .inner_margin(Margin::symmetric(18, 0)),
            )
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let drag = ui.interact(full, Id::new("move-window"), Sense::click_and_drag());
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(
                        !ctx.input(|i| i.viewport().maximized.unwrap_or(false)),
                    ));
                } else if drag.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                ui.horizontal_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(29., 29.), Sense::hover());
                    mark(ui.painter(), r.left_top(), 28.);
                    if ui
                        .add(Button::new(bold("VRCLT", 23.).color(TEXT)).frame(false))
                        .on_hover_text("VRCLT / Licenses")
                        .clicked()
                    {
                        self.about = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        for (id, label) in [
                            (0, self.lang.t("닫기", "Close", "閉じる", "关闭")),
                            (
                                1,
                                self.lang.t(
                                    "최대화 / 복원",
                                    "Maximize / restore",
                                    "最大化 / 復元",
                                    "最大化 / 还原",
                                ),
                            ),
                            (2, self.lang.t("최소화", "Minimize", "最小化", "最小化")),
                        ] {
                            let (r, response) =
                                ui.allocate_exact_size(vec2(32., 29.), Sense::click());
                            let p = ui.painter();
                            if response.hovered() {
                                p.rect_filled(r, 4, NAV);
                            }
                            let c = r.center();
                            let stroke = Stroke::new(1.4_f32, TEXT);
                            match id {
                                0 => {
                                    p.line_segment([c - vec2(4., 4.), c + vec2(4., 4.)], stroke);
                                    p.line_segment([c + vec2(-4., 4.), c + vec2(4., -4.)], stroke);
                                }
                                1 => {
                                    p.rect_stroke(
                                        Rect::from_center_size(c, vec2(10., 9.)),
                                        0,
                                        stroke,
                                        StrokeKind::Inside,
                                    );
                                }
                                _ => {
                                    p.line_segment([c + vec2(-5., 2.), c + vec2(5., 2.)], stroke);
                                }
                            }
                            if response.on_hover_text(label).clicked() {
                                ctx.send_viewport_cmd(match id {
                                    0 => ViewportCommand::Close,
                                    1 => ViewportCommand::Maximized(!max),
                                    _ => ViewportCommand::Minimized(true),
                                });
                            }
                        }
                    });
                });
            });
    }
    fn footer(&mut self, ctx: &Context) {
        let l = self.lang;
        let height = if ctx.screen_rect().height() < 620. {
            52.
        } else {
            64.
        };
        TopBottomPanel::bottom("statusbar")
            .exact_height(height)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(CANVAS)
                    .inner_margin(Margin::symmetric(26, 0)),
            )
            .show(ctx, |ui| {
                let row = ui.max_rect();
                ui.painter()
                    .hline(row.x_range(), row.top(), Stroke::new(1_f32, LINE));
                ui.horizontal_centered(|ui| {
                    let color = if self.running { MINT } else { MUTE };
                    let (r, _) = ui.allocate_exact_size(vec2(9., 9.), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, color);
                    ui.label(
                        RichText::new(if self.running {
                            l.t("통역 실행 중", "Session running", "通訳中", "翻译中")
                        } else {
                            l.t("대기 중", "Standby", "待機中", "待机")
                        })
                        .color(color)
                        .size(13.),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().interact_size.y = 36.;
                        ui.spacing_mut().item_spacing.x = 14.;
                        ui.spacing_mut().button_padding = vec2(12., 6.);
                        let widgets = &mut ui.visuals_mut().widgets;
                        widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                        widgets.inactive.bg_stroke = Stroke::NONE;
                        widgets.hovered.weak_bg_fill = NAV;
                        widgets.open.weak_bg_fill = NAV;
                        if ui
                            .add(
                                Button::new(l.t("종료", "Quit", "終了", "退出"))
                                    .min_size(vec2(66., 36.))
                                    .corner_radius(6),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.request_quit(ctx);
                        }
                        let (rule, _) = ui.allocate_exact_size(vec2(1., 16.), Sense::hover());
                        ui.painter().vline(
                            rule.center().x,
                            rule.y_range(),
                            Stroke::new(1_f32, LINE),
                        );
                        ComboBox::from_id_salt("ui-language")
                            .width(108.)
                            .icon(|ui, rect, visuals, is_open, _| {
                                let c = rect.center();
                                let dy = if is_open { -2. } else { 2. };
                                ui.painter().add(Shape::line(
                                    vec![c + vec2(-4., dy), c - vec2(0., dy), c + vec2(4., dy)],
                                    Stroke::new(1.4_f32, visuals.fg_stroke.color),
                                ));
                            })
                            .selected_text(named(lang_name_for(l.code(), l)))
                            .show_ui(ui, |ui| {
                                ui.set_min_width(126.);
                                for code in Lang::CODES {
                                    if ui
                                        .selectable_label(
                                            Lang::new(code) == l,
                                            named(lang_name_for(code, l)),
                                        )
                                        .clicked()
                                    {
                                        self.set_interface_language(code);
                                    }
                                }
                            })
                            .response
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(l.interface_language());
                        let label = match &self.updates.status {
                            crate::update::Status::Ready(version, _) => format!("v{version}  ↑"),
                            _ => l.t("업데이트", "Updates", "更新", "更新").to_owned(),
                        };
                        if ui.button(label).clicked() {
                            self.updates_open = true;
                        }
                    });
                });
            });
    }
    fn setup_view(&mut self, ui: &mut Ui, n: usize, ctx: &Context) {
        let l = self.lang;
        ui.horizontal(|ui| {
            if ui
                .button(l.t("← 콘솔", "← Console", "← コンソール", "← 控制台"))
                .clicked()
            {
                self.page = Page::Live;
                self.error.clear();
            }
            ui.separator();
            for i in 0..3 {
                if ui.selectable_label(i == n, l.step(i)).clicked() {
                    self.page = Page::Setup(i);
                }
            }
        });
        ui.add_space(12.);
        ui.label(bold(l.step(n), 25.));
        ui.add_space(4.);
        match n {
            0 => self.profile_form(ui),
            1 => self.engine_form(ui, ctx),
            _ => self.audio_form(ui, ctx),
        }
        ui.add_space(10.);
        ui.horizontal(|ui| {
            if primary(
                ui,
                if self.running {
                    l.apply_changes()
                } else {
                    l.t(
                        "저장하고 통역 시작",
                        "Save and start",
                        "保存して通訳開始",
                        "保存并开始翻译",
                    )
                },
            )
            .clicked()
            {
                self.finish_setup(ctx);
            }
            if !self.running
                && ui
                    .button(l.t("설정만 저장", "Save settings", "設定のみ保存", "仅保存设置"))
                    .clicked()
            {
                Self::select_installed_voice(&mut self.draft, self.lang);
                if self.save(self.draft.clone()) {
                    self.draft = self.cfg.clone();
                    self.page = Page::Live;
                }
            }
        });
    }
    fn profile_form(&mut self, ui: &mut Ui) {
        let l = self.lang;
        hint(
            ui,
            l.t(
                "선택한 앱의 음성으로 상대방 자막을 만듭니다.",
                "Captions use audio from the app you select.",
                "選んだアプリの音声から相手の字幕を作成します。",
                "使用所选应用的音频生成对方字幕。",
            ),
        );
        for (key, name, desc) in [
            (
                "vrchat",
                "VRChat",
                l.t(
                    "번역 음성, 상대방 자막, OSC 챗박스",
                    "Voice translation, captions and OSC chatbox",
                    "翻訳音声、字幕、OSC チャットボックス",
                    "语音翻译、字幕和 OSC 聊天框",
                ),
            ),
            (
                "discord",
                "Discord",
                l.t(
                    "음성 채널에서 번역 음성과 자막 사용",
                    "Translate voice and read captions in calls",
                    "通話の音声を翻訳して字幕を表示",
                    "在语音通话中使用语音翻译和字幕",
                ),
            ),
            (
                "custom",
                l.t("다른 앱", "Another app", "その他のアプリ", "其他应用"),
                l.t(
                    "실행 파일 이름으로 캡처할 앱 지정",
                    "Choose a capture target by executable name",
                    "実行ファイル名で対象を指定",
                    "通过可执行文件名指定应用",
                ),
            ),
        ] {
            if choice(ui, key, name, desc, self.draft.s("/app/mode") == key) {
                self.draft.profile(key);
            }
        }
        if self.draft.s("/app/mode") == "custom" {
            self.edit(
                ui,
                "/inbound/process",
                l.t(
                    "실행 파일 이름",
                    "Executable name",
                    "実行ファイル名",
                    "可执行文件名",
                ),
            );
            self.draft.data["app"]["profiles"]["custom"]["process"] =
                self.draft.data["inbound"]["process"].clone();
        }
        ui.add_space(5.);
        ui.horizontal(|ui| {
            self.check(ui, "/outbound/enabled", l.out());
            self.check(ui, "/inbound/enabled", l.incoming());
        });
    }
    fn whisper_model_controls(&mut self, ui: &mut Ui) {
        use crate::audio::local_whisper::{Backend, LocalWhisper};

        let lang = self.lang;
        let mut selected = self.draft.s("/stt/whisper_backend").to_owned();
        let busy = self.running || self.install_rx.is_some();

        ui.horizontal(|ui| {
            ComboBox::from_id_salt("whisper-backend")
                .selected_text(if selected == "cuda" { "NVIDIA CUDA" } else { "CPU" })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut selected, "cpu".into(), "CPU");
                    ui.selectable_value(&mut selected, "cuda".into(), "NVIDIA CUDA");
                });
        });
        self.draft.data["stt"]["whisper_backend"] = selected.into();

        let cpu_installed = LocalWhisper::is_installed(Backend::Cpu).unwrap_or(false);
        let cuda_installed = LocalWhisper::is_installed(Backend::Cuda).unwrap_or(false);

        ui.horizontal_wrapped(|ui| {
            ui.label(if cpu_installed {
                lang.t("CPU · установлен", "CPU · installed", "", "")
            } else {
                lang.t("CPU · не установлен", "CPU · not installed", "", "")
            });
            let action = if cpu_installed {
                lang.t("Удалить CPU", "Remove CPU", "", "")
            } else {
                lang.t("Установить CPU", "Install CPU", "", "")
            };
            if ui.add_enabled(!busy, Button::new(action)).clicked() {
                if cpu_installed {
                    match LocalWhisper::uninstall_backend(Backend::Cpu) {
                        Ok(()) => self.install_status.clear(),
                        Err(error) => self.install_status = format!("{}: {error:#}", lang.t("Ошибка", "Error", "", "")),
                    }
                } else {
                    self.begin_whisper_install(Backend::Cpu);
                }
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(if cuda_installed {
                lang.t("CUDA · установлена", "CUDA · installed", "", "")
            } else {
                lang.t("CUDA · не установлена", "CUDA · not installed", "", "")
            });
            let action = if cuda_installed {
                lang.t("Удалить CUDA", "Remove CUDA", "", "")
            } else {
                lang.t("Установить CUDA · 702 МБ", "Install CUDA · 702 MB", "", "")
            };
            if ui.add_enabled(!busy, Button::new(action)).clicked() {
                if cuda_installed {
                    match LocalWhisper::uninstall_backend(Backend::Cuda) {
                        Ok(()) => self.install_status.clear(),
                        Err(error) => self.install_status = format!("{}: {error:#}", lang.t("Ошибка", "Error", "", "")),
                    }
                } else {
                    self.begin_whisper_install(Backend::Cuda);
                }
            }
        });
    }

    fn install_progress_ui(&self, ui: &mut Ui, ctx: &Context) {
        let Some(started) = self.install_started_at else {
            return;
        };
        let progress = &self.install_progress;
        let lang = self.lang;
        let stage = if progress.stage.is_empty() {
            format!("{} {}", lang.t("Установка", "Installing", "", ""), self.install_name)
        } else {
            install_stage_label(&progress.stage, lang)
        };
        let elapsed = started.elapsed();
        let elapsed_label = duration_label(elapsed);

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(Spinner::new());
                ui.label(bold(&stage, 16.));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!(
                        "{} {elapsed_label}",
                        lang.t("Прошло", "Elapsed", "", "")
                    )).color(MUTE));
                });
            });
            if let Some(total) = progress.total.filter(|value| *value > 0) {
                let ratio = (progress.downloaded as f64 / total as f64).clamp(0.0, 1.0) as f32;
                let downloaded = progress.downloaded as f64 / 1_048_576.0;
                let total_mb = total as f64 / 1_048_576.0;
                let unit = if lang == Lang::Ru { "МБ" } else { "MB" };
                ui.add(
                    ProgressBar::new(ratio)
                        .show_percentage()
                        .text(format!("{downloaded:.1} / {total_mb:.1} {unit}")),
                );
                ui.horizontal_wrapped(|ui| {
                    if self.install_speed_bytes_per_sec > 0.0 {
                        let speed = self.install_speed_bytes_per_sec / 1_048_576.0;
                        let unit = if lang == Lang::Ru { "МБ/с" } else { "MB/s" };
                        ui.label(RichText::new(format!(
                            "{}: {speed:.1} {unit}",
                            lang.t("Скорость", "Speed", "", "")
                        )).color(MUTE));
                        let remaining = (total.saturating_sub(progress.downloaded)) as f64
                            / self.install_speed_bytes_per_sec;
                        ui.label(RichText::new(format!(
                            "{}: {}",
                            lang.t("Осталось", "Remaining", "", ""),
                            duration_label(Duration::from_secs_f64(remaining.min(86_400.0)))
                        )).color(MUTE));
                    } else {
                        ui.label(RichText::new(lang.t(
                            "Получение данных...",
                            "Receiving data...",
                            "",
                            ""
                        )).color(MUTE));
                    }
                });
            } else {
                ui.add(ProgressBar::new(0.35).animate(true));
                hint(ui, lang.t(
                    "Первая установка загружает Python-библиотеки и ONNX Runtime. На этом этапе процент недоступен; установка продолжает работать.",
                    "First-time setup installs Python packages and ONNX Runtime. A percentage is unavailable during this step; installation is still running.",
                    "",
                    ""
                ));
            }
        });
        ctx.request_repaint_after(Duration::from_millis(120));
    }

    fn begin_install<F, Fut>(&mut self, name: &str, install: F)
    where
        F: FnOnce(Sender<crate::audio::install::InstallProgress>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        if self.install_rx.is_some() {
            return;
        }
        let (result_tx, result_rx) = mpsc::channel::<std::result::Result<(), String>>();
        let (progress_tx, progress_rx) = mpsc::channel::<crate::audio::install::InstallProgress>();
        self.install_rx = Some(result_rx);
        self.install_progress_rx = Some(progress_rx);
        self.install_progress = Default::default();
        self.install_started_at = Some(Instant::now());
        self.install_progress_sample_at = Some(Instant::now());
        self.install_progress_sample_bytes = 0;
        self.install_speed_bytes_per_sec = 0.0;
        self.install_name = name.to_owned();
        self.install_status.clear();

        self.rt.spawn(async move {
            let result = install(progress_tx).await.map_err(|error| format!("{error:#}"));
            let _ = result_tx.send(result);
        });
    }

    fn begin_whisper_install(&mut self, backend: crate::audio::local_whisper::Backend) {
        self.begin_install(
            match backend {
                crate::audio::local_whisper::Backend::Cpu => "Whisper CPU",
                crate::audio::local_whisper::Backend::Cuda => "Whisper CUDA",
            },
            move |progress| async move {
                crate::audio::local_whisper::LocalWhisper::install(backend, Some(progress)).await
            },
        );
    }

    fn begin_kokoro_install(&mut self, voice: String) {
        self.begin_install("Kokoro", move |progress| async move {
            crate::audio::local_tts::install_kokoro_voice(&voice, Some(progress)).await
        });
    }

    fn begin_piper_install(&mut self, voice: crate::audio::local_tts::PiperVoiceInfo) {
        self.begin_install("Piper", move |progress| async move {
            crate::audio::local_tts::install_piper_voice(&voice, Some(progress)).await
        });
    }

    fn begin_piper_catalog_load(&mut self) {
        if self.piper_catalog_rx.is_some() || !self.piper_catalog.is_empty() || !self.piper_catalog_error.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.piper_catalog_rx = Some(rx);
        self.piper_catalog_error.clear();
        self.rt.spawn(async move {
            let result = crate::audio::local_tts::load_piper_catalog()
                .await
                .map_err(|error| format!("{error:#}"));
            let _ = tx.send(result);
        });
    }

    fn kokoro_tts_controls(&mut self, ui: &mut Ui) {
        use crate::audio::local_tts::{self, KOKORO_VOICES};

        let lang = self.lang;
        let languages = local_tts::kokoro_languages(lang);
        let mut language = self.draft.s("/tts/kokoro_language").to_owned();
        if !languages.iter().any(|(code, _)| *code == language.as_str()) {
            language = "en-US".to_owned();
        }
        let previous_voice = self.draft.s("/tts/kokoro_voice").to_owned();
        let mut voice = previous_voice.clone();
        let voices = KOKORO_VOICES.iter()
            .filter(|item| item.language_code == language)
            .collect::<Vec<_>>();
        if !voices.iter().any(|item| item.id == voice) {
            voice = voices.first().map(|item| item.id.to_string()).unwrap_or_default();
        }

        let busy = self.install_rx.is_some() || self.running;
        ui.horizontal(|ui| {
            ui.label(lang.t("Язык", "Language", "", ""));
            ui.add_enabled_ui(!busy, |ui| {
                ComboBox::from_id_salt("kokoro-language")
                    .selected_text(languages.iter()
                        .find(|(code, _)| *code == language.as_str())
                        .map(|(code, name)| {
                            let installed = KOKORO_VOICES.iter().any(|voice| {
                                voice.language_code == *code && local_tts::kokoro_voice_installed(voice.id)
                            });
                            format!("{} · {}", name, if installed { "✓ Скачан" } else { "↓ Не скачан" })
                        })
                        .unwrap_or_else(|| "Английский (США)".to_owned()))
                    .show_ui(ui, |ui| {
                        for (code, name) in &languages {
                            let installed = KOKORO_VOICES.iter().any(|voice| {
                                voice.language_code == *code && local_tts::kokoro_voice_installed(voice.id)
                            });
                            let state = if installed {
                                "✓ Скачан"
                            } else {
                                "↓ Не скачан"
                            };
                            let label = format!("{name} · {state}");
                            ui.selectable_value(&mut language, (*code).to_owned(), label);
                        }
                    });
            });
        });

        let voices = KOKORO_VOICES.iter()
            .filter(|item| item.language_code == language)
            .collect::<Vec<_>>();
        if !voices.iter().any(|item| item.id == voice) {
            voice = voices.first().map(|item| item.id.to_string()).unwrap_or_default();
        }
        ui.horizontal(|ui| {
            ui.label(lang.t("Голос", "Voice", "", ""));
            ui.add_enabled_ui(!busy, |ui| {
                ComboBox::from_id_salt("kokoro-voice")
                    .selected_text(
                        voices
                            .iter()
                            .find(|item| item.id == voice)
                            .map(|item| {
                                let name = if lang == Lang::Ru {
                                    item.voice_name_ru
                                } else {
                                    item.voice_name
                                };
                                let state = if local_tts::kokoro_voice_installed(item.id) {
                                    "✓ Скачан"
                                } else {
                                    "↓ Не скачан"
                                };
                                format!("{name} · {state}")
                            })
                            .unwrap_or_else(|| "—".into()),
                    )
                    .show_ui(ui, |ui| {
                        for item in &voices {
                            let name = if lang == Lang::Ru {
                                item.voice_name_ru
                            } else {
                                item.voice_name
                            };
                            let state = if local_tts::kokoro_voice_installed(item.id) {
                                "✓ Скачан"
                            } else {
                                "↓ Не скачан"
                            };
                            let label = format!("{name} · {state}");
                            ui.selectable_value(&mut voice, item.id.to_owned(), label);
                        }
                    });
            });
        });
        self.draft.data["tts"]["kokoro_language"] = language.clone().into();
        self.draft.data["tts"]["kokoro_voice"] = voice.clone().into();
        if voice != previous_voice {
            self.install_status.clear();
        }

        let installed = local_tts::kokoro_voice_installed(&voice);
        ui.horizontal_wrapped(|ui| {
            ui.label(if installed {
                lang.t("Установлен", "Installed", "", "")
            } else {
                lang.t("Не установлен", "Not installed", "", "")
            });
            if ui.add_enabled(!busy && !voice.is_empty(), Button::new(if installed {
                lang.t("Удалить голос", "Remove voice", "", "")
            } else {
                lang.t("Установить выбранный голос", "Install selected voice", "", "")
            })).clicked() {
                if installed {
                    match local_tts::remove_kokoro_voice(&voice) {
                        Ok(()) => self.install_status.clear(),
                        Err(error) => self.install_status = format!("{}: {error:#}", lang.t("Ошибка", "Error", "", "")),
                    }
                } else {
                    self.begin_kokoro_install(voice.clone());
                }
            }
        });
    }

    fn piper_tts_controls(&mut self, ui: &mut Ui, ctx: &Context) {
        use crate::audio::local_tts::{self, PiperVoiceInfo};

        let lang = self.lang;
        if self.piper_catalog.is_empty() && self.piper_catalog_error.is_empty() {
            self.begin_piper_catalog_load();
        }
        let catalog_result = self.piper_catalog_rx.as_ref().map(|rx| rx.try_recv());
        if let Some(result) = catalog_result {
            match result {
                Ok(Ok(voices)) => {
                    self.piper_catalog = voices;
                    self.piper_catalog_rx = None;
                }
                Ok(Err(error)) => {
                    self.piper_catalog_error = error;
                    self.piper_catalog_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.piper_catalog_error = lang.t(
                        "Не удалось получить каталог голосов Piper.",
                        "Could not load the Piper voice catalogue.",
                        "",
                        ""
                    ).into();
                    self.piper_catalog_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.horizontal(|ui| {
                        ui.add(Spinner::new());
                        ui.label(lang.t("Загрузка каталога голосов...", "Loading voice catalogue...", "", ""));
                    });
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
            }
        }

        if self.piper_catalog.is_empty() {
            if !self.piper_catalog_error.is_empty() {
                ui.colored_label(ALERT, &self.piper_catalog_error);
                if ui.button(lang.t("Повторить", "Retry", "", "")).clicked() {
                    self.piper_catalog_error.clear();
                    self.begin_piper_catalog_load();
                }
            }
            return;
        }

        let languages = self.piper_catalog.iter()
            .map(|voice| (voice.language_code.clone(), voice.language_label(lang)))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut language = self.draft.s("/tts/piper_language").to_owned();
        if !languages.contains_key(&language) {
            language = languages.keys().next().cloned().unwrap_or_default();
        }
        let mut available = self.piper_catalog.iter()
            .filter(|voice| voice.language_code == language)
            .cloned()
            .collect::<Vec<PiperVoiceInfo>>();
        available.sort_by(|a, b| {
            a.label(lang).cmp(&b.label(lang))
        });
        let previous_voice_id = self.draft.s("/tts/piper_voice").to_owned();
        let mut voice_id = previous_voice_id.clone();
        if !available.iter().any(|voice| voice.id == voice_id) {
            voice_id = available.first().map(|voice| voice.id.clone()).unwrap_or_default();
        }

        let busy = self.running || self.install_rx.is_some();
        ui.horizontal(|ui| {
            ui.label(lang.t("Язык", "Language", "", ""));
            ui.add_enabled_ui(!busy, |ui| {
                let selected_name = languages.get(&language)
                    .map(String::as_str)
                    .unwrap_or("—");
                let selected_installed = self.piper_catalog.iter().any(|voice| {
                    voice.language_code == language && local_tts::piper_voice_installed(voice)
                });
                ComboBox::from_id_salt("piper-language")
                    .selected_text(format!(
                        "{} · {}",
                        selected_name,
                        if selected_installed {
                            "✓ Скачан"
                        } else {
                            "↓ Не скачан"
                        }
                    ))
                    .show_ui(ui, |ui| {
                        for (code, name) in &languages {
                            let installed = self.piper_catalog.iter().any(|voice| {
                                voice.language_code == *code && local_tts::piper_voice_installed(voice)
                            });
                            let state = if installed {
                                "✓ Скачан"
                            } else {
                                "↓ Не скачан"
                            };
                            let label = format!("{name} · {state}");
                            ui.selectable_value(&mut language, code.clone(), label);
                        }
                    });
            });
        });

        available = self.piper_catalog.iter()
            .filter(|voice| voice.language_code == language)
            .cloned()
            .collect();
        available.sort_by(|a, b| a.label(lang).cmp(&b.label(lang)));
        if !available.iter().any(|voice| voice.id == voice_id) {
            voice_id = available.first().map(|voice| voice.id.clone()).unwrap_or_default();
        }
        ui.horizontal(|ui| {
            ui.label(lang.t("Голос", "Voice", "", ""));
            ui.add_enabled_ui(!busy, |ui| {
                let selected = available.iter()
                    .find(|voice| voice.id == voice_id)
                    .map(|voice| {
                        let state = if local_tts::piper_voice_installed(voice) {
                            "✓ Скачан"
                        } else {
                            "↓ Не скачан"
                        };
                        format!("{} · {state}", voice.label(lang))
                    })
                    .unwrap_or_else(|| "—".into());
                ComboBox::from_id_salt("piper-voice")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for item in &available {
                            let state = if local_tts::piper_voice_installed(item) {
                                "✓ Скачан"
                            } else {
                                "↓ Не скачан"
                            };
                            let label = format!("{} · {state}", item.label(lang));
                            ui.selectable_value(&mut voice_id, item.id.clone(), label);
                        }
                    });
            });
        });
        self.draft.data["tts"]["piper_language"] = language.clone().into();
        self.draft.data["tts"]["piper_voice"] = voice_id.clone().into();
        if voice_id != previous_voice_id {
            self.install_status.clear();
        }

        let selected = available.iter().find(|voice| voice.id == voice_id).cloned();
        let installed = selected.as_ref().is_some_and(local_tts::piper_voice_installed);
        ui.horizontal_wrapped(|ui| {
            ui.label(if installed {
                lang.t("Установлен", "Installed", "", "")
            } else {
                lang.t("Не установлен", "Not installed", "", "")
            });
            if ui.add_enabled(!busy && selected.is_some(), Button::new(if installed {
                lang.t("Удалить голос", "Remove voice", "", "")
            } else {
                lang.t("Установить выбранный голос", "Install selected voice", "", "")
            })).clicked() {
                if installed {
                    match local_tts::remove_piper_voice(&voice_id) {
                        Ok(()) => self.install_status.clear(),
                        Err(error) => self.install_status = format!("{}: {error:#}", lang.t("Ошибка", "Error", "", "")),
                    }
                } else if let Some(voice) = selected.clone() {
                    self.begin_piper_install(voice);
                }
            }
        });

        if let Some(voice) = selected.as_ref().filter(|voice| !voice.speakers.is_empty()) {
            let mut speaker = self.draft.n("/tts/piper_speaker", 0.0).max(0.0) as u32;
            if !voice.speakers.iter().any(|item| item.0 == speaker) {
                speaker = voice.speakers.first().map(|item| item.0).unwrap_or(0);
            }
            ui.horizontal(|ui| {
                ui.label(lang.t("Диктор", "Speaker", "", ""));
                ui.add_enabled_ui(!busy, |ui| {
                    let speaker_label = voice.speakers.iter()
                        .find(|item| item.0 == speaker)
                        .map(|item| local_tts::localized_speaker_name(&item.1, lang))
                        .unwrap_or_else(|| lang.t("По умолчанию", "Default", "", "").into());
                    ComboBox::from_id_salt("piper-speaker")
                        .selected_text(speaker_label)
                        .show_ui(ui, |ui| {
                            for (id, name) in &voice.speakers {
                                ui.selectable_value(
                                    &mut speaker,
                                    *id,
                                    local_tts::localized_speaker_name(name, lang),
                                );
                            }
                        });
                });
            });
            self.draft.data["tts"]["piper_speaker"] = speaker.into();
        } else {
            self.draft.data["tts"]["piper_speaker"] = 0.into();
        }

    }

    fn engine_form(&mut self, ui: &mut Ui, ctx: &Context) {
        let lang = self.lang;

        card(ui, |ui| {
            ui.label(bold(lang.t("1. Распознавание речи", "1. Speech recognition", "", ""), 17.));
            hint(ui, lang.t(
                "Преобразует голос в текст.",
                "Turns spoken audio into text.",
                "",
                ""
            ));
            let mut stt = self.draft.s("/stt/provider").to_owned();
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("stt-provider")
                    .selected_text(if stt == "whisper" {
                        lang.t("Whisper · локально", "Whisper · local", "", "")
                    } else {
                        lang.t("Voice Kit · облако", "Voice Kit · cloud", "", "")
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut stt, "voicekit".into(), lang.t("Voice Kit · облако", "Voice Kit · cloud", "", ""));
                        ui.selectable_value(&mut stt, "whisper".into(), lang.t("Whisper · локально", "Whisper · local", "", ""));
                    });
            });
            self.draft.data["stt"]["provider"] = stt.clone().into();
            self.draft.data["outbound"]["source_language"] = "auto".into();
            if stt == "voicekit" {
                self.draft.data["inbound"]["source_language"] =
                    if self.draft.s("/translation/provider") == "argos" { "en" } else { "auto" }.into();
                hint(ui, lang.t(
                    "Облачное распознавание. Нужен ключ Voice Kit.",
                    "Cloud recognition. A Voice Kit API key is required.",
                    "",
                    ""
                ));
            } else {
                self.draft.data["outbound"]["source_language"] = "auto".into();
                self.draft.data["inbound"]["source_language"] = "auto".into();
                hint(ui, lang.t(
                    "Речь распознаётся на этом компьютере.",
                    "Speech is recognized on this PC.",
                    "",
                    ""
                ));
                self.whisper_model_controls(ui);
            }
        });

        ui.add_space(8.);
        card(ui, |ui| {
            ui.label(bold(lang.t("2. Перевод", "2. Translation", "", ""), 17.));
            hint(ui, lang.t(
                "Выберите сервис для перевода распознанного текста.",
                "Choose the service that translates recognized text.",
                "",
                ""
            ));
            let mut translator = self.draft.s("/translation/provider").to_owned();
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("translation-provider")
                    .selected_text(match translator.as_str() {
                        "google" => "Google Translate",
                        "mymemory" => "MyMemory",
                        "libretranslate" => "LibreTranslate",
                        "argos" => "Argos Translate",
                        _ => "Google Translate",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut translator, "google".into(), "Google Translate");
                        ui.selectable_value(&mut translator, "mymemory".into(), "MyMemory");
                        ui.selectable_value(&mut translator, "libretranslate".into(), "LibreTranslate");
                        ui.selectable_value(&mut translator, "argos".into(), "Argos Translate");
                    });
            });
            self.draft.data["translation"]["provider"] = translator.clone().into();
            let description = match translator.as_str() {
                "google" => lang.t(
                    "Без API-ключа; частые запросы могут ограничиваться.",
                    "No API key; frequent requests may be rate-limited.",
                    "",
                    ""
                ),
                "mymemory" => lang.t(
                    "Без API-ключа; действует суточный лимит.",
                    "No API key; a daily usage limit applies.",
                    "",
                    ""
                ),
                "libretranslate" => lang.t(
                    "Публичный сервер; доступность зависит от владельца.",
                    "Public server; availability depends on its operator.",
                    "",
                    ""
                ),
                "argos" => lang.t(
                    "Локальный перевод после установки Argos и языковой пары.",
                    "Offline translation after installing Argos and a language pair.",
                    "",
                    ""
                ),
                _ => "",
            };
            if !description.is_empty() {
                hint(ui, description);
            }
        });

        ui.add_space(8.);
        card(ui, |ui| {
            ui.label(bold(lang.t("3. Озвучка перевода", "3. Voice synthesis", "", ""), 17.));
            let previous_tts = self.draft.s("/tts/provider").to_owned();
            let mut tts = previous_tts.clone();
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("tts-provider")
                    .selected_text(match tts.as_str() {
                        "voicekit" => lang.t("Voice Kit · облако", "Voice Kit · cloud", "", ""),
                        "kokoro" => lang.t("Kokoro · локально", "Kokoro · local", "", ""),
                        _ => lang.t("Piper · локально", "Piper · local", "", ""),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut tts, "piper".into(), lang.t("Piper · локально", "Piper · local", "", ""));
                        ui.selectable_value(&mut tts, "kokoro".into(), lang.t("Kokoro · локально", "Kokoro · local", "", ""));
                        ui.selectable_value(&mut tts, "voicekit".into(), lang.t("Voice Kit · облако", "Voice Kit · cloud", "", ""));
                    });
            });
            self.draft.data["tts"]["provider"] = tts.clone().into();
            if tts != previous_tts {
                self.install_status.clear();
            }
            match tts.as_str() {
                "voicekit" => {
                    hint(ui, lang.t(
                        "Облачная озвучка. Нужен ключ Voice Kit.",
                        "Cloud voice synthesis. A Voice Kit API key is required.",
                        "",
                        ""
                    ));
                    let mut voice = self.draft.s("/voicekit/voice").to_owned();
                    ui.horizontal(|ui| {
                        ui.label(lang.t("Голос", "Voice", "", ""));
                        ComboBox::from_id_salt("voicekit-voice")
                            .selected_text(match voice.as_str() {
                                "preset_maksim" => lang.t("Максим", "Maksim", "", ""),
                                "preset_pavel" => lang.t("Павел", "Pavel", "", ""),
                                "preset_m01" => lang.t("Мужской 01", "Male 01", "", ""),
                                "preset_w01" => lang.t("Женский 01", "Female 01", "", ""),
                                _ => lang.t("Анна", "Anna", "", ""),
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut voice, "preset_anna".into(), lang.t("Анна", "Anna", "", ""));
                                ui.selectable_value(&mut voice, "preset_maksim".into(), lang.t("Максим", "Maksim", "", ""));
                                ui.selectable_value(&mut voice, "preset_pavel".into(), lang.t("Павел", "Pavel", "", ""));
                                ui.selectable_value(&mut voice, "preset_m01".into(), lang.t("Мужской 01", "Male 01", "", ""));
                                ui.selectable_value(&mut voice, "preset_w01".into(), lang.t("Женский 01", "Female 01", "", ""));
                            });
                    });
                    self.draft.data["voicekit"]["voice"] = voice.into();
                }
                "kokoro" => {
                    hint(ui, lang.t(
                        "Естественная, выразительная речь; выше требования к ресурсам.",
                        "Expressive, natural-sounding speech; higher resource use.",
                        "",
                        ""
                    ));
                    self.kokoro_tts_controls(ui);
                }
                _ => {
                    hint(ui, lang.t(
                        "Быстрый и лёгкий движок — хорошо подходит для слабых ПК.",
                        "Fast and lightweight — a good fit for modest PCs.",
                        "",
                        ""
                    ));
                    self.piper_tts_controls(ui, ctx);
                }
            }
        });

        if self.draft.s("/stt/provider") == "voicekit"
            || self.draft.s("/tts/provider") == "voicekit"
        {
            ui.add_space(8.);
            self.key_editor(ui);
        }
        if self.install_rx.is_some() {
            ui.add_space(8.);
            self.install_progress_ui(ui, ctx);
        }
        if !self.install_status.is_empty() {
            ui.colored_label(
                if self.install_status.starts_with("Ошибка") || self.install_status.starts_with("Error") { ALERT } else { MUTE },
                &self.install_status,
            );
        }
    }

    fn key_editor(&mut self, ui: &mut Ui) {
        let lang = self.lang;
        let title = lang.t("Ключ Voice Kit", "Voice Kit API key", "", "");
        let url = "https://ttsapi.ru/account";
        let path = Config::key_path("voicekit");
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(bold(title, 15.));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.hyperlink_to(lang.t("Получить ↗", "Get a key ↗", "", ""), url);
                });
            });
            self.edit(ui, &path, "");
        });
    }

    fn audio_form(&mut self, ui: &mut Ui, ctx: &Context) {
        let l = self.lang;
        hint(
            ui,
            l.t(
                "내 목소리를 받을 마이크와 번역 음성을 보낼 장치를 고르세요.",
                "Choose the microphone and where the translated voice should play.",
                "マイクと翻訳音声の出力先を選んでください。",
                "请选择麦克风和翻译语音的输出设备。",
            ),
        );
        card(ui, |ui| {
            if self.draft.b("/outbound/enabled") {
                self.device(ui, "/outbound/mic_device", true);
                self.filter_form(ui, false);
                self.device(ui, "/outbound/tts_device", false);
                hint(ui, "Выход TTS можно направить на Voicemeeter Input или любое устройство. В голосовом приложении выбери соответствующий виртуальный микрофон.");
                let mut volume = self.draft.voice_volume();
                let mut monitor = self.draft.s("/outbound/monitor_device").to_owned();
                self.voice_controls(ui, &mut volume, &mut monitor);
                if volume != self.draft.voice_volume() {
                    self.draft.data["outbound"]["tts_gain"] = (f64::from(volume) / 100.).into();
                }
                self.draft.data["outbound"]["monitor_device"] = monitor.into();
                // External virtual cable installation is not part of VRCLT anymore.
            }
            if self.draft.b("/inbound/enabled") {
                let p = self.draft.s("/inbound/process");
                ui.label(format!("{}   →   {}", p, l.incoming()));
            }
            if ui
                .button(l.t(
                    "장치 다시 찾기",
                    "Refresh devices",
                    "デバイスを再検出",
                    "刷新设备",
                ))
                .clicked()
            {
                self.discover(ctx);
            }
        });
        ui.collapsing(
            l.t(
                "출력 및 자막 옵션",
                "Output and captions",
                "出力と字幕",
                "输出与字幕",
            ),
            |ui| {
                if self.draft.s("/app/mode") == "vrchat" {
                    self.check(
                        ui,
                        "/outbound/voice_output",
                        l.t("번역 음성 출력", "Play translated voice", "翻訳音声を再生", "播放翻译语音"),
                    );
                    self.draft.data["outbound"]["text_only"] = false.into();
                    self.check(
                        ui,
                        "/outbound/chatbox",
                        l.t(
                            "OSC 챗박스",
                            "OSC chatbox",
                            "OSC チャットボックス",
                            "OSC 聊天框",
                        ),
                    );
                    self.check(
                        ui,
                        "/control/feedback_chatbox",
                        l.t(
                            "번역 ON/OFF를 VRChat 챗박스에 표시",
                            "Show translation ON/OFF in the VRChat chatbox",
                            "翻訳 ON/OFF を VRChat チャットボックスに表示",
                            "在 VRChat 聊天框显示翻译开关状态",
                        ),
                    );
                }
                self.check(
                    ui,
                    "/inbound/play_audio",
                    l.t(
                        "상대방 번역 음성 듣기",
                        "Play translated incoming voice",
                        "相手の翻訳音声を再生",
                        "播放对方的翻译语音",
                    ),
                );
                if self.draft.b("/inbound/play_audio") {
                    self.device(ui, "/inbound/audio_device", false);
                }
                self.check(
                    ui,
                    "/overlay/show_source",
                    l.t(
                        "자막에 원문 표시",
                        "Show original text in captions",
                        "字幕に原文を表示",
                        "字幕显示原文",
                    ),
                );
                self.filter_form(ui, true);
                self.check(
                    ui,
                    "/inbound/vad_enabled",
                    l.t(
                        "상대방 음성만 감지",
                        "Detect incoming speech",
                        "相手の音声を検出",
                        "检测对方语音",
                    ),
                );
            },
        );
    }
    fn dashboard(&mut self, ui: &mut Ui, ctx: &Context) {
        let l = self.lang;
        ui.horizontal(|ui| {
            ui.label(bold(
                l.t("대화 앱", "Application", "通話アプリ", "通话应用"),
                16.,
            ));
            let mode = self.cfg.s("/app/mode").to_owned();
            for (key, name) in [
                ("vrchat", "VRChat"),
                ("discord", "Discord"),
                ("custom", l.t("다른 앱", "Custom", "その他", "其他")),
            ] {
                if ui.selectable_label(mode == key, name).clicked() && mode != key {
                    if key == "custom" {
                        self.setup_page(0);
                        self.draft.profile(key);
                    } else {
                        let mut c = self.cfg.clone();
                        c.profile(key);
                        if self.save_session_settings(c) {
                            if self.running {
                                self.start(ctx);
                            } else {
                                self.start_vr(ctx);
                            }
                        }
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.running {
                    if ui
                        .button(l.t("통역 중지", "Stop session", "通訳を停止", "停止翻译"))
                        .clicked()
                    {
                        self.stop();
                        self.start_vr(ctx);
                    }
                } else if primary(ui, l.start()).clicked() {
                    self.start(ctx);
                }
                if ui
                    .button(l.t("Параметры", "Settings", "設定", "设置"))
                    .clicked()
                {
                    self.setup_page(1);
                }
            });
        });
        self.checklist(ui, ctx);
        ui.columns(2, |cols| {
            let mut panels: [_; 2] = std::array::from_fn(|i| card_frame().begin(&mut cols[i]));
            for (i, panel) in panels.iter_mut().enumerate() {
                let ui = &mut panel.content_ui;
                ui.set_min_width(ui.available_width());
                self.lane_controls(ui, i, ctx);
            }
            let meter_top = panels
                .iter()
                .map(|p| p.content_ui.next_widget_position().y)
                .fold(0_f32, f32::max);
            for (i, panel) in panels.iter_mut().enumerate() {
                let ui = &mut panel.content_ui;
                ui.add_space((meter_top - ui.next_widget_position().y).max(0.));
                self.lane_status(ui, i);
            }
            let bottom = panels
                .iter()
                .map(|p| p.content_ui.min_rect().bottom())
                .fold(0_f32, f32::max);
            for (mut panel, col) in panels.into_iter().zip(cols) {
                let mut bounds = panel.content_ui.min_rect();
                bounds.set_bottom(bottom);
                panel.content_ui.expand_to_include_rect(bounds);
                panel.end(col);
            }
        });
        if self.overlay.editing {
            self.overlay.geometry_controls(ui, l);
        }
        ui.add_space(9.);
        let mut console_font = self.cfg.n("/ui/caption_font_size", 17.).clamp(12., 48.) as u32;
        let mut overlay_font = self.cfg.n("/overlay/font_size", 27.).clamp(18., 72.) as u32;
        let mut show_source = self.cfg.b("/overlay/show_source");
        ui.horizontal_wrapped(|ui| {
            ui.label(bold(
                l.t("대화 자막", "Conversation", "会話字幕", "对话字幕"),
                22.,
            ));
            ui.checkbox(
                &mut show_source,
                l.t("원문 표시", "Show original", "原文を表示", "显示原文"),
            )
            .on_hover_text(l.t(
                "원문을 번역문 위에 표시합니다.",
                "Show the original above the translation.",
                "訳文の上に原文を表示します。",
                "在译文上方显示原文。",
            ));
            subtitles::font_picker(
                ui,
                "console-font",
                l.t("콘솔 글자", "Console font", "コンソール文字", "控制台字号"),
                &mut console_font,
                12..=48,
            );
            subtitles::font_picker(
                ui,
                "overlay-font",
                l.t(
                    "오버레이 글자",
                    "Overlay font",
                    "オーバーレイ文字",
                    "浮窗字号",
                ),
                &mut overlay_font,
                18..=72,
            );
            if ui
                .button(l.t(
                    "대화 지우기",
                    "Clear conversation",
                    "会話を消去",
                    "清空对话",
                ))
                .clicked()
            {
                self.conversation_cleared_at = Some(Instant::now());
                for past in &mut self.past_captions {
                    past.clear();
                }
            }
        });
        let display_changed = show_source != self.cfg.b("/overlay/show_source")
            || overlay_font != self.cfg.n("/overlay/font_size", 27.).clamp(18., 72.) as u32;
        if display_changed
            || console_font != self.cfg.n("/ui/caption_font_size", 17.).clamp(12., 48.) as u32
        {
            let mut next = self.cfg.clone();
            next.data["ui"]["caption_font_size"] = console_font.into();
            next.data["overlay"]["font_size"] = overlay_font.into();
            next.data["overlay"]["show_source"] = show_source.into();
            if self.save(next) && display_changed {
                self.update_vr();
            }
        }
        let mut lines = Vec::new();
        for (i, route) in self.routes.iter().enumerate() {
            let mut remaining = 20;
            let mut append = |at, cap: &Caption, partial| {
                if self
                    .conversation_cleared_at
                    .is_some_and(|cutoff| at <= cutoff)
                {
                    return;
                }
                lines.push((
                    at,
                    crate::captions::Row::new(cap, l, show_source, partial, i == 0),
                ))
            };
            if let Some(route) = route {
                let t = route.lane.captions.lock();
                for line in t.history.iter().rev().take(20) {
                    append(line.started, &line.caption, false);
                    remaining -= 1;
                }
                for p in &t.pending {
                    if !p.displayed.text.is_empty() || !p.displayed.source.is_empty() {
                        append(p.started, &p.displayed, true);
                    }
                }
            }
            for (at, cap) in self.past_captions[i].iter().rev().take(remaining) {
                append(*at, cap, false);
            }
        }
        lines.sort_by_key(|line| line.0);
        subtitles::history(ui, &lines, l, self.running, console_font as f32);
        if self.running {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }
    fn lane_controls(&mut self, ui: &mut Ui, i: usize, ctx: &Context) {
        let l = self.lang;
        let inbound = i == 1;
        let name = if inbound { l.incoming() } else { l.out() };
        let path = Config::switch_path(inbound);
        let direction = if inbound { "inbound" } else { "outbound" };
        let on = self.cfg.data[direction]["enabled"] == true && self.cfg.b(path);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(3., 21.), Sense::hover());
            ui.painter()
                .rect_filled(r, 2, if inbound { MINT } else { SKY });
            ui.label(bold(name, 22.));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (r, response) = ui.allocate_exact_size(vec2(44., 25.), Sense::click());
                let tint = if inbound { MINT } else { SKY };
                ui.painter()
                    .rect_filled(r, 13, if on { tint } else { LINE });
                ui.painter().circle_filled(
                    pos2(
                        if on {
                            r.right() - 12.5
                        } else {
                            r.left() + 12.5
                        },
                        r.center().y,
                    ),
                    8.5,
                    if on { INK } else { MUTE },
                );
                response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, on, name));
                if response.has_focus() {
                    ui.painter().rect_stroke(
                        r.expand(2.),
                        14,
                        Stroke::new(1_f32, SKY),
                        StrokeKind::Outside,
                    );
                }
                if response.on_hover_text(name).clicked() {
                    let mut c = self.cfg.clone();
                    c.data[direction]["enabled"] = true.into();
                    *c.data.pointer_mut(path).unwrap() = (!on).into();
                    if self.save(c) {
                        if self.running && !on {
                            if let Err((page, error)) = Self::validate(&self.cfg, self.lang, self.cable()) {
                                self.setup_page(page);
                                self.error = error;
                            } else {
                                self.route(i, ctx);
                            }
                        } else {
                            self.route(i, ctx);
                        }
                    }
                }
            });
        });
        if inbound {
            ui.horizontal(|ui| {
                ui.set_min_height(32.);
                hint(ui, l.t("입력 앱", "Audio source", "入力アプリ", "音频来源"));
                if ui.link(self.cfg.s("/inbound/process")).clicked() {
                    self.setup_page(0);
                }
            });
        } else {
            let mut mic = self.cfg.s("/outbound/mic_device").to_owned();
            ui.horizontal(|ui| {
                hint(ui, l.input());
                ComboBox::from_id_salt("console-mic")
                    .width((ui.available_width() - 12.).max(110.))
                    .truncate()
                    .selected_text(named(if mic.is_empty() { l.auto_mic() } else { &mic }))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut mic, String::new(), l.auto_mic());
                        for n in &self.devices.inputs {
                            ui.selectable_value(&mut mic, n.clone(), named(n));
                        }
                    });
            });
            if mic != self.cfg.s("/outbound/mic_device") {
                self.change_lane(0, "/outbound/mic_device", mic.into(), ctx);
            }
        }
        let p = Config::target_path(inbound);
        let mut current = self.cfg.s(p).to_owned();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(l.t("번역할 언어", "Translate into", "翻訳先", "目标语言"))
                    .size(13.)
                    .color(MUTE),
            );
            if inbound {
                current = "ru".to_owned();
                ui.label(named(lang_name_for("ru", l)));
            } else {
                ComboBox::from_id_salt(p)
                    .width(ui.available_width().min(240.))
                    .selected_text(named(lang_name_for(&current, l)))
                    .show_ui(ui, |ui| {
                        for code in ["ko", "en", "ja", "zh-Hans", "zh-Hant"] {
                            ui.selectable_value(&mut current, code.into(), named(lang_name_for(code, l)));
                        }
                        ui.separator();
                        for &(code, _) in LANGUAGES {
                            if crate::provider::supports_target(self.cfg.engine(inbound), code)
                                && !["ko", "en", "ja", "zh-Hans", "zh-Hant"].contains(&code)
                            {
                                ui.selectable_value(&mut current, code.into(), named(lang_name_for(code, l)));
                            }
                        }
                    });
            }
        });
        if current != self.cfg.s(p) {
            self.change_lane(i, p, current.into(), ctx);
        }
        let mut filter_on = self.cfg.b(Config::speech_filter_path(inbound));
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut filter_on, l.speech_filter()).changed() {
                self.toggle_filter_option(inbound);
            }

        });
        if !inbound {
            let mut voice_output = self.cfg.b("/outbound/voice_output");
            ui.horizontal(|ui| {
                if ui
                    .checkbox(
                        &mut voice_output,
                        l.t("번역 음성 출력", "Play translated voice", "翻訳音声を再生", "播放翻译语音"),
                    )
                    .changed()
                {
                    self.change_lane(0, "/outbound/voice_output", voice_output.into(), ctx);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.microphone_mute_button(ui);
                });
            });
            if self.cfg.b("/outbound/text_only") {
                self.change_lane(0, "/outbound/text_only", false.into(), ctx);
            }
        }

        if inbound {
            ui.horizontal_wrapped(|ui| {
                let mut enabled = self.cfg.b("/ui/desktop_subtitles");
                if ui
                    .checkbox(
                        &mut enabled,
                        l.t(
                            "클릭 통과 오버레이",
                            "Click-through overlay",
                            "クリック透過字幕",
                            "点击穿透字幕",
                        ),
                    )
                    .changed()
                {
                    let mut next = self.cfg.clone();
                    next.data["ui"]["desktop_subtitles"] = enabled.into();
                    if self.save(next) && !enabled {
                        self.overlay.finish_edit();
                    }
                }
                if self.cfg.b("/ui/desktop_subtitles") {
                    let label = if self.overlay.editing {
                        l.t("조정 완료", "Done", "調整完了", "完成调整")
                    } else {
                        l.t(
                            "창 크기와 위치",
                            "Size and position",
                            "サイズと位置",
                            "大小和位置",
                        )
                    };
                    if ui.selectable_label(self.overlay.editing, label).clicked() {
                        if self.overlay.editing {
                            self.overlay.finish_edit();
                        } else {
                            self.overlay.editing = true;
                        }
                    }
                }
            });
        } else {
            let mut volume = self.volume();
            let mut monitor = self.cfg.s("/outbound/monitor_device").to_owned();
            let was = volume;
            self.voice_controls(ui, &mut volume, &mut monitor);
            if was != volume {
                self.preview_volume(volume);
                ctx.request_repaint_after(Duration::from_millis(220));
            }
            self.change_monitor(monitor);
        }
    }
    fn lane_status(&mut self, ui: &mut Ui, i: usize) {
        let l = self.lang;
        let inbound = i == 1;
        let lane = self.routes[i].as_ref().map(|r| r.lane.clone());
        let level = lane
            .as_ref()
            .map_or(0, |l| l.level.load(std::sync::atomic::Ordering::Relaxed));
        meter(ui, level, inbound);
        let phase = lane.as_ref().map_or(Phase::Stopped, |lane| {
            let cap = *lane.capture.lock();
            if cap == Phase::Listening {
                *lane.phase.lock()
            } else {
                cap
            }
        });
        ui.label(
            RichText::new(match phase {
                Phase::Stopped => l.t("중지됨", "Stopped", "停止中", "已停止"),
                Phase::WaitingApp => l.t(
                    "대상 앱 실행 대기",
                    "Waiting for app",
                    "アプリの起動待ち",
                    "等待应用启动",
                ),
                Phase::Opening => l.t(
                    "장치 연결 중",
                    "Opening device",
                    "デバイス接続中",
                    "正在连接设备",
                ),
                Phase::Connecting => l.t("엔진 연결 중", "Connecting", "接続中", "正在连接"),
                Phase::Retry => l.t("재연결 중", "Reconnecting", "再接続中", "重新连接中"),
                _ => l.t("음성 대기", "Listening", "音声待機中", "等待语音"),
            })
            .size(14.)
            .color(MUTE),
        );
        if let Some(lane) = lane {
            let audio = [
                lane.audio_issue.lock().clone(),
                lane.output_issue.lock().clone(),
                lane.monitor_issue.lock().clone(),
            ]
            .join(" ")
            .trim()
            .to_string();
            let provider_status = lane.provider_status.lock().clone();
            if !provider_status.is_empty() {
                let color = if provider_status.starts_with("Используется")
                    || provider_status.starts_with("Переключено")
                    || provider_status.starts_with("Using")
                    || provider_status.starts_with("Switched")
                    || provider_status.starts_with("Проверка Whisper")
                    || provider_status.starts_with("Checking Whisper")
                    || provider_status.starts_with("Загрузка локального голоса")
                    || provider_status.starts_with("Loading local voice")
                {
                    MINT
                } else {
                    ALERT
                };
                ui.colored_label(color, provider_status);
            }
            let network = lane.issue.lock().clone();
            if !audio.is_empty() || !network.is_empty() {
                let (s, n) = if !audio.is_empty() {
                    (audio, 2)
                } else {
                    (network, 1)
                };
                ui.colored_label(ALERT, s);
                if ui
                    .link(l.t(
                        "연결 설정 열기",
                        "Open connection settings",
                        "接続設定を開く",
                        "打开连接设置",
                    ))
                    .clicked()
                {
                    self.setup_page(n);
                }
            }
        }
    }
    fn edit(&mut self, ui: &mut Ui, path: &str, label: &str) {
        if !label.is_empty() {
            ui.label(label);
        }
        let password = path.ends_with("api_key");
        let mut s = self
            .draft
            .data
            .pointer(path)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let widget = if path.ends_with("glossary") {
            TextEdit::multiline(&mut s).desired_rows(2)
        } else {
            TextEdit::singleline(&mut s)
        };
        if ui
            .add(
                widget
                    .hint_text(if password { "API key" } else { "" })
                    .margin(Margin::symmetric(10, 8))
                    .password(password)
                    .id_salt(path)
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            if let Some(v) = self.draft.data.pointer_mut(path) {
                *v = s.into();
            }
        }
    }
    fn check(&mut self, ui: &mut Ui, path: &str, label: &str) {
        let mut b = self.draft.b(path);
        if ui.checkbox(&mut b, label).changed() {
            if let Some(v) = self.draft.data.pointer_mut(path) {
                *v = b.into();
            }
        }
    }
    fn device(&mut self, ui: &mut Ui, path: &str, input: bool) {
        let l = self.lang;
        let mut value = self.draft.s(path).to_owned();
        let (label, names, empty) = if input {
            (l.input(), &self.devices.inputs, l.auto_mic())
        } else {
            (l.output(), &self.devices.outputs, l.default_device())
        };
        device(ui, path, label, &mut value, names, empty);
        *self.draft.data.pointer_mut(path).unwrap() = value.into();
    }
    fn filter_form(&mut self, ui: &mut Ui, inbound: bool) {
        let lang = self.lang;
        let path = Config::speech_filter_path(inbound);
        let mut enabled = self.draft.b(path);
        let response = ui.checkbox(&mut enabled, lang.speech_filter());
        if response.changed() {
            if let Some(value) = self.draft.data.pointer_mut(path) {
                *value = enabled.into();
            }
        }
        response.on_hover_text(lang.t(
            "Шумоподавление может ослаблять тихие согласные. Если пропадают начала слов, попробуйте выключить его.",
            "Noise reduction may weaken quiet consonants. Disable it if word beginnings are missing.",
            "",
            ""
        ));
    }
    fn toggle_lane(&mut self, i: usize, ctx: &Context) {
        let path = Config::switch_path(i == 1);
        self.change_lane(i, path, (!self.cfg.b(path)).into(), ctx);
    }
    fn voice_controls(&self, ui: &mut Ui, volume: &mut i32, monitor: &mut String) {
        let (l, outputs) = (self.lang, &self.devices.outputs);
        let row_width = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(RichText::new(l.voice_volume()).color(MUTE));
            ui.spacing_mut().slider_width = (row_width - label.rect.width() - 84.).clamp(88., 210.);
            ui.visuals_mut().widgets.inactive.bg_fill = LINE;
            ui.visuals_mut().selection.bg_fill = SKY;
            ui.add(Slider::new(volume, 0..=200).suffix("%").trailing_fill(true))
                .labelled_by(label.id);
        });
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(RichText::new(l.monitor()).color(MUTE));
            ComboBox::from_id_salt("voice_monitor")
                .width((row_width - label.rect.width() - 20.).clamp(88., 320.))
                .truncate()
                .selected_text(named(or(monitor, l.monitor_off())))
                .show_ui(ui, |ui| {
                    ui.selectable_value(monitor, String::new(), l.monitor_off());
                    let selected = crate::setup::selected_output(outputs, monitor).to_owned();
                    for name in outputs {
                        if ui
                            .selectable_label(selected == *name, named(name))
                            .clicked()
                        {
                            monitor.clone_from(name);
                        }
                    }
                })
                .response
                .labelled_by(label.id)
                .on_hover_text(or(monitor, l.monitor_off()));
        });
    }
}

impl eframe::App for Studio {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        apply_scripts(ctx, Scripts::of(&self.cfg, self.lang));
        let mut vr_install_changed = false;
        if let Some(rx) = &self.install_progress_rx {
            while let Ok(progress) = rx.try_recv() {
                let now = Instant::now();
                if progress.stage != self.install_progress.stage {
                    self.install_progress_sample_at = Some(now);
                    self.install_progress_sample_bytes = progress.downloaded;
                    self.install_speed_bytes_per_sec = 0.0;
                } else if let Some(sample_at) = self.install_progress_sample_at {
                    let seconds = sample_at.elapsed().as_secs_f64();
                    if seconds >= 0.5 {
                        let bytes = progress.downloaded.saturating_sub(self.install_progress_sample_bytes);
                        self.install_speed_bytes_per_sec = bytes as f64 / seconds;
                        self.install_progress_sample_bytes = progress.downloaded;
                        self.install_progress_sample_at = Some(now);
                    }
                }
                self.install_progress = progress;
                vr_install_changed = true;
            }
        }
        if vr_install_changed {
            self.update_vr();
        }
        let install_result = self.install_rx.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Установщик завершился без результата.".into()))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        });
        if let Some(result) = install_result {
            let whisper_install = self.install_name.starts_with("Whisper");
            let installed = result.is_ok();
            self.install_rx = None;
            self.install_progress_rx = None;
            self.install_started_at = None;
            self.install_progress_sample_at = None;
            self.install_speed_bytes_per_sec = 0.0;
            self.install_status = match result {
                Ok(()) => String::new(),
                Err(error) => format!(
                    "{} {}: {error}",
                    self.lang.t("Ошибка установки", "Installation failed for", "", ""),
                    self.install_name
                ),
            };
            self.install_name.clear();
            if whisper_install && installed && self.running {
                for i in 0..2 {
                    self.route(i, ctx);
                }
            } else {
                self.update_vr();
            }
        }
        if self.install_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        if !self.exiting {
            self.updates
                .tick(!self.load_error && self.cfg.b("/ui/auto_update"), ctx);
        }
        while let Ok(a) = self.events.try_recv() {
            match a {
                Action::Interface(code) => self.set_interface_language(code),
                Action::VoiceVolume(delta) => {
                    self.preview_volume(self.volume() + delta);
                    self.flush_volume();
                }
                Action::VoiceMonitor(name) => self.change_monitor(name),
                Action::SpeechFilter(inbound) => self.toggle_filter_option(inbound),
                Action::MicrophoneMute(muted) => self.set_microphone_muted(muted),
                Action::SystemSetting { path, value } => {
                    self.set_system_setting(path, value.into(), ctx);
                }
                Action::TtsVoice { voice, language } => {
                    self.set_tts_voice(voice, language, ctx);
                }
                Action::InstallWhisper(backend) => {
                    self.vr_system_error.clear();
                    self.begin_whisper_install(
                        crate::audio::local_whisper::Backend::from_setting(&backend),
                    );
                    self.update_vr();
                }
                Action::StartSession => {
                    if Self::validate(&self.cfg, self.lang, self.cable()).is_err() {
                        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(ViewportCommand::Focus);
                    }
                    self.start(ctx);
                }
                Action::Show => {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                Action::OpenSettings => self.setup_page(1),
                Action::StopSession => {
                    self.stop();
                    self.start_vr(ctx);
                }
                Action::Quit => self.request_quit(ctx),
                Action::Hold(v) => {
                    if self.held != v {
                        self.held = v;
                        self.route(0, ctx);
                    }
                }
                Action::Warning(e) => self.error = e,
                Action::PlacePanel(placement) => {
                    let mut next = self.cfg.clone();
                    placement.save_to(&mut next);
                    if self.save(next) {
                        if self.page != Page::Live {
                            placement.save_to(&mut self.draft);
                        }
                        self.update_vr();
                    }
                }
                Action::Microphone(name) => {
                    if self.devices.was_cable_mic(&name) {
                        continue;
                    }
                    self.change_lane(0, "/outbound/mic_device", name.clone().into(), ctx);
                    if self.page != Page::Live && self.cfg.s("/outbound/mic_device") == name {
                        self.draft.data["outbound"]["mic_device"] = name.into();
                    }
                }
                Action::CaptionDisplay(change) => {
                    let mut next = self.cfg.clone();
                    change.apply(&mut next);
                    if self.save(next) {
                        if self.page != Page::Live {
                            for key in match change {
                                crate::vr::DisplayChange::Font(_) => &["font_size"][..],
                                crate::vr::DisplayChange::Scale(_) => &["width_m", "height_m"][..],
                                crate::vr::DisplayChange::Original => &["show_source"][..],
                            } {
                                self.draft.data["overlay"][*key] =
                                    self.cfg.data["overlay"][*key].clone();
                            }
                        }
                        self.update_vr();
                    }
                }
                Action::Translation(on) => {
                    self.change_lane(0, "/dashboard/translation_on", on.into(), ctx)
                }
                Action::ToggleTranslation => self.toggle_lane(0, ctx),
                Action::ToggleSubtitles => self.toggle_lane(1, ctx),
                Action::Language(s) => {
                    self.change_lane(0, "/outbound/target_language", s.into(), ctx)
                }
            }
        }
        if let Some(rx) = &self.devices_rx {
            if let Ok(devices) = rx.try_recv() {
                let previous = self.cable();
                let previous_output = self
                    .devices
                    .passthrough_output(self.cfg.s("/outbound/tts_device"))
                    .map(str::to_owned);
                let mut mic_changed = false;
                match devices {
                    Ok(snapshot) => {
                        self.devices = snapshot;
                        self.devices_ready = true;
                        if self
                            .devices
                            .was_cable_mic(self.draft.s("/outbound/mic_device"))
                        {
                            self.draft.data["outbound"]["mic_device"] = "".into();
                        }
                        if self
                            .devices
                            .was_cable_mic(self.cfg.s("/outbound/mic_device"))
                        {
                            let mut c = self.cfg.clone();
                            c.data["outbound"]["mic_device"] = "".into();
                            mic_changed = self.save(c);
                        }
                    }
                    Err(e) => {
                        self.devices = Default::default();
                        self.devices_ready = false;
                        self.error = e.to_string();
                    }
                }
                self.devices_rx = None;
                if self.running
                    && (mic_changed
                        || previous_output.as_deref()
                            != self
                                .devices
                                .passthrough_output(self.cfg.s("/outbound/tts_device"))
                        || self.routes[0].is_none() && self.cfg.b("/outbound/enabled")
                        || (previous == Cable::Ready) != (self.cable() == Cable::Ready))
                {
                    self.route(0, ctx);
                } else {
                    self.update_vr();
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested())
            && !self.exiting
            && self.tray.is_some()
            && self.cfg.s("/ui/close_action") == "tray"
        {
            self.checks.close();
            self.overlay.finish_edit();
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        if let Some((_, at)) = self.pending_volume {
            let delay = Duration::from_millis(220).saturating_sub(at.elapsed());
            if delay.is_zero() {
                self.flush_volume();
            } else {
                ctx.request_repaint_after(delay);
            }
        }
        self.title(ctx);
        self.footer(ctx);
        CentralPanel::default()
            .frame(Frame::new().fill(CANVAS).inner_margin(Margin {
                left: 26,
                right: 26,
                top: 20,
                bottom: 8,
            }))
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt((
                        "content",
                        match self.page {
                            Page::Live => 9,
                            Page::Setup(n) => n,
                        },
                    ))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if !self.error.is_empty() {
                            ui.colored_label(ALERT, &self.error);
                        }
                        match self.page {
                            Page::Setup(n) => self.setup_view(ui, n, ctx),
                            Page::Live => self.dashboard(ui, ctx),
                        }
                    });
            });
        self.checkup_dialog(ctx);
        self.update_dialog(ctx);
        if self.about {
            Window::new("VRCLT")
                .open(&mut self.about)
                .collapsible(false)
                .resizable(true)
                .default_width(470.)
                .show(ctx, |ui| {
                    ui.label(bold("VRCLT", 24.));
                    ui.label(format!("Rust desktop   {}", env!("CARGO_PKG_VERSION")));
                    ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                        for (name, body) in [
                            ("VRCLT", include_str!("../LICENSE")),
                            ("Kokoro ONNX · MIT", include_str!("../licenses/kokoro-onnx-mit.txt")),
                            ("Kokoro model · Apache-2.0", include_str!("../licenses/kokoro-model-apache-2.0.txt")),
                            ("Piper TTS · GPL-3.0", include_str!("../licenses/piper-gpl-3.0.txt")),
                            ("audio.cpp", include_str!("../licenses/audiocpp.txt")),
                            ("Silero VAD", include_str!("../licenses/silero-vad.txt")),
                            ("ONNX Runtime", include_str!("../licenses/onnxruntime.txt")),
                            (
                                "DeepFilterNet3",
                                include_str!("../licenses/deepfilternet.txt"),
                            ),
                            (
                                "Pretendard JP",
                                include_str!("../assets/fonts/LICENSE-PretendardJP.txt"),
                            ),
                            (
                                "Noto Sans CJK",
                                include_str!("../assets/fonts/LICENSE-NotoSansCJK.txt"),
                            ),
                        ] {
                            ui.collapsing(name, |ui| {
                                ui.label(body);
                            });
                        }
                    });
                });
        }
        resize(ctx);
        self.overlay.show(
            ctx,
            self.lang,
            &self.cfg,
            self.routes[1].as_ref().map(|r| &r.lane),
        );
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.flush_volume();
        self.overlay.finish_edit();
        self.vr.take();
        self.stop();
        self.updates.install(false);
    }
}


impl Drop for Studio {
    fn drop(&mut self) {
        if !self.exiting {
            self.exiting = true;
            self.stop();
            crate::platform::terminate_child_processes();
        }
    }
}
