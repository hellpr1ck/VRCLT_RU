pub(super) use super::panel_ui::Layout;
#[cfg(test)]
use super::panel_ui::Part;
use super::panel_ui::{Icon, r};
use super::{
    Panel, View,
    dashboard::title,
    menu::{Command, Menu, MicStatus},
};
use crate::{
    config::Config,
    labels::{LANGUAGES, Lang, interface_lang_name, lang_name_for, or},
    theme::{ALERT, CANVAS, INK, LINE, MINT, MUTE, PAPER, SKY, SOFT, TEXT},
};
pub const WIDTH: i32 = 720;
pub const HEIGHT: i32 = 480;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Live,
    Settings,
    Captions,
    Placement,
    Microphones,
    Voice { page: usize },
    Languages { inbound: bool, page: usize },
    Interface,
    System { page: usize },
    Voices { page: usize },
}
impl Layout {
    fn header(&mut self, menu: &Menu, v: &View, l: Lang) {
        self.surface(r(0, 0, WIDTH, HEIGHT), 23, CANVAS, Some(LINE), None);
        self.icon(23, 20, 43, Icon::Brand, SKY);
        self.label(r(78, 12, 115, 53), "VRCLT", 38, true, TEXT);
        self.fill(r(201, 24, 1, 30), 0, LINE);
        let section = match menu.screen {
            Screen::Live => l.t("Перевод", "Translation", "翻訳", "翻译"),
            Screen::Captions => l.t("자막 설정", "Caption settings", "字幕設定", "字幕设置"),
            Screen::Interface => l.interface_language(),
            Screen::Languages { inbound, .. } => {
                if inbound {
                    l.incoming()
                } else {
                    l.out()
                }
            }
            Screen::System { .. } => l.t("Система", "System", "", ""),
            Screen::Voices { .. } => l.t("Скачанные голоса", "Installed voices", "", ""),
            screen => title(screen, l),
        };
        let live = menu.screen == Screen::Live;
        self.label(
            r(218, 13, if live { 139 } else { 450 }, 54),
            section,
            if live { 27 } else { 31 },
            true,
            if live { MUTE } else { TEXT },
        );
        if live {
            self.fill(r(376, 34, 10, 10), 5, if v.running { MINT } else { MUTE });
            self.label(
                r(396, 16, 116, 46),
                if v.running {
                    l.t("통역 중", "Running", "通訳中", "翻译中")
                } else {
                    l.t("대기 중", "Standby", "待機中", "待机中")
                },
                24,
                false,
                if v.running { MINT } else { MUTE },
            );
            let (label, id) = if v.running {
                (l.t("Стоп", "Stop", "停止", "停止"), Icon::Stop)
            } else {
                (l.start(), Icon::Play)
            };
            self.button(
                r(521, 13, 175, 54),
                if v.running { PAPER } else { SKY },
                Some(if v.running { LINE } else { SKY }),
                Command::Session,
            );
            let fg = if v.running { TEXT } else { INK };
            self.icon(539, 28, 24, id, fg);
            self.center(r(568, 16, 114, 47), label, 27, true, fg);
        }
        self.fill(r(1, 79, WIDTH - 2, 1), 0, LINE);
    }
    fn footer(&mut self, screen: Screen, l: Lang, v: &View) {
        self.fill(r(24, 394, 672, 1), 0, LINE);
        self.button(
            r(24, 407, 52, 54),
            if v.mic_muted { SOFT } else { PAPER },
            Some(if v.mic_muted { ALERT } else { LINE }),
            Command::MuteMicrophone,
        );
        self.icon(
            38,
            421,
            24,
            if v.mic_muted { Icon::MicOff } else { Icon::Mic },
            if v.mic_muted { ALERT } else { SKY },
        );
        let live = matches!(screen, Screen::Live | Screen::Languages { .. });
        for (i, id, dest, active, x, width) in [
            (0, Icon::Talk, Screen::Live, live, 84, 292),
            (1, Icon::Settings, Screen::Settings, !live, 384, 312),
        ] {
            self.button(
                r(x, 407, width, 54),
                if active { SOFT } else { INK },
                if active { Some(SKY) } else { Some(LINE) },
                Command::Open(dest),
            );
            self.icon(x + 24, 421, 26, id, if active { SKY } else { MUTE });
            self.center(
                r(x + 58, 409, width - 68, 50),
                title(dest, l),
                27,
                true,
                if active { TEXT } else { MUTE },
            );
        }
    }
    fn live(&mut self, v: &View, l: Lang) {
        let c = &v.cfg;
        let y = 103;
        for (i, accent, title) in [
            (
                0,
                SKY,
                l.t("내 말 번역", "My voice", "自分の音声", "我的语音"),
            ),
            (
                1,
                MINT,
                l.t("상대방 자막", "Their captions", "相手の字幕", "对方字幕"),
            ),
        ] {
            let inbound = i == 1;
            let x = 24 + i * 344;
            let width = 328;
            let on = c.b(Config::switch_path(inbound));
            let code = if inbound { "ru" } else { c.s(Config::target_path(inbound)) };
            self.surface(r(x, y, width, 362 - y), 15, PAPER, Some(LINE), None);
            self.button(
                r(x + 6, y + 6, width - 12, 66),
                PAPER,
                None,
                Command::Lane(i as usize),
            );
            self.fill(r(x + 15, y + 24, 5, 28), 2, accent);
            self.label(r(x + 32, y + 8, 174, 59), title, 31, true, TEXT);
            self.center(
                r(x + 206, y + 10, 49, 56),
                if on {
                    l.t("켬", "On", "オン", "开")
                } else {
                    l.t("끔", "Off", "オフ", "关")
                },
                22,
                true,
                if on { accent } else { MUTE },
            );
            self.toggle(x + width - 71, y + 23, on, accent);
            self.fill(r(x + 16, y + 76, width - 32, 1), 0, LINE);
            let languages = available(v, inbound);
            let page = languages.iter().position(|s| *s == code).unwrap_or(0) / 9;
            let top = y + 85;
            let height = 374 - top - 12;
            if inbound {
                self.surface(r(x + 12, top, width - 24, height), 10, INK, Some(LINE), None);
            } else {
                self.button(
                    r(x + 12, top, width - 24, height),
                    INK,
                    Some(LINE),
                    Command::Open(Screen::Languages { inbound, page }),
                );
            }
            self.label(
                r(x + 28, top + 7, width - 60, 32),
                if inbound {
                    l.t("Язык субтитров", "Caption language", "", "")
                } else {
                    l.t("Язык перевода", "Translate into", "", "")
                },
                22,
                false,
                MUTE,
            );
            self.label(
                r(x + 28, top + 35, width - 85, height - 39),
                lang_name_for(code, l),
                43,
                true,
                TEXT,
            );
            if !inbound {
                self.icon(
                    x + width - 52,
                    top + height / 2 - 2,
                    24,
                    Icon::Chevron,
                    accent,
                );
            }
        }
        let (status, error_page) = live_status(v, l);
        if let Some(page) = error_page {
            self.button(r(24, 365, 672, 26), INK, Some(ALERT), Command::Open(Screen::System { page }));
        } else {
            self.surface(r(24, 365, 672, 26), 8, INK, Some(LINE), None);
        }
        self.label(
            r(34, 365, 652, 26),
            &status,
            16,
            false,
            if error_page.is_some() { ALERT } else { MUTE },
        );
    }
    fn settings(&mut self, l: Lang) {
        for (i, (id, label, screen, color)) in [
            (
                Icon::Captions,
                l.t("자막 설정", "Captions", "字幕設定", "字幕设置"),
                Screen::Captions,
                SKY,
            ),
            (
                Icon::Placement,
                l.t("패널 배치", "Panel placement", "パネル配置", "面板位置"),
                Screen::Placement,
                MINT,
            ),
            (
                Icon::Mic,
                l.t("마이크", "Microphone", "マイク", "麦克风"),
                Screen::Microphones,
                MINT,
            ),
            (Icon::Globe, l.interface_language(), Screen::Interface, SKY),
            (Icon::Settings, l.t("Система", "System", "", ""), Screen::System { page: 0 }, SKY),
            (Icon::Voice, l.voice_output(), Screen::Voice { page: 0 }, MINT),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 24 + (i % 2) as i32 * 344;
            let y = 96 + (i / 2) as i32 * 96;
            self.button(r(x, y, 328, 82), PAPER, Some(LINE), Command::Open(screen));
            self.icon(x + 17, y + 25, 31, id, color);
            self.label(r(x + 62, y + 8, 252, 66), label, 31, true, TEXT);
        }
    }
    fn system(&mut self, v: &View, l: Lang, page: usize) {
        for (i, label) in [
            l.t("Распознавание", "Recognition", "", ""),
            l.t("Перевод", "Translation", "", ""),
            l.t("Озвучка", "Speech", "", ""),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 24 + i as i32 * 228;
            let selected = page == i;
            self.button(
                r(x, 92, 216, 48),
                if selected { SOFT } else { PAPER },
                Some(if selected { SKY } else { LINE }),
                Command::Open(Screen::System { page: i }),
            );
            self.center(
                r(x + 5, 92, 206, 48),
                label,
                22,
                true,
                if selected { TEXT } else { MUTE },
            );
        }

        let (route_status, route_error) = live_status(v, l);
        let heading = match page.min(2) {
            0 => l.t("Распознавание речи", "Speech recognition", "", ""),
            1 => l.t("Сервис перевода", "Translation service", "", ""),
            _ => l.t("Движок озвучки", "Speech engine", "", ""),
        };
        if !v.system_error.is_empty() {
            self.label(
                r(27, 151, 660, 36),
                &v.system_error,
                16,
                false,
                ALERT,
            );
        } else if route_error.is_some() {
            self.label(r(27, 151, 660, 36), &route_status, 17, false, ALERT);
        } else {
            self.label(r(27, 151, 660, 36), heading, 25, true, TEXT);
        }

        match page.min(2) {
            0 => {
                for (i, (provider, label)) in [
                    ("voicekit", "Voice Kit · облако"),
                    ("whisper", "Whisper · локально"),
                ]
                .into_iter()
                .enumerate()
                {
                    let x = 24 + i as i32 * 344;
                    let selected = v.cfg.s("/stt/provider") == provider;
                    self.button(
                        r(x, 194, 328, 67),
                        if selected { SOFT } else { PAPER },
                        Some(if selected { SKY } else { LINE }),
                        Command::SystemSetting {
                            path: "/stt/provider",
                            value: provider,
                        },
                    );
                    self.center(
                        r(x + 8, 194, 312, 67),
                        label,
                        25,
                        true,
                        if selected { TEXT } else { MUTE },
                    );
                }

                if v.cfg.s("/stt/provider") == "whisper" {
                    let backend = v.cfg.s("/stt/whisper_backend");
                    let installed = crate::audio::local_whisper::LocalWhisper::is_installed(
                        crate::audio::local_whisper::Backend::from_setting(backend),
                    )
                    .unwrap_or(false);
                    self.label(
                        r(27, 265, 660, 24),
                        if installed {
                            l.t("Whisper установлен", "Whisper is installed", "", "")
                        } else {
                            l.t("Whisper не установлен", "Whisper is not installed", "", "")
                        },
                        18,
                        false,
                        if installed { MINT } else { MUTE },
                    );

                    for (i, (value, label)) in
                        [("cpu", "CPU"), ("cuda", "CUDA / GPU")]
                            .into_iter()
                            .enumerate()
                    {
                        let x = 24 + i as i32 * 344;
                        let selected = backend == value;
                        self.button(
                            r(x, 291, 328, 48),
                            if selected { SOFT } else { PAPER },
                            Some(if selected { SKY } else { LINE }),
                            Command::SystemSetting {
                                path: "/stt/whisper_backend",
                                value,
                            },
                        );
                        self.center(
                            r(x + 8, 291, 312, 48),
                            label,
                            23,
                            true,
                            if selected { TEXT } else { MUTE },
                        );
                    }

                    if v.installing {
                        let status = if v.install_name.starts_with("Whisper") {
                            v.install_status.as_str()
                        } else {
                            l.t(
                                "Уже выполняется другая установка.",
                                "Another installation is already running.",
                                "",
                                "",
                            )
                        };
                        self.label(r(27, 342, 660, 24), status, 16, false, MINT);
                    } else {
                        if !v.install_status.is_empty() && v.install_name.is_empty() {
                            self.label(
                                r(27, 342, 660, 24),
                                &v.install_status,
                                15,
                                false,
                                ALERT,
                            );
                        }
                        if !installed {
                            self.button(
                                r(24, 366, 672, 24),
                                SOFT,
                                Some(SKY),
                                Command::InstallWhisper(backend.to_owned()),
                            );
                            self.center(
                                r(32, 366, 656, 24),
                                l.t("Установить Whisper", "Install Whisper", "", ""),
                                19,
                                true,
                                TEXT,
                            );
                        }
                    }
                } else {
                    self.label(
                        r(27, 286, 660, 58),
                        l.t(
                            "Ключ Voice Kit настраивается в настольных настройках.",
                            "Set the Voice Kit API key in desktop settings.",
                            "",
                            "",
                        ),
                        20,
                        false,
                        MUTE,
                    );
                }
            }
            1 => {
                for (i, (provider, label)) in [
                    ("google", "Google Translate"),
                    ("mymemory", "MyMemory"),
                    ("libretranslate", "LibreTranslate"),
                    ("argos", "Argos · локально"),
                ]
                .into_iter()
                .enumerate()
                {
                    let x = 24 + (i % 2) as i32 * 344;
                    let y = 194 + (i / 2) as i32 * 78;
                    let selected = v.cfg.s("/translation/provider") == provider;
                    self.button(
                        r(x, y, 328, 64),
                        if selected { SOFT } else { PAPER },
                        Some(if selected { SKY } else { LINE }),
                        Command::SystemSetting {
                            path: "/translation/provider",
                            value: provider,
                        },
                    );
                    self.center(
                        r(x + 8, y, 312, 64),
                        label,
                        24,
                        true,
                        if selected { TEXT } else { MUTE },
                    );
                }
            }
            _ => {
                for (i, (provider, label)) in [
                    ("voicekit", "Voice Kit"),
                    ("kokoro", "Kokoro · local"),
                    ("piper", "Piper · local"),
                ]
                .into_iter()
                .enumerate()
                {
                    let x = 24 + i as i32 * 228;
                    let selected = v.cfg.s("/tts/provider") == provider;
                    self.button(
                        r(x, 194, 216, 64),
                        if selected { SOFT } else { PAPER },
                        Some(if selected { SKY } else { LINE }),
                        Command::SystemSetting {
                            path: "/tts/provider",
                            value: provider,
                        },
                    );
                    self.center(
                        r(x + 6, 194, 204, 64),
                        label,
                        22,
                        true,
                        if selected { TEXT } else { MUTE },
                    );
                }

                if matches!(v.cfg.s("/tts/provider"), "kokoro" | "piper") {
                    let current = if v.cfg.s("/tts/provider") == "kokoro" {
                        v.cfg.s("/tts/kokoro_voice")
                    } else {
                        v.cfg.s("/tts/piper_voice")
                    };
                    let selected = v.tts_voices.iter().find(|voice| voice.id == current);
                    self.label(
                        r(27, 270, 660, 32),
                        selected
                            .map(|voice| voice.name.as_str())
                            .unwrap_or(current),
                        21,
                        true,
                        if selected.is_some() { MINT } else { ALERT },
                    );
                    self.label(
                        r(27, 302, 660, 25),
                        if selected.is_some() {
                            l.t("Голос скачан", "Voice downloaded", "", "")
                        } else {
                            l.t(
                                "Нет скачанного голоса для выбранного языка",
                                "No downloaded voice for the selected language",
                                "",
                                "",
                            )
                        },
                        18,
                        false,
                        if selected.is_some() { MINT } else { MUTE },
                    );
                    self.button(
                        r(24, 334, 672, 44),
                        PAPER,
                        Some(LINE),
                        Command::Open(Screen::Voices { page: 0 }),
                    );
                    self.center(
                        r(34, 334, 652, 44),
                        l.t("Выбрать скачанный голос", "Choose an installed voice", "", ""),
                        22,
                        true,
                        TEXT,
                    );
                } else {
                    self.label(
                        r(27, 280, 660, 55),
                        l.t(
                            "Ключ и варианты голоса Voice Kit настраиваются на ПК.",
                            "Configure the Voice Kit API key and voice on the desktop.",
                            "",
                            "",
                        ),
                        20,
                        false,
                        MUTE,
                    );
                }
            }
        }
    }

    fn voices(&mut self, v: &View, l: Lang, page: usize) {
        let last = v.tts_voices.len().saturating_sub(1) / 5;
        let page = page.min(last);
        self.label(
            r(27, 91, 430, 50),
            l.t(
                "Установленные голоса для выбранного языка",
                "Installed voices for the selected language",
                "",
                "",
            ),
            25,
            true,
            TEXT,
        );
        self.icon_button(
            r(469, 94, 55, 45),
            Icon::Back,
            (page > 0).then_some(Command::Open(Screen::Voices { page: page - 1 })),
        );
        self.center(
            r(528, 94, 110, 45),
            &format!("{}/{}", page + 1, last + 1),
            22,
            false,
            MUTE,
        );
        self.icon_button(
            r(642, 94, 55, 45),
            Icon::Next,
            (page < last).then_some(Command::Open(Screen::Voices { page: page + 1 })),
        );

        if v.tts_voices.is_empty() {
            self.label(
                r(35, 177, 650, 66),
                l.t(
                    "Для этого языка нет скачанных голосов. Установи голос в настольных настройках озвучки.",
                    "No voices are installed for this language. Install one in desktop speech settings.",
                    "",
                    "",
                ),
                22,
                false,
                MUTE,
            );
            return;
        }

        let current = if v.cfg.s("/tts/provider") == "kokoro" {
            v.cfg.s("/tts/kokoro_voice")
        } else {
            v.cfg.s("/tts/piper_voice")
        };
        for (i, voice) in v.tts_voices.iter().skip(page * 5).take(5).enumerate() {
            let y = 151 + i as i32 * 46;
            let selected = voice.id == current;
            self.button(
                r(24, y, 672, 41),
                if selected { SOFT } else { PAPER },
                Some(if selected { MINT } else { LINE }),
                Command::TtsVoice {
                    voice: voice.id.clone(),
                    language: voice.language.clone(),
                },
            );
            if selected {
                self.icon(39, y + 10, 20, Icon::Check, MINT);
            }
            let label = format!(
                "{}  ·  {}",
                voice.name,
                l.t("Скачан", "Downloaded", "", "")
            );
            self.label(r(72, y, 600, 41), &label, 22, selected, TEXT);
        }
    }

    fn voice(&mut self, v: &View, l: Lang, page: usize) {
        let volume = v.cfg.voice_volume();
        if v.cfg.s("/app/mode") != "vrchat" && v.cfg.b("/outbound/text_only") {
            self.label(r(27, 88, 355, 36), l.voice_volume(), 30, true, TEXT);
            self.label(
                r(27, 124, 370, 28),
                l.text_only_audio_hint(),
                19,
                false,
                MUTE,
            );
        } else {
            self.label(r(27, 93, 355, 57), l.voice_volume(), 31, true, TEXT);
        }
        self.icon_button(
            r(405, 94, 64, 55),
            Icon::Minus,
            (volume > 0).then_some(Command::Volume(-10)),
        );
        self.center(r(474, 94, 148, 55), &format!("{volume}%"), 35, true, SKY);
        self.icon_button(
            r(630, 94, 66, 55),
            Icon::Plus,
            (volume < 200).then_some(Command::Volume(10)),
        );
        let current =
            crate::setup::selected_output(&v.outputs, v.cfg.s("/outbound/monitor_device"));
        let mut names: Vec<_> = v.outputs.iter().map(String::as_str).collect();
        if !current.is_empty() && !names.contains(&current) {
            names.push(current);
        }
        let last = names.len().saturating_sub(1) / 3;
        let page = page.min(last);
        self.label(r(27, 156, 420, 50), l.monitor(), 27, true, TEXT);
        self.icon_button(
            r(515, 158, 51, 45),
            Icon::Back,
            (page > 0).then(|| Command::Open(Screen::Voice { page: page - 1 })),
        );
        self.center(
            r(567, 156, 75, 49),
            &format!("{}/{}", page + 1, last + 1),
            23,
            false,
            MUTE,
        );
        self.icon_button(
            r(645, 158, 51, 45),
            Icon::Next,
            (page < last).then_some(Command::Open(Screen::Voice { page: page + 1 })),
        );
        for (i, name) in std::iter::once("")
            .chain(names.into_iter().skip(page * 3).take(3))
            .enumerate()
        {
            let y = 211 + i as i32 * 45;
            let selected = current == name;
            self.button(
                r(24, y, 672, 41),
                if selected { SOFT } else { PAPER },
                Some(if selected { MINT } else { LINE }),
                Command::Monitor(name.into()),
            );
            if selected {
                self.icon(40, y + 10, 21, Icon::Check, MINT);
            }
            self.label(
                r(73, y, 607, 41),
                or(name, l.monitor_off()),
                25,
                selected,
                TEXT,
            );
        }
    }
    fn stepper(
        &mut self,
        x: i32,
        label: &str,
        val: String,
        minus: Command,
        plus: Command,
        min: bool,
        max: bool,
    ) {
        self.surface(r(x, 99, 328, 130), 12, PAPER, Some(LINE), None);
        self.label(r(x + 16, 108, 295, 39), label, 24, false, MUTE);
        self.icon_button(r(x + 13, 156, 65, 57), Icon::Minus, (!min).then_some(minus));
        self.center(r(x + 81, 152, 166, 64), &val, 37, true, TEXT);
        self.icon_button(r(x + 250, 156, 65, 57), Icon::Plus, (!max).then_some(plus));
    }
    fn switch_line(&mut self, y: i32, label: &str, on: bool, cmd: Command) {
        self.button(r(24, y, 672, 60), PAPER, Some(LINE), cmd);
        self.label(r(44, y + 2, 545, 56), label, 28, true, TEXT);
        self.toggle(621, y + 15, on, SKY);
    }
    fn captions(&mut self, v: &View, l: Lang, dialogue: &[crate::captions::Row]) {
        let c = &v.cfg;
        let font = c.n("/overlay/font_size", 27.);
        let width = c.n("/overlay/width_m", 0.9);
        self.stepper(
            24,
            l.t("오버레이 글자", "Overlay text", "字幕の文字", "字幕字号"),
            format!("{font:.0} px"),
            Command::Font(-1),
            Command::Font(1),
            font <= 18.,
            font >= 72.,
        );
        self.stepper(
            368,
            l.t("자막판 너비", "Panel width", "字幕枠の幅", "字幕板宽度"),
            format!("{width:.2} m"),
            Command::Scale(-1),
            Command::Scale(1),
            width <= 0.45,
            width >= 1.6,
        );
        self.switch_line(
            243,
            l.t("원문 표시", "Show original text", "原文を表示", "显示原文"),
            c.b("/overlay/show_source"),
            Command::Original,
        );
        self.surface(r(24, 311, 672, 80), 12, INK, Some(LINE), None);
        self.label(
            r(40, 313, 640, 20),
            l.t("Последние реплики", "Recent conversation", "最近の会話", "最近对话"),
            17,
            true,
            MUTE,
        );
        if dialogue.is_empty() {
            self.label(
                r(40, 336, 640, 48),
                l.t(
                    "Здесь появятся оригинал и перевод диалога.",
                    "Original speech and translations will appear here.",
                    "原文と翻訳がここに表示されます。",
                    "原文和译文会显示在这里。",
                ),
                16,
                false,
                MUTE,
            );
        } else {
            self.transcript(r(40, 335, 640, 52), dialogue, 13);
        }
    }
    fn placement(&mut self, m: &Menu, v: &View, l: Lang) {
        for (i, (panel, id, label, subtitle, enabled)) in [
            (
                Panel::Wrist,
                Icon::Wrist,
                l.t("손목 메뉴", "Wrist menu", "手首メニュー", "腕部菜单"),
                l.t(
                    "그립으로 이동",
                    "Grip to move",
                    "グリップで移動",
                    "握把移动",
                ),
                v.cfg.b("/wrist_ui/enabled"),
            ),
            (
                Panel::Captions,
                Icon::Captions,
                l.t("자막판", "Caption panel", "字幕パネル", "字幕板"),
                l.t(
                    "그립으로 이동 / 모서리로 크기 조정",
                    "Grip to move / drag a corner to resize",
                    "グリップで移動／角でサイズ変更",
                    "握把移动 / 拖动下角缩放",
                ),
                v.cfg.b("/overlay/enabled"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 99 + i as i32 * 145;
            let editing = m.edit == Some(panel);
            self.surface(
                r(24, y, 505, 131),
                12,
                if editing { SOFT } else { PAPER },
                Some(if editing { SKY } else { LINE }),
                enabled.then_some(Command::Edit(panel)),
            );
            self.icon(44, y + 19, 29, id, if enabled { SKY } else { MUTE });
            self.label(r(85, y + 9, 333, 49), label, 32, true, TEXT);
            self.toggle(454, y + 19, editing, SKY);
            self.label(r(44, y + 69, 462, 46), subtitle, 24, false, MUTE);
            self.surface(
                r(541, y, 155, 131),
                12,
                INK,
                Some(LINE),
                enabled.then_some(Command::Reset(panel)),
            );
            self.icon(605, y + 23, 29, Icon::Reset, MUTE);
            self.center(
                r(545, y + 67, 147, 39),
                l.t("초기화", "Reset", "リセット", "重置"),
                25,
                true,
                TEXT,
            );
        }
    }
    fn languages(&mut self, v: &View, l: Lang, inbound: bool, page: usize) {
        let list = available(v, inbound);
        let current = v.cfg.s(Config::target_path(inbound));
        let last = list.len().saturating_sub(1) / 9;
        let page = page.min(last);
        self.label(
            r(25, 93, 431, 51),
            l.t("번역할 언어", "Translate into", "翻訳先", "目标语言"),
            29,
            true,
            TEXT,
        );
        self.icon_button(
            r(469, 93, 59, 49),
            Icon::Back,
            page.checked_sub(1)
                .map(|p| Command::Open(Screen::Languages { inbound, page: p })),
        );
        self.center(
            r(531, 94, 100, 46),
            &format!("{} / {}", page + 1, last + 1),
            24,
            true,
            MUTE,
        );
        self.icon_button(
            r(637, 93, 59, 49),
            Icon::Next,
            (page < last).then_some(Command::Open(Screen::Languages {
                inbound,
                page: page + 1,
            })),
        );
        for (i, code) in list.iter().skip(page * 9).take(9).enumerate() {
            let x = 24 + (i % 3) as i32 * 228;
            let y = 156 + (i / 3) as i32 * 77;
            let sel = *code == current;
            self.button(
                r(x, y, 216, 65),
                if sel { SOFT } else { PAPER },
                Some(if sel { SKY } else { LINE }),
                Command::Target(inbound, (*code).into()),
            );
            self.center(
                r(x + 9, y + 2, 198, 61),
                lang_name_for(code, l),
                29,
                true,
                if sel { SKY } else { TEXT },
            );
        }
    }
    fn interface(&mut self, l: Lang) {
        for (i, code) in Lang::CODES.into_iter().enumerate() {
            let x = 24 + (i % 2) as i32 * 344;
            let y = 100 + (i / 2) as i32 * 144;
            let sel = Lang::new(code) == l;
            self.button(
                r(x, y, 328, 129),
                if sel { SOFT } else { PAPER },
                Some(if sel { SKY } else { LINE }),
                Command::Interface(code),
            );
            self.center(
                r(x + 18, y + 19, 292, 91),
                interface_lang_name(code),
                38,
                true,
                if sel { SKY } else { TEXT },
            );
        }
    }
    fn microphones(&mut self, m: &Menu, v: &View, l: Lang) {
        let status = match m.mic {
            MicStatus::Ready => l.t(
                "말해서 내 마이크 찾기",
                "Find my mic by speaking",
                "話してマイクを探す",
                "说话查找麦克风",
            ),
            MicStatus::Listening => l.t(
                "말해 보세요 / 찾기 취소",
                "Speak now / cancel search",
                "話してください／検索中止",
                "请说话 / 取消搜索",
            ),
            MicStatus::Loading => l.t(
                "장치 목록 읽는 중",
                "Reading devices",
                "一覧を取得中",
                "正在获取设备",
            ),
            MicStatus::NoSpeech => l.t(
                "음성 없음 / 다시 찾기",
                "No speech / try again",
                "音声なし／再検索",
                "未检测到声音 / 重试",
            ),
            MicStatus::Unavailable => l.t(
                "마이크 열기 실패 / 다시 찾기",
                "Mic unavailable / retry",
                "マイクを開けません／再検索",
                "麦克风不可用 / 重试",
            ),
        };
        self.surface(
            r(24, 94, 430, 55),
            10,
            SOFT,
            Some(SKY),
            (m.mic != MicStatus::Loading).then_some(Command::Listen),
        );
        self.icon(40, 108, 26, Icon::Mic, SKY);
        let found = m
            .detected
            .as_ref()
            .filter(|_| m.mic == MicStatus::Ready)
            .map(|name| format!("{}  {name}", l.t("찾음", "Found", "検出", "已找到")));
        self.label(
            r(77, 95, 365, 53),
            found.as_deref().unwrap_or(status),
            26,
            true,
            TEXT,
        );
        self.icon_button(r(465, 94, 55, 55), Icon::Refresh, Some(Command::List));
        let last = m.names.len().saturating_sub(1) / 4;
        self.icon_button(
            r(532, 94, 51, 55),
            Icon::Back,
            (m.mic_page > 0).then_some(Command::More(-1)),
        );
        self.center(
            r(584, 96, 61, 51),
            &format!("{}/{}", m.mic_page + 1, last + 1),
            20,
            false,
            MUTE,
        );
        self.icon_button(
            r(646, 94, 50, 55),
            Icon::Next,
            (m.mic_page < last).then_some(Command::More(1)),
        );
        let default = l.auto_mic();
        for (i, (id, name)) in std::iter::once(("", default))
            .chain(
                m.names
                    .iter()
                    .skip(m.mic_page * 4)
                    .take(4)
                    .map(|n| (n.as_str(), n.as_str())),
            )
            .enumerate()
        {
            let y = 158 + i as i32 * 46;
            let selected = v.cfg.s("/outbound/mic_device") == id;
            self.button(
                r(24, y, 672, 42),
                if selected { SOFT } else { PAPER },
                Some(if selected { MINT } else { LINE }),
                Command::Pick(id.into()),
            );
            if selected {
                self.icon(40, y + 10, 22, Icon::Check, MINT);
            }
            self.label(r(74, y + 1, 604, 40), name, 26, selected, TEXT);
        }
    }
    pub(super) fn body(&mut self, screen: Screen, m: &Menu, v: &View, l: Lang) {
        self.body_with_dialogue(screen, m, v, l, &[]);
    }
    pub(super) fn body_with_dialogue(
        &mut self,
        screen: Screen,
        m: &Menu,
        v: &View,
        l: Lang,
        dialogue: &[crate::captions::Row],
    ) {
        match screen {
            Screen::Live => self.live(v, l),
            Screen::Settings => self.settings(l),
            Screen::Placement => self.placement(m, v, l),
            Screen::Captions => self.captions(v, l, dialogue),
            Screen::Microphones => self.microphones(m, v, l),
            Screen::Voice { page } => self.voice(v, l, page),
            Screen::Languages { inbound, page } => self.languages(v, l, inbound, page),
            Screen::Interface => self.interface(l),
            Screen::System { page } => self.system(v, l, page),
            Screen::Voices { page } => self.voices(v, l, page),
        }
    }
    pub fn build(m: &Menu, v: &View, l: Lang) -> Self {
        Self::build_with_dialogue(m, v, l, &[])
    }
    pub fn build_with_dialogue(
        m: &Menu,
        v: &View,
        l: Lang,
        dialogue: &[crate::captions::Row],
    ) -> Self {
        let mut layout = Self::default();
        layout.header(m, v, l);
        layout.body_with_dialogue(m.screen, m, v, l, dialogue);
        layout.footer(m.screen, l, v);
        layout
    }
}


pub(crate) fn settings_page_for_issue(issue: &str, cfg: &Config) -> usize {
    let issue = issue.to_ascii_lowercase();
    if issue.contains("whisper") {
        0
    } else if issue.contains("tts")
        || issue.contains("kokoro")
        || issue.contains("piper")
        || issue.contains("голос")
        || issue.contains("озвуч")
    {
        2
    } else if issue.contains("voice kit") {
        if cfg.s("/stt/provider") == "voicekit" {
            0
        } else if cfg.s("/tts/provider") == "voicekit" {
            2
        } else {
            1
        }
    } else {
        1
    }
}

pub(super) fn live_status(v: &View, l: Lang) -> (String, Option<usize>) {
    for lane in v.routes.iter().flatten() {
        let issue = lane.issue.lock().clone();
        if !issue.is_empty() {
            return (
                format!("{} {}", l.t("Ошибка:", "Error:", "", ""), issue),
                Some(settings_page_for_issue(&issue, &v.cfg)),
            );
        }

        let audio = lane.audio_issue.lock().clone();
        if !audio.is_empty() {
            return (format!("{} {}", l.t("Аудио:", "Audio:", "", ""), audio), Some(0));
        }

        let provider = lane.provider_status.lock().clone();
        if !provider.is_empty() {
            return (provider, None);
        }
    }

    if v.mic_muted {
        return (
            l.t(
                "Микрофон отключён — перевод остаётся включён.",
                "Microphone muted — translation remains running.",
                "",
                "",
            )
            .into(),
            None,
        );
    }

    if v.running {
        for lane in v.routes.iter().flatten() {
            let phase = *lane.phase.lock();
            let text = match phase {
                crate::runtime::Phase::Opening => {
                    l.t("Подключение аудио...", "Opening audio...", "", "")
                }
                crate::runtime::Phase::WaitingApp => {
                    l.t("Ожидание приложения...", "Waiting for app...", "", "")
                }
                crate::runtime::Phase::Connecting => {
                    l.t(
                        "Распознавание / перевод / озвучка...",
                        "Recognizing / translating / synthesizing...",
                        "",
                        "",
                    )
                }
                crate::runtime::Phase::Retry => {
                    l.t("Повторное подключение...", "Reconnecting...", "", "")
                }
                crate::runtime::Phase::Stopped => {
                    l.t("Ожидает запуска...", "Waiting to start...", "", "")
                }
                crate::runtime::Phase::Listening => {
                    l.t("Ожидает речь...", "Listening for speech...", "", "")
                }
            };
            return (text.into(), None);
        }

        return (
            l.t(
                "Перевод включён, ожидание аудио...",
                "Translation enabled; waiting for audio...",
                "",
                "",
            )
            .into(),
            None,
        );
    }

    (
        l.t("Перевод остановлен", "Translation stopped", "", "").into(),
        None,
    )
}

pub(super) fn available(view: &View, inbound: bool) -> Vec<&str> {
    // Incoming player speech always targets Russian; do not expose target-language cycling.
    if inbound {
        return vec!["ru"];
    }
    let c = &view.cfg;
    let engine = c.engine(inbound);
    let favorites = c
        .data
        .pointer(if inbound {
            "/inbound/languages"
        } else {
            "/control/languages"
        })
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str());
    let current = c.s(Config::target_path(inbound));
    let mut result = Vec::new();
    for code in favorites
        .chain(["ko", "en", "ja", "zh-Hans", "zh-Hant", current])
        .chain(LANGUAGES.iter().map(|l| l.0))
    {
        if !code.is_empty()
            && !result.contains(&code)
            && crate::provider::supports_target(engine, code)
        {
            result.push(code);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, osc::Action};
    fn view() -> View {
        View {
            cfg: Config::default(),
            past_captions: Default::default(),
            conversation_cleared_at: None,
            routes: [None, None],
            outputs: vec![],
            running: true,
            mic_muted: false,
            tts_voices: Vec::new(),
            installing: false,
            install_name: String::new(),
            install_status: String::new(),
            system_redirect: None,
            system_error: String::new(),
        }
    }
    #[test]
    fn provider_errors_route_to_the_matching_system_page() {
        let cfg = Config::default();
        assert_eq!(settings_page_for_issue("Whisper model missing", &cfg), 0);
        assert_eq!(settings_page_for_issue("TTS voice is not installed", &cfg), 2);
        assert_eq!(settings_page_for_issue("MyMemory timed out", &cfg), 1);
        assert_eq!(
            settings_page_for_issue("Voice Kit API key missing", &cfg),
            if cfg.s("/stt/provider") == "voicekit" {
                0
            } else if cfg.s("/tts/provider") == "voicekit" {
                2
            } else {
                1
            }
        );
    }
    #[test]
    fn watch_targets_match_their_drawn_bounds_on_every_page() {
        let mut menu = Menu::default();
        menu.names = (1..=7).map(|i| format!("Mic {i}")).collect();
        for lang in [Lang::Ru, Lang::En] {
            for screen in [
                Screen::Live,
                Screen::Settings,
                Screen::Placement,
                Screen::Captions,
                Screen::Microphones,
                Screen::Interface,
                Screen::Voice { page: 0 },
                Screen::System { page: 0 },
                Screen::Voices { page: 0 },
                Screen::Languages {
                    inbound: true,
                    page: 0,
                },
            ] {
                menu.screen = screen;
                let layout = Layout::build(&menu, &view(), lang);
                for part in &layout.parts {
                    if let Part::Surface {
                        rect: b,
                        command: Some(cmd),
                        ..
                    } = part
                    {
                        let hit =
                            |x: f32, y: f32| layout.hit(x / WIDTH as f32, 1. - y / HEIGHT as f32);
                        assert_eq!(
                            hit((b.x + b.w / 2) as f32, (b.y + b.h / 2) as f32),
                            Some(cmd)
                        );
                        assert_ne!(hit(b.x as f32 + 0.1, b.y as f32 + 0.1), Some(cmd));
                        assert!(b.x >= 0 && b.y >= 0 && b.x + b.w <= WIDTH && b.y + b.h <= HEIGHT);
                    }
                }
                assert!(layout.hit(0.5, 0.5 / HEIGHT as f32).is_none());
            }
        }
    }
    #[test]
    fn both_panels_route_volume_and_paged_monitor_choices() {
        let mut v = view();
        v.outputs = (1..=6).map(|i| format!("Headset {i}")).collect();
        for dashboard in [false, true] {
            let mut menu = Menu::default();
            menu.press(Command::Open(Screen::Voice { page: 0 }), &v, dashboard);
            let target = |m: &Menu, x: f32, y: f32| {
                if dashboard {
                    super::super::dashboard::layout(m, &v, Lang::Ru)
                        .target_pixel(x + 232., y + 29.)
                        .map(|(_, cmd)| cmd.clone())
                } else {
                    Layout::build(m, &v, Lang::Ru)
                        .target_pixel(x, y)
                        .map(|(_, cmd)| cmd.clone())
                }
            };
            for (x, step) in [(430., -10), (660., 10)] {
                let cmd = target(&menu, x, 120.).unwrap();
                assert!(
                    matches!(menu.press(cmd, &v, dashboard), Some(Action::VoiceVolume(n)) if n == step)
                );
            }
            let cmd = target(&menu, 665., 180.).unwrap();
            menu.press(cmd, &v, dashboard);
            let cmd = target(&menu, 150., 276.).unwrap();
            assert!(
                matches!(menu.press(cmd, &v, dashboard), Some(Action::VoiceMonitor(n)) if n == "Headset 4")
            );
            let cmd = target(&menu, 150., 232.).unwrap();
            assert!(
                matches!(menu.press(cmd, &v, dashboard), Some(Action::VoiceMonitor(n)) if n.is_empty())
            );
        }
    }
    #[test]
    fn console_has_mute_russian_captions_and_system_settings_dispatch() {
        let mut menu = Menu::default();
        let v = view();
        let layout = Layout::build(&menu, &v, Lang::Ru);
        let at = |layout: &Layout, x: f32, y: f32| {
            layout.hit(x / WIDTH as f32, 1. - y / HEIGHT as f32).cloned()
        };
        assert_eq!(at(&layout, 120., 140.), Some(Command::Lane(0)));
        assert_eq!(at(&layout, 480., 140.), Some(Command::Lane(1)));
        assert!(
            at(&layout, 550., 292.).is_none(),
            "incoming Russian captions must not open a language picker"
        );
        assert!(matches!(
            menu.press(at(&layout, 324., 375.).unwrap(), &v, false),
            Some(Action::MicrophoneMute(true))
        ));
        assert!(matches!(
            menu.press(at(&layout, 604., 47.).unwrap(), &v, false),
            Some(Action::StopSession)
        ));
        menu.press(Command::Open(Screen::Settings), &v, false);
        menu.press(Command::Open(Screen::System { page: 0 }), &v, false);
        assert!(matches!(menu.screen, Screen::System { page: 0 }));
        assert!(matches!(
            menu.press(Command::SystemSetting { path: "/stt/provider", value: "whisper" }, &v, false),
            Some(Action::SystemSetting { path: "/stt/provider", value }) if value == "whisper"
        ));
        assert!(matches!(
            menu.press(Command::TtsVoice { voice: "af_heart".into(), language: "en-US".into() }, &v, false),
            Some(Action::TtsVoice { voice, language }) if voice == "af_heart" && language == "en-US"
        ));
    }
}
