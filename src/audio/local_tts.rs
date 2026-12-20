//! Local Kokoro and Piper speech synthesis with per-voice installers.
use super::install::{
    InstallProgress, TEMP_DOWNLOAD_PREFIX, cleanup_download_temps,
    cleanup_removing_files, remove_file_transactionally,
    remove_stale_artifact, report_progress,
};
use anyhow::{Context, Result, bail, ensure};
use parking_lot::Mutex;
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, OnceLock, Weak, mpsc::Sender},
    time::Duration,
};

const KOKORO_MODEL_URL: &str =
    "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/kokoro-v1.0.int8.onnx";
const KOKORO_MODEL_SHA256: &str =
    "ae315a79b623f244700e4afb9246c46a26066782e049ba174bf3ba433970ee9c";
const KOKORO_MODEL_FILE: &str = "kokoro-v1.0.int8.onnx";
const KOKORO_MODEL_SIZE: u64 = 114_119_327;
const KOKORO_ZH_MODEL_URL: &str =
    "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/kokoro-v1.1-zh.int8.onnx";
const KOKORO_ZH_MODEL_SHA256: &str =
    "11751c087b4bbeed031e2b687b11dda698bd27ba0509472f960b57f835a999f7";
const KOKORO_ZH_MODEL_FILE: &str = "kokoro-v1.1-zh.int8.onnx";
const KOKORO_ZH_MODEL_SIZE: u64 = 114_120_125;
const KOKORO_MODEL_MAX: usize = 130 * 1024 * 1024;
const KOKORO_PACKAGE_VERSION: &str = "0.6.1";
const KOKORO_VOICE_MAX: usize = 600 * 1024;
const PIPER_CATALOG_URL: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/voices.json?download=true";
const PIPER_PACKAGE_VERSION: &str = "1.9.2";

static KOKORO_WORKERS: OnceLock<Mutex<HashMap<String, Weak<Mutex<KokoroWorker>>>>> = OnceLock::new();
static PIPER_WORKERS: OnceLock<Mutex<HashMap<String, Weak<Mutex<PiperWorker>>>>> = OnceLock::new();

#[derive(Clone, Debug)]
pub struct PiperVoiceInfo {
    pub id: String,
    pub language_code: String,
    pub language_name: String,
    pub country_name: String,
    pub voice_name: String,
    pub quality: String,
    pub model_file: String,
    pub config_file: String,
    pub model_size: u64,
    pub config_size: u64,
    pub speakers: Vec<(u32, String)>,
}

impl PiperVoiceInfo {
    pub fn label(&self, lang: crate::labels::Lang) -> String {
        let name = localized_voice_name(&self.voice_name, lang);
        let quality = localized_voice_quality(&self.quality, lang);
        format!("{name} · {quality}")
    }

    pub fn language_label(&self, lang: crate::labels::Lang) -> String {
        if lang == crate::labels::Lang::En {
            return self.language_name.clone();
        }
        let language = russian_language_name(&self.language_code, &self.language_name);
        let country = russian_country_name(&self.country_name);
        if country.is_empty() {
            language
        } else {
            format!("{language} ({country})")
        }
    }
}

#[derive(Clone, Debug)]
pub struct KokoroVoiceInfo {
    pub id: &'static str,
    pub language_code: &'static str,
    pub language_name: &'static str,
    pub language_name_ru: &'static str,
    pub voice_name: &'static str,
    pub voice_name_ru: &'static str,
}

pub fn localized_voice_name(name: &str, lang: crate::labels::Lang) -> String {
    if lang == crate::labels::Lang::En {
        name.to_owned()
    } else {
        russian_voice_name(name)
    }
}

pub fn localized_speaker_name(name: &str, lang: crate::labels::Lang) -> String {
    if lang == crate::labels::Lang::En {
        return name.to_owned();
    }
    let lower = name.trim().to_ascii_lowercase();
    if let Some(number) = lower.strip_prefix("speaker ")
        .or_else(|| lower.strip_prefix("speaker_"))
    {
        return format!("Спикер {}", number.trim());
    }
    localized_voice_name(name, lang)
}

fn localized_voice_quality(quality: &str, lang: crate::labels::Lang) -> String {
    if lang == crate::labels::Lang::En {
        return quality.replace('_', " ");
    }
    match quality.to_ascii_lowercase().as_str() {
        "x_low" => "очень низкое качество".to_owned(),
        "low" => "низкое качество".to_owned(),
        "medium" => "среднее качество".to_owned(),
        "high" => "высокое качество".to_owned(),
        _ => russian_voice_name(quality),
    }
}

fn russian_language_name(code: &str, fallback: &str) -> String {
    let language = code.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    match language.as_str() {
        "af" => "Африкаанс",
        "ar" => "Арабский",
        "bg" => "Болгарский",
        "bn" => "Бенгальский",
        "bs" => "Боснийский",
        "ca" => "Каталанский",
        "cs" => "Чешский",
        "da" => "Датский",
        "de" => "Немецкий",
        "el" => "Греческий",
        "en" => "Английский",
        "es" => "Испанский",
        "et" => "Эстонский",
        "eu" => "Баскский",
        "fa" => "Персидский",
        "fi" => "Финский",
        "fr" => "Французский",
        "ga" => "Ирландский",
        "gu" => "Гуджарати",
        "he" => "Иврит",
        "hi" => "Хинди",
        "hr" => "Хорватский",
        "hu" => "Венгерский",
        "id" => "Индонезийский",
        "is" => "Исландский",
        "it" => "Итальянский",
        "ja" => "Японский",
        "ka" => "Грузинский",
        "kk" => "Казахский",
        "ko" => "Корейский",
        "la" => "Латинский",
        "lb" => "Люксембургский",
        "lt" => "Литовский",
        "lv" => "Латышский",
        "mk" => "Македонский",
        "ml" => "Малаялам",
        "mr" => "Маратхи",
        "ms" => "Малайский",
        "ne" => "Непальский",
        "nl" => "Нидерландский",
        "no" => "Норвежский",
        "pl" => "Польский",
        "pt" => "Португальский",
        "ro" => "Румынский",
        "rw" => "Киньяруанда",
        "sk" => "Словацкий",
        "sl" => "Словенский",
        "sr" => "Сербский",
        "sv" => "Шведский",
        "sw" => "Суахили",
        "ta" => "Тамильский",
        "te" => "Телугу",
        "tr" => "Турецкий",
        "uk" => "Украинский",
        "ur" => "Урду",
        "uz" => "Узбекский",
        "vi" => "Вьетнамский",
        "yo" => "Йоруба",
        "zh" => "Китайский",
        _ => {
            let base = fallback.split('(').next().unwrap_or(fallback).trim();
            return russian_voice_name(base);
        }
    }.to_owned()
}

fn russian_country_name(country: &str) -> String {
    match country.trim() {
        "" => String::new(),
        "United States" => "США".to_owned(),
        "United Kingdom" => "Великобритания".to_owned(),
        "United Arab Emirates" => "ОАЭ".to_owned(),
        "South Africa" => "ЮАР".to_owned(),
        "New Zealand" => "Новая Зеландия".to_owned(),
        "Czech Republic" | "Czechia" => "Чехия".to_owned(),
        "The Netherlands" | "Netherlands" => "Нидерланды".to_owned(),
        "Brazil" => "Бразилия".to_owned(),
        "Portugal" => "Португалия".to_owned(),
        "Spain" => "Испания".to_owned(),
        "France" => "Франция".to_owned(),
        "Germany" => "Германия".to_owned(),
        "Italy" => "Италия".to_owned(),
        "India" => "Индия".to_owned(),
        "Japan" => "Япония".to_owned(),
        "China" => "Китай".to_owned(),
        "Taiwan" => "Тайвань".to_owned(),
        "Hong Kong" => "Гонконг".to_owned(),
        "Canada" => "Канада".to_owned(),
        "Australia" => "Австралия".to_owned(),
        "Ireland" => "Ирландия".to_owned(),
        "Mexico" => "Мексика".to_owned(),
        "Argentina" => "Аргентина".to_owned(),
        "Chile" => "Чили".to_owned(),
        "Colombia" => "Колумбия".to_owned(),
        "Peru" => "Перу".to_owned(),
        "Finland" => "Финляндия".to_owned(),
        "Sweden" => "Швеция".to_owned(),
        "Norway" => "Норвегия".to_owned(),
        "Denmark" => "Дания".to_owned(),
        "Iceland" => "Исландия".to_owned(),
        "Poland" => "Польша".to_owned(),
        "Ukraine" => "Украина".to_owned(),
        "Belgium" => "Бельгия".to_owned(),
        "Switzerland" => "Швейцария".to_owned(),
        "Austria" => "Австрия".to_owned(),
        "Turkey" | "Türkiye" => "Турция".to_owned(),
        "Georgia" => "Грузия".to_owned(),
        "Kazakhstan" => "Казахстан".to_owned(),
        "Uzbekistan" => "Узбекистан".to_owned(),
        "Nepal" => "Непал".to_owned(),
        "Bangladesh" => "Бангладеш".to_owned(),
        "Kenya" => "Кения".to_owned(),
        "Tanzania" => "Танзания".to_owned(),
        "Rwanda" => "Руанда".to_owned(),
        "Nigeria" => "Нигерия".to_owned(),
        "Ghana" => "Гана".to_owned(),
        "Indonesia" => "Индонезия".to_owned(),
        "Malaysia" => "Малайзия".to_owned(),
        "Philippines" => "Филиппины".to_owned(),
        "South Korea" => "Южная Корея".to_owned(),
        "Greece" => "Греция".to_owned(),
        "Romania" => "Румыния".to_owned(),
        "Bulgaria" => "Болгария".to_owned(),
        "Serbia" => "Сербия".to_owned(),
        "Croatia" => "Хорватия".to_owned(),
        "Slovakia" => "Словакия".to_owned(),
        "Slovenia" => "Словения".to_owned(),
        "Hungary" => "Венгрия".to_owned(),
        "Lithuania" => "Литва".to_owned(),
        "Latvia" => "Латвия".to_owned(),
        "Estonia" => "Эстония".to_owned(),
        "Luxembourg" => "Люксембург".to_owned(),
        "Israel" => "Израиль".to_owned(),
        other => russian_voice_name(other),
    }
}

fn russian_voice_name(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let known = match lower.as_str() {
        "amy" => Some("Эми"),
        "alan" => Some("Алан"),
        "lessac" => Some("Лессак"),
        "ljspeech" => Some("Эл Джей Спич"),
        "libritts" => Some("ЛибриТТС"),
        "kristin" => Some("Кристин"),
        "cori" => Some("Кори"),
        "jenny" => Some("Дженни"),
        "john" => Some("Джон"),
        "karen" => Some("Карен"),
        "david" => Some("Дэвид"),
        "danny" => Some("Дэнни"),
        "kusal" => Some("Кусал"),
        "anna" => Some("Анна"),
        "carlfm" => Some("Карл FM"),
        "nathalie" => Some("Натали"),
        "ryan" => Some("Райан"),
        "norman" => Some("Норман"),
        "hfc_female" => Some("Женский голос HFC"),
        "hfc_male" => Some("Мужской голос HFC"),
        "male" | "male voice" => Some("Мужской голос"),
        "female" | "female voice" => Some("Женский голос"),
        "default" | "default voice" => Some("По умолчанию"),
        "en_us-lessac-medium" => Some("Лессак"),
        "en_us-lessac-high" => Some("Лессак"),
        "en_us-amy-medium" => Some("Эми"),
        "en_gb-alan-medium" => Some("Алан"),
        "en_gb-alan-low" => Some("Алан"),
        "en_gb-alan-high" => Some("Алан"),
        _ => None,
    };
    if let Some(value) = known {
        return value.to_owned();
    }
    transliterate_latin_name(name)
}

fn transliterate_latin_name(name: &str) -> String {
    let chars = name.trim().to_lowercase().chars().collect::<Vec<_>>();
    let mut output = String::new();
    let mut index = 0;
    while index < chars.len() {
        let pair = if index + 1 < chars.len() {
            format!("{}{}", chars[index], chars[index + 1])
        } else {
            String::new()
        };
        let replacement = match pair.as_str() {
            "ch" => Some("ч"),
            "sh" => Some("ш"),
            "zh" => Some("ж"),
            "kh" => Some("х"),
            "ph" => Some("ф"),
            "th" => Some("т"),
            "qu" => Some("кв"),
            "ck" => Some("к"),
            "ee" => Some("и"),
            "oo" => Some("у"),
            "ou" => Some("ау"),
            "ow" => Some("оу"),
            "ai" | "ay" | "ey" => Some("эй"),
            "ea" | "ie" => Some("и"),
            _ => None,
        };
        if let Some(replacement) = replacement {
            output.push_str(replacement);
            index += 2;
            continue;
        }
        let next = chars.get(index + 1).copied();
        let current = chars[index];
        match current {
            'a' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => output.push('а'),
            'b' => output.push('б'),
            'c' => output.push(if matches!(next, Some('e' | 'i' | 'y')) { 'с' } else { 'к' }),
            'd' => output.push('д'),
            'e' | 'é' | 'è' | 'ê' | 'ë' => output.push('е'),
            'f' => output.push('ф'),
            'g' => {
                if matches!(next, Some('e' | 'i' | 'y')) {
                    output.push_str("дж");
                } else {
                    output.push('г');
                }
            }
            'h' => output.push('х'),
            'i' | 'í' | 'ì' | 'î' | 'ï' => output.push('и'),
            'j' => output.push_str("дж"),
            'k' => output.push('к'),
            'l' | 'ł' => output.push('л'),
            'm' => output.push('м'),
            'n' => output.push('н'),
            'ñ' => output.push_str("нь"),
            'o' | 'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => output.push('о'),
            'p' => output.push('п'),
            'q' => output.push('к'),
            'r' => output.push('р'),
            's' => output.push('с'),
            'ß' => output.push_str("сс"),
            't' => output.push('т'),
            'u' | 'ú' | 'ù' | 'û' | 'ü' => output.push('у'),
            'v' | 'w' => output.push('в'),
            'x' => output.push_str("кс"),
            'y' => output.push('й'),
            'z' => output.push('з'),
            '-' | '_' => output.push(' '),
            ' ' | '\'' | '.' | '0'..='9' => output.push(current),
            other => output.push(other),
        }
        index += 1;
    }
    let mut chars = output.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => name.to_owned(),
    }
}

pub const KOKORO_VOICES: &[KokoroVoiceInfo] = &[
    KokoroVoiceInfo { id: "af_alloy", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Alloy", voice_name_ru: "Аллой" },
    KokoroVoiceInfo { id: "af_aoede", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Aoede", voice_name_ru: "Аоде" },
    KokoroVoiceInfo { id: "af_bella", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Bella", voice_name_ru: "Белла" },
    KokoroVoiceInfo { id: "af_heart", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Heart", voice_name_ru: "Харт" },
    KokoroVoiceInfo { id: "af_jessica", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Jessica", voice_name_ru: "Джессика" },
    KokoroVoiceInfo { id: "af_kore", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Kore", voice_name_ru: "Коре" },
    KokoroVoiceInfo { id: "af_nicole", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Nicole", voice_name_ru: "Николь" },
    KokoroVoiceInfo { id: "af_nova", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Nova", voice_name_ru: "Нова" },
    KokoroVoiceInfo { id: "af_river", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "River", voice_name_ru: "Ривер" },
    KokoroVoiceInfo { id: "af_sarah", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Sarah", voice_name_ru: "Сара" },
    KokoroVoiceInfo { id: "af_sky", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Sky", voice_name_ru: "Скай" },
    KokoroVoiceInfo { id: "am_adam", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Adam", voice_name_ru: "Адам" },
    KokoroVoiceInfo { id: "am_echo", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Echo", voice_name_ru: "Эхо" },
    KokoroVoiceInfo { id: "am_eric", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Eric", voice_name_ru: "Эрик" },
    KokoroVoiceInfo { id: "am_fenrir", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Fenrir", voice_name_ru: "Фенрир" },
    KokoroVoiceInfo { id: "am_liam", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Liam", voice_name_ru: "Лиам" },
    KokoroVoiceInfo { id: "am_michael", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Michael", voice_name_ru: "Майкл" },
    KokoroVoiceInfo { id: "am_onyx", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Onyx", voice_name_ru: "Оникс" },
    KokoroVoiceInfo { id: "am_puck", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Puck", voice_name_ru: "Пак" },
    KokoroVoiceInfo { id: "am_santa", language_code: "en-US", language_name: "English (US)", language_name_ru: "Английский (США)", voice_name: "Santa", voice_name_ru: "Санта" },
    KokoroVoiceInfo { id: "bf_alice", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "Alice", voice_name_ru: "Алиса" },
    KokoroVoiceInfo { id: "bf_emma", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "Emma", voice_name_ru: "Эмма" },
    KokoroVoiceInfo { id: "bf_isabella", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "Isabella", voice_name_ru: "Изабелла" },
    KokoroVoiceInfo { id: "bf_lily", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "Lily", voice_name_ru: "Лили" },
    KokoroVoiceInfo { id: "bm_daniel", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "Daniel", voice_name_ru: "Дэниел" },
    KokoroVoiceInfo { id: "bm_fable", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "Fable", voice_name_ru: "Фейбл" },
    KokoroVoiceInfo { id: "bm_george", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "George", voice_name_ru: "Джордж" },
    KokoroVoiceInfo { id: "bm_lewis", language_code: "en-GB", language_name: "English (UK)", language_name_ru: "Английский (Великобритания)", voice_name: "Lewis", voice_name_ru: "Льюис" },
    KokoroVoiceInfo { id: "ef_dora", language_code: "es", language_name: "Spanish", language_name_ru: "Испанский", voice_name: "Dora", voice_name_ru: "Дора" },
    KokoroVoiceInfo { id: "em_alex", language_code: "es", language_name: "Spanish", language_name_ru: "Испанский", voice_name: "Alex", voice_name_ru: "Алекс" },
    KokoroVoiceInfo { id: "em_santa", language_code: "es", language_name: "Spanish", language_name_ru: "Испанский", voice_name: "Santa", voice_name_ru: "Санта" },
    KokoroVoiceInfo { id: "ff_siwis", language_code: "fr", language_name: "French", language_name_ru: "Французский", voice_name: "Siwis", voice_name_ru: "Сивис" },
    KokoroVoiceInfo { id: "hf_alpha", language_code: "hi", language_name: "Hindi", language_name_ru: "Хинди", voice_name: "Alpha", voice_name_ru: "Альфа" },
    KokoroVoiceInfo { id: "hf_beta", language_code: "hi", language_name: "Hindi", language_name_ru: "Хинди", voice_name: "Beta", voice_name_ru: "Бета" },
    KokoroVoiceInfo { id: "hm_omega", language_code: "hi", language_name: "Hindi", language_name_ru: "Хинди", voice_name: "Omega", voice_name_ru: "Омега" },
    KokoroVoiceInfo { id: "hm_psi", language_code: "hi", language_name: "Hindi", language_name_ru: "Хинди", voice_name: "Psi", voice_name_ru: "Пси" },
    KokoroVoiceInfo { id: "if_sara", language_code: "it", language_name: "Italian", language_name_ru: "Итальянский", voice_name: "Sara", voice_name_ru: "Сара" },
    KokoroVoiceInfo { id: "im_nicola", language_code: "it", language_name: "Italian", language_name_ru: "Итальянский", voice_name: "Nicola", voice_name_ru: "Никола" },
    KokoroVoiceInfo { id: "jf_alpha", language_code: "ja", language_name: "Japanese", language_name_ru: "Японский", voice_name: "Alpha", voice_name_ru: "Альфа" },
    KokoroVoiceInfo { id: "jf_gongitsune", language_code: "ja", language_name: "Japanese", language_name_ru: "Японский", voice_name: "Gongitsune", voice_name_ru: "Гонгицунэ" },
    KokoroVoiceInfo { id: "jf_nezumi", language_code: "ja", language_name: "Japanese", language_name_ru: "Японский", voice_name: "Nezumi", voice_name_ru: "Незуми" },
    KokoroVoiceInfo { id: "jf_tebukuro", language_code: "ja", language_name: "Japanese", language_name_ru: "Японский", voice_name: "Tebukuro", voice_name_ru: "Тэбукуро" },
    KokoroVoiceInfo { id: "jm_kumo", language_code: "ja", language_name: "Japanese", language_name_ru: "Японский", voice_name: "Kumo", voice_name_ru: "Кумо" },
    KokoroVoiceInfo { id: "pf_dora", language_code: "pt-BR", language_name: "Portuguese (Brazil)", language_name_ru: "Португальский (Бразилия)", voice_name: "Dora", voice_name_ru: "Дора" },
    KokoroVoiceInfo { id: "pm_alex", language_code: "pt-BR", language_name: "Portuguese (Brazil)", language_name_ru: "Португальский (Бразилия)", voice_name: "Alex", voice_name_ru: "Алекс" },
    KokoroVoiceInfo { id: "pm_santa", language_code: "pt-BR", language_name: "Portuguese (Brazil)", language_name_ru: "Португальский (Бразилия)", voice_name: "Santa", voice_name_ru: "Санта" },
    KokoroVoiceInfo { id: "zf_xiaobei", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Xiaobei", voice_name_ru: "Сяобэй" },
    KokoroVoiceInfo { id: "zf_xiaoni", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Xiaoni", voice_name_ru: "Сяони" },
    KokoroVoiceInfo { id: "zf_xiaoxiao", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Xiaoxiao", voice_name_ru: "Сяосяо" },
    KokoroVoiceInfo { id: "zf_xiaoyi", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Xiaoyi", voice_name_ru: "Сяои" },
    KokoroVoiceInfo { id: "zm_yunjian", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Yunjian", voice_name_ru: "Юньцзянь" },
    KokoroVoiceInfo { id: "zm_yunxi", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Yunxi", voice_name_ru: "Юньси" },
    KokoroVoiceInfo { id: "zm_yunxia", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Yunxia", voice_name_ru: "Юнься" },
    KokoroVoiceInfo { id: "zm_yunyang", language_code: "zh", language_name: "Chinese (Mandarin)", language_name_ru: "Китайский (мандарин)", voice_name: "Yunyang", voice_name_ru: "Юньян" },
];

pub fn kokoro_languages(lang: crate::labels::Lang) -> Vec<(&'static str, &'static str)> {
    let mut languages = BTreeMap::new();
    for voice in KOKORO_VOICES {
        let name = if lang == crate::labels::Lang::Ru {
            voice.language_name_ru
        } else {
            voice.language_name
        };
        languages.insert(voice.language_code, name);
    }
    languages.into_iter().collect()
}

fn kokoro_model_spec(language_code: &str) -> (&'static str, &'static str, &'static str, u64) {
    if language_code == "zh" {
        (
            KOKORO_ZH_MODEL_URL,
            KOKORO_ZH_MODEL_SHA256,
            KOKORO_ZH_MODEL_FILE,
            KOKORO_ZH_MODEL_SIZE,
        )
    } else {
        (
            KOKORO_MODEL_URL,
            KOKORO_MODEL_SHA256,
            KOKORO_MODEL_FILE,
            KOKORO_MODEL_SIZE,
        )
    }
}

pub fn kokoro_voice_installed(voice: &str) -> bool {
    let Some(info) = KOKORO_VOICES.iter().find(|item| item.id == voice) else {
        return false;
    };
    let Ok(root) = tts_root() else { return false };
    let voice_path = root.join("kokoro").join(format!("{voice}.bin"));
    let (_, _, model_file, model_size) = kokoro_model_spec(info.language_code);
    let model_path = root.join("kokoro").join(model_file);
    let runtime = root.join("kokoro").join("runtime");
    voice_path.is_file()
        && fs::metadata(&voice_path).map(|m| m.len() == 522_240).unwrap_or(false)
        && model_path.is_file()
        && fs::metadata(model_path).map(|m| m.len() == model_size).unwrap_or(false)
        && runtime.join("kokoro_onnx").is_dir()
        && runtime.join("onnxruntime").is_dir()
}

pub async fn install_kokoro_voice(
    voice: &str,
    progress: Option<Sender<InstallProgress>>,
) -> Result<()> {
    let info = KOKORO_VOICES.iter().find(|item| item.id == voice)
        .context("Неизвестный голос Kokoro")?;
    let root = tts_root()?.join("kokoro");
    fs::create_dir_all(&root)?;
    report_progress(progress.as_ref(), "Подготовка Kokoro", 0, None);
    let runtime_base = tts_root()?;
    let progress_stage = progress.clone();
    tokio::task::spawn_blocking(move || ensure_kokoro_runtime(&runtime_base, progress_stage.as_ref()))
        .await??;

    let (model_url, model_sha256, model_file, model_size) =
        kokoro_model_spec(info.language_code);
    let model_path = root.join(model_file);
    let model_valid = if model_path.is_file() {
        let path = model_path.clone();
        let expected = model_sha256.to_owned();
        tokio::task::spawn_blocking(move || file_sha256(&path))
            .await??
            .eq_ignore_ascii_case(&expected)
    } else {
        false
    };
    if !model_valid {
        download_file(
            model_url,
            &model_path,
            KOKORO_MODEL_MAX,
            Some(model_sha256),
            Some(model_size),
            progress.as_ref(),
            if info.language_code == "zh" {
                "Загрузка китайской модели Kokoro"
            } else {
                "Загрузка модели Kokoro"
            },
        ).await?;
    }
    let voice_path = root.join(format!("{}.bin", info.id));
    if !voice_path.is_file() || fs::metadata(&voice_path)?.len() != 522_240 {
        let url = format!(
            "https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/main/voices/{}.bin",
            info.id
        );
        download_file(
            &url,
            &voice_path,
            KOKORO_VOICE_MAX,
            None,
            Some(522_240),
            progress.as_ref(),
            &format!("Загрузка голоса Kokoro: {}", info.voice_name),
        ).await?;
    }
    report_progress(progress.as_ref(), "Проверка голоса Kokoro", 0, None);
    let voice_id = info.id.to_owned();
    let language = kokoro_onnx_language(info.language_code)?;
    let model = model_path.clone();
    let voice = voice_path.clone();
    let runtime = root.join("runtime");
    let worker = tokio::time::timeout(
        Duration::from_secs(120),
        tokio::task::spawn_blocking(move || {
            KokoroWorker::start(voice_id, language, model, voice, runtime)
        }),
    )
    .await
    .context("Проверка голоса Kokoro превысила 2 минуты")???;
    drop(worker);
    report_progress(progress.as_ref(), "Голос Kokoro установлен", 1, Some(1));
    Ok(())
}

fn remove_kokoro_voice_files(root: &Path, voice: &str) -> Result<()> {
    let path = root.join(format!("{voice}.bin"));
    let packed = root.join(format!("{voice}.npz"));
    remove_file_transactionally(&path)?;
    remove_file_transactionally(&packed)?;
    ensure!(
        !path.exists() && !packed.exists(),
        "Голос Kokoro {voice} не удалён полностью"
    );
    Ok(())
}

pub fn remove_kokoro_voice(voice: &str) -> Result<()> {
    ensure!(KOKORO_VOICES.iter().any(|item| item.id == voice), "Неизвестный голос Kokoro");
    ensure!(
        !KOKORO_WORKERS.get().is_some_and(|cache| {
            cache.lock().get(voice).and_then(Weak::upgrade).is_some()
        }),
        "Останови перевод перед удалением активного голоса Kokoro"
    );
    let root = tts_root()?.join("kokoro");
    remove_kokoro_voice_files(&root, voice)?;
    ensure!(!kokoro_voice_installed(voice), "Голос Kokoro всё ещё определяется как установленный");
    Ok(())
}

/// Remove incomplete Python package installs, orphaned downloads, and deletion
/// tombstones left by an interrupted shutdown.
pub fn recover_interrupted_installs() -> Result<()> {
    let root = tts_root()?;
    for engine in ["kokoro", "piper"] {
        remove_stale_artifact(&root.join(format!("{engine}.removing")))?;
        let engine_root = root.join(engine);
        if !engine_root.exists() {
            continue;
        }
        cleanup_download_temps(&engine_root)?;
        cleanup_removing_files(&engine_root)?;
        remove_stale_artifact(&engine_root.join("runtime.installing"))?;

        let runtime = engine_root.join("runtime");
        let package = if engine == "kokoro" { "kokoro_onnx" } else { "piper_tts" };
        let runtime_valid = runtime.join(package).is_dir()
            && runtime.join("onnxruntime").is_dir();
        if runtime.exists() && !runtime_valid {
            remove_stale_artifact(&runtime)?;
        }

        if engine == "piper" {
            let voices = engine_root.join("voices");
            cleanup_download_temps(&voices)?;
            cleanup_removing_files(&voices)?;
        }
    }
    Ok(())
}

pub async fn load_piper_catalog() -> Result<Vec<PiperVoiceInfo>> {
    let root = tts_root()?.join("piper");
    fs::create_dir_all(&root)?;
    let cache = root.join("voices.json");
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(35))
        .build()?;
    let response = client.get(PIPER_CATALOG_URL).send().await;
    let bytes = match response {
        Ok(response) if response.status().is_success() => {
            let bytes = response.bytes().await?;
            ensure!(!bytes.is_empty(), "Каталог Piper получен пустым");
            let parent = cache.parent().context("У кеша каталога Piper нет папки")?;
            let mut temp = tempfile::Builder::new()
                .prefix(TEMP_DOWNLOAD_PREFIX)
                .tempfile_in(parent)?;
            temp.write_all(&bytes)?;
            temp.as_file().sync_all()?;
            if cache.exists() {
                fs::remove_file(&cache)?;
            }
            temp.persist(&cache).map_err(|error| error.error)?;
            bytes.to_vec()
        }
        Ok(response) => {
            if cache.is_file() {
                fs::read(&cache)?
            } else {
                bail!("Каталог Piper: HTTP {}", response.status());
            }
        }
        Err(error) => {
            if cache.is_file() {
                fs::read(&cache)?
            } else {
                return Err(error).context("Не удалось загрузить список голосов Piper");
            }
        }
    };
    parse_piper_catalog(&bytes)
}

fn parse_piper_catalog(bytes: &[u8]) -> Result<Vec<PiperVoiceInfo>> {
    let catalog: Value = serde_json::from_slice(bytes).context("Каталог Piper содержит некорректный JSON")?;
    let mut voices = Vec::new();
    let Some(entries) = catalog.as_object() else {
        bail!("Неподдерживаемый формат каталога Piper");
    };
    for (id, value) in entries {
        let language = &value["language"];
        let language_code = language["code"].as_str().unwrap_or("").trim().to_owned();
        if language_code.is_empty()
            || language_code.to_ascii_lowercase().starts_with("ru")
            || !valid_voice_id(id)
        {
            continue;
        }
        let Some(files) = value["files"].as_object() else { continue };
        let Some((model_file, model_meta)) = files.iter().find(|(path, _)| path.ends_with(".onnx")) else { continue };
        let config_file = format!("{model_file}.json");
        let Some(config_meta) = files.get(&config_file) else { continue };
        let model_size = model_meta["size_bytes"].as_u64().unwrap_or(0);
        let config_size = config_meta["size_bytes"].as_u64().unwrap_or(0);
        if model_size == 0
            || config_size == 0
            || model_size > 600 * 1024 * 1024
            || config_size > 1024 * 1024
        {
            continue;
        }
        let mut speakers = Vec::new();
        if let Some(map) = value["speaker_id_map"].as_object() {
            for (name, speaker_id) in map {
                if let Some(id) = speaker_id.as_u64().and_then(|v| u32::try_from(v).ok()) {
                    speakers.push((id, name.clone()));
                }
            }
        }
        speakers.sort_by_key(|speaker| speaker.0);
        let base_language_name = language["name_english"].as_str().unwrap_or(&language_code).to_owned();
        let country_name = language["country_english"].as_str().unwrap_or("").to_owned();
        let language_name = if country_name.is_empty() {
            base_language_name
        } else {
            format!("{base_language_name} ({country_name})")
        };
        voices.push(PiperVoiceInfo {
            id: id.clone(),
            language_code,
            language_name,
            country_name,
            voice_name: value["name"].as_str().unwrap_or(id).to_owned(),
            quality: value["quality"].as_str().unwrap_or("unknown").to_owned(),
            model_file: model_file.clone(),
            config_file,
            model_size,
            config_size,
            speakers,
        });
    }
    voices.sort_by(|left, right| {
        left.language_name.cmp(&right.language_name)
            .then_with(|| left.voice_name.cmp(&right.voice_name))
            .then_with(|| left.quality.cmp(&right.quality))
    });
    ensure!(!voices.is_empty(), "В каталоге Piper не найдено поддерживаемых голосов");
    Ok(voices)
}

pub fn piper_voice_installed(voice: &PiperVoiceInfo) -> bool {
    let Ok(root) = piper_voice_root() else { return false };
    let model = root.join(format!("{}.onnx", voice.id));
    let config = root.join(format!("{}.onnx.json", voice.id));
    let runtime = tts_root().map(|root| root.join("piper").join("runtime")).ok();
    model.is_file()
        && config.is_file()
        && fs::metadata(&model).map(|m| m.len() == voice.model_size).unwrap_or(false)
        && fs::metadata(&config).map(|m| m.len() == voice.config_size).unwrap_or(false)
        && runtime.is_some_and(|path| path.join("piper_tts").is_dir() && path.join("onnxruntime").is_dir())
}

pub fn piper_voice_installed_id(voice_id: &str) -> bool {
    if !valid_voice_id(voice_id) {
        return false;
    }
    let Ok(root) = piper_voice_root() else { return false };
    let model = root.join(format!("{voice_id}.onnx"));
    let config = root.join(format!("{voice_id}.onnx.json"));
    let runtime = tts_root().map(|root| root.join("piper").join("runtime")).ok();
    model.is_file()
        && config.is_file()
        && fs::metadata(model).map(|m| m.len() > 1024).unwrap_or(false)
        && fs::metadata(config).map(|m| m.len() > 0).unwrap_or(false)
        && runtime.is_some_and(|path| path.join("piper_tts").is_dir() && path.join("onnxruntime").is_dir())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledVoice {
    pub id: String,
    pub language: String,
    pub name: String,
}

/// Return locally installed voices compatible with a target language.
/// This checks files on disk and does not access the network.
pub fn installed_voices_for_language(
    provider: &str,
    language: &str,
    lang: crate::labels::Lang,
) -> Vec<InstalledVoice> {
    let target = language
        .trim()
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_owned();
    if target.is_empty() || target == "ru" {
        return Vec::new();
    }

    match provider {
        "kokoro" => KOKORO_VOICES
            .iter()
            .filter(|voice| {
                voice.language_code
                    .to_ascii_lowercase()
                    .split(['-', '_'])
                    .next()
                    .unwrap_or("")
                    == target
                    && kokoro_voice_installed(voice.id)
            })
            .map(|voice| InstalledVoice {
                id: voice.id.to_owned(),
                language: voice.language_code.to_owned(),
                name: if lang == crate::labels::Lang::Ru {
                    voice.voice_name_ru.to_owned()
                } else {
                    voice.voice_name.to_owned()
                },
            })
            .collect(),
        "piper" => {
            let Ok(root) = piper_voice_root() else { return Vec::new() };
            let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
            let mut voices = entries
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    if path.extension().and_then(|ext| ext.to_str()) != Some("onnx") {
                        return None;
                    }
                    let id = path.file_stem()?.to_str()?.to_owned();
                    if !valid_voice_id(&id) || !piper_voice_installed_id(&id) {
                        return None;
                    }
                    let language = id.split('-').next()?.replace('_', "-");
                    let base = language
                        .to_ascii_lowercase()
                        .split(['-', '_'])
                        .next()
                        .unwrap_or("");
                    if base != target {
                        return None;
                    }
                    let voice_name = id.split('-').nth(1).unwrap_or(&id);
                    Some(InstalledVoice {
                        id,
                        language,
                        name: localized_voice_name(voice_name, lang),
                    })
                })
                .collect::<Vec<_>>();
            voices.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            voices
        }
        _ => Vec::new(),
    }
}

pub fn first_installed_voice_for_language(
    provider: &str,
    language: &str,
) -> Option<InstalledVoice> {
    installed_voices_for_language(provider, language, crate::labels::Lang::Ru)
        .into_iter()
        .next()
}


pub async fn install_piper_voice(
    voice: &PiperVoiceInfo,
    progress: Option<Sender<InstallProgress>>,
) -> Result<()> {
    ensure!(valid_voice_id(&voice.id), "Некорректный идентификатор голоса Piper");
    ensure!(
        !voice.language_code.to_ascii_lowercase().starts_with("ru"),
        "Русская озвучка Piper не устанавливается"
    );
    let base = tts_root()?;
    fs::create_dir_all(&base)?;
    report_progress(progress.as_ref(), "Подготовка Piper", 0, None);
    let runtime_base = base.clone();
    let progress_stage = progress.clone();
    tokio::task::spawn_blocking(move || ensure_piper_runtime(&runtime_base, progress_stage.as_ref()))
        .await??;

    let root = piper_voice_root()?;
    fs::create_dir_all(&root)?;
    let model_path = root.join(format!("{}.onnx", voice.id));
    let config_path = root.join(format!("{}.onnx.json", voice.id));
    if !model_path.is_file() || fs::metadata(&model_path)?.len() != voice.model_size {
        let url = format!(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/{}?download=true",
            voice.model_file
        );
        download_file(
            &url,
            &model_path,
            voice.model_size as usize,
            None,
            Some(voice.model_size),
            progress.as_ref(),
            &format!("Загрузка Piper: {} (модель)", voice.voice_name),
        ).await?;
    }
    if !config_path.is_file() || fs::metadata(&config_path)?.len() != voice.config_size {
        let url = format!(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/{}?download=true",
            voice.config_file
        );
        download_file(
            &url,
            &config_path,
            voice.config_size as usize + 1024,
            None,
            Some(voice.config_size),
            progress.as_ref(),
            &format!("Загрузка Piper: {} (настройки)", voice.voice_name),
        ).await?;
    }
    report_progress(progress.as_ref(), "Проверка голоса Piper", 0, None);
    let model = model_path.clone();
    let config = config_path.clone();
    let runtime = base.join("piper").join("runtime");
    let worker = tokio::time::timeout(
        Duration::from_secs(120),
        tokio::task::spawn_blocking(move || PiperWorker::start(model, config, runtime)),
    )
    .await
    .context("Проверка голоса Piper превысила 2 минуты")???;
    drop(worker);
    report_progress(progress.as_ref(), "Голос Piper установлен", 1, Some(1));
    Ok(())
}

fn remove_piper_voice_files(root: &Path, voice_id: &str) -> Result<()> {
    let model = root.join(format!("{voice_id}.onnx"));
    let config = root.join(format!("{voice_id}.onnx.json"));
    remove_file_transactionally(&model)?;
    remove_file_transactionally(&config)?;
    ensure!(
        !model.exists() && !config.exists(),
        "Голос Piper {voice_id} не удалён полностью"
    );
    Ok(())
}

pub fn remove_piper_voice(voice_id: &str) -> Result<()> {
    ensure!(valid_voice_id(voice_id), "Некорректный идентификатор голоса Piper");
    ensure!(
        !PIPER_WORKERS.get().is_some_and(|cache| {
            cache.lock().get(voice_id).and_then(Weak::upgrade).is_some()
        }),
        "Останови перевод перед удалением активного голоса Piper"
    );
    let root = piper_voice_root()?;
    remove_piper_voice_files(&root, voice_id)?;
    ensure!(!piper_voice_installed_id(voice_id), "Голос Piper всё ещё определяется как установленный");
    Ok(())
}

pub(crate) struct LocalTts {
    engine: LocalTtsEngine,
}

enum LocalTtsEngine {
    Kokoro(Arc<Mutex<KokoroWorker>>),
    Piper(Arc<Mutex<PiperWorker>>, u32),
}

impl LocalTts {
    pub(crate) async fn prepare(provider: &str, language: &str, voice: &str, speaker_id: u32) -> Result<Self> {
        match provider {
            "kokoro" => {
                let info = KOKORO_VOICES.iter().find(|item| item.id == voice)
                    .context("Выбран неизвестный голос Kokoro")?;
                let target_base = language.trim().to_ascii_lowercase().split(['-', '_']).next().unwrap_or("").to_owned();
                let voice_base = info.language_code.to_ascii_lowercase().split(['-', '_']).next().unwrap_or("").to_owned();
                ensure!(voice_base == target_base, "Язык выбранного голоса Kokoro не совпадает с языком перевода");
                ensure!(kokoro_voice_installed(voice), "Голос Kokoro не установлен. Установи выбранный голос в настройках озвучки.");
                let cache = KOKORO_WORKERS.get_or_init(|| Mutex::new(HashMap::new()));
                if let Some(worker) = cache.lock().get(voice).and_then(Weak::upgrade) {
                    return Ok(Self { engine: LocalTtsEngine::Kokoro(worker) });
                }
                let root = tts_root()?.join("kokoro");
                let (_, _, model_file, _) = kokoro_model_spec(info.language_code);
                let model = root.join(model_file);
                let voice_path = root.join(format!("{voice}.bin"));
                let runtime = root.join("runtime");
                ensure!(model.is_file() && voice_path.is_file() && runtime.join("kokoro_onnx").is_dir(),
                    "Движок или голос Kokoro не установлен. Установи выбранный голос заново.");
                let id = voice.to_owned();
                let language = kokoro_onnx_language(info.language_code)?;
                let worker = tokio::time::timeout(
                    Duration::from_secs(120),
                    tokio::task::spawn_blocking(move || KokoroWorker::start(id, language, model, voice_path, runtime)),
                ).await.context("Запуск Kokoro превысил 2 минуты")???;
                let worker = Arc::new(Mutex::new(worker));
                cache.lock().insert(voice.to_owned(), Arc::downgrade(&worker));
                Ok(Self { engine: LocalTtsEngine::Kokoro(worker) })
            }
            "piper" => {
                ensure!(valid_voice_id(voice), "Некорректный идентификатор голоса Piper");
                let normalized_language = language.trim().to_ascii_lowercase();
                let target_base = normalized_language
                    .split(['-', '_']).next().unwrap_or("");
                let voice_language = voice.split('-').next().unwrap_or("")
                    .replace('_', "-").to_ascii_lowercase();
                let voice_base = voice_language.split('-').next().unwrap_or("");
                ensure!(target_base == voice_base, "Язык выбранного голоса Piper не совпадает с языком перевода");
                let root = piper_voice_root()?;
                let model = root.join(format!("{voice}.onnx"));
                let config = root.join(format!("{voice}.onnx.json"));
                ensure!(model.is_file() && config.is_file(), "Голос Piper не установлен. Установи выбранный голос в настройках озвучки.");
                let worker = shared_piper_worker(voice.to_owned(), model, config).await?;
                Ok(Self { engine: LocalTtsEngine::Piper(worker, speaker_id) })
            }
            _ => bail!("Локальный TTS-провайдер не выбран"),
        }
    }

    pub(crate) async fn synthesize(&self, text: &str) -> Result<Vec<u8>> {
        match &self.engine {
            LocalTtsEngine::Kokoro(worker) => {
                let worker = worker.clone();
                let text = text.to_owned();
                tokio::task::spawn_blocking(move || worker.lock().synthesize(&text)).await?
            }
            LocalTtsEngine::Piper(worker, speaker_id) => {
                let worker = worker.clone();
                let text = text.to_owned();
                let speaker_id = *speaker_id;
                tokio::task::spawn_blocking(move || worker.lock().synthesize(&text, speaker_id))
                    .await?
            }
        }
    }
}

struct KokoroWorker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl KokoroWorker {
    fn start(
        voice_id: String,
        language: String,
        model: PathBuf,
        voice_path: PathBuf,
        runtime: PathBuf,
    ) -> Result<Self> {
        const SCRIPT: &str = include_str!("kokoro_worker.py");
        let (program, prefix) = find_python_launcher(10)?;
        let mut command = Command::new(program);
        command.args(prefix)
            .args(["-u", "-c", SCRIPT])
            .arg(model)
            .arg(voice_path)
            .arg(&voice_id)
            .arg(&language)
            .env("PYTHONPATH", &runtime)
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        add_runtime_dll_paths(&mut command, &runtime);
        hide_console(&mut command);
        let child = command.spawn().context("Не удалось запустить локальный Kokoro")?;
        if let Err(error) = crate::platform::assign_child_process(child.id()) {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Не удалось зарегистрировать процесс Kokoro для завершения");
        }
        let mut worker = Self::from_child(child)?;
        worker.synthesize("VRCLT is ready.")?;
        Ok(worker)
    }

    fn from_child(mut child: Child) -> Result<Self> {
        let (Some(input), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Python Kokoro не открыл каналы управления");
        };
        let mut output = BufReader::new(stdout);
        let mut line = String::new();
        if output.read_line(&mut line)? == 0 {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Kokoro завершился до загрузки модели");
        }
        let ready: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error).context("Kokoro вернул некорректный статус запуска");
            }
        };
        if !ready["ready"].as_bool().unwrap_or(false) {
            let detail = ready["error"].as_str().unwrap_or("Не удалось загрузить голос Kokoro");
            let _ = child.kill();
            let _ = child.wait();
            bail!("Kokoro: {detail}");
        }
        Ok(Self { child, input, output })
    }

    fn synthesize(&mut self, text: &str) -> Result<Vec<u8>> {
        ensure!(self.child.try_wait()?.is_none(), "Процесс Kokoro неожиданно завершился");
        let request = json!({"text": text});
        serde_json::to_writer(&mut self.input, &request)?;
        self.input.write_all(b"\n")?;
        self.input.flush()?;
        let mut line = String::new();
        ensure!(self.output.read_line(&mut line)? > 0, "Kokoro остановился во время синтеза");
        let response: Value = serde_json::from_str(&line).context("Kokoro вернул некорректный ответ")?;
        if !response["ok"].as_bool().unwrap_or(false) {
            bail!("Kokoro: {}", response["error"].as_str().unwrap_or("ошибка синтеза"));
        }
        let length = response["length"].as_u64().unwrap_or(0) as usize;
        ensure!(length > 0 && length <= 64 * 1024 * 1024, "Kokoro вернул недопустимый размер PCM");
        let mut pcm = vec![0u8; length];
        self.output.read_exact(&mut pcm)?;
        let mut terminator = [0u8; 1];
        self.output.read_exact(&mut terminator)?;
        ensure!(terminator[0] == b'\n', "Нарушена граница ответа Kokoro");
        Ok(pcm)
    }
}

impl Drop for KokoroWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct PiperWorker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl PiperWorker {
    fn start(model: PathBuf, config: PathBuf, runtime: PathBuf) -> Result<Self> {
        const SCRIPT: &str = include_str!("piper_worker.py");
        let (program, prefix) = find_python_launcher(9)?;
        let mut command = Command::new(program);
        command.args(prefix)
            .args(["-u", "-c", SCRIPT])
            .arg(model)
            .arg(config)
            .env("PYTHONPATH", &runtime)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        add_runtime_dll_paths(&mut command, &runtime);
        hide_console(&mut command);
        let child = command.spawn().context("Не удалось запустить локальный Piper. Проверь Python и установленные компоненты.")?;
        if let Err(error) = crate::platform::assign_child_process(child.id()) {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Не удалось зарегистрировать процесс Piper для завершения");
        }
        let mut worker = Self::from_child(child)?;
        worker.synthesize("VRCLT is ready.", 0)?;
        Ok(worker)
    }

    fn from_child(mut child: Child) -> Result<Self> {
        let (Some(input), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Python Piper не открыл каналы управления");
        };
        let mut output = BufReader::new(stdout);
        let mut line = String::new();
        let bytes = match output.read_line(&mut line) {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
        };
        if bytes == 0 {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Piper завершился до загрузки голоса");
        }
        let ready: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error).context("Piper вернул некорректный статус запуска");
            }
        };
        if !ready["ready"].as_bool().unwrap_or(false) {
            let detail = ready["error"].as_str().unwrap_or("Не удалось загрузить голос Piper");
            let _ = child.kill();
            let _ = child.wait();
            bail!("Piper: {detail}");
        }
        Ok(Self { child, input, output })
    }

    fn synthesize(&mut self, text: &str, speaker_id: u32) -> Result<Vec<u8>> {
        ensure!(self.child.try_wait()?.is_none(), "Процесс Piper неожиданно завершился");
        let request = json!({"text": text, "speaker_id": speaker_id});
        serde_json::to_writer(&mut self.input, &request)?;
        self.input.write_all(b"\n")?;
        self.input.flush()?;
        let mut line = String::new();
        ensure!(self.output.read_line(&mut line)? > 0, "Piper остановился во время синтеза");
        let response: Value = serde_json::from_str(&line).context("Piper вернул некорректный ответ")?;
        if !response["ok"].as_bool().unwrap_or(false) {
            bail!("Piper: {}", response["error"].as_str().unwrap_or("ошибка синтеза"));
        }
        let length = response["length"].as_u64().unwrap_or(0) as usize;
        ensure!(length > 44 && length <= 32 * 1024 * 1024, "Piper вернул недопустимый размер WAV");
        let mut wav = vec![0u8; length];
        self.output.read_exact(&mut wav)?;
        let mut terminator = [0u8; 1];
        self.output.read_exact(&mut terminator)?;
        ensure!(terminator[0] == b'\n', "Нарушена граница ответа Piper");
        wav_to_pcm24k(&wav)
    }
}

impl Drop for PiperWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn shared_piper_worker(
    voice_id: String,
    model: PathBuf,
    config: PathBuf,
) -> Result<Arc<Mutex<PiperWorker>>> {
    let cache = PIPER_WORKERS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(worker) = cache.lock().get(&voice_id).and_then(Weak::upgrade) {
        return Ok(worker);
    }
    let runtime = tts_root()?.join("piper").join("runtime");
    ensure!(runtime.join("piper_tts").is_dir() && runtime.join("onnxruntime").is_dir(),
        "Движок Piper не установлен. Установи голос заново из настроек озвучки.");
    let worker = tokio::task::spawn_blocking(move || PiperWorker::start(model, config, runtime)).await??;
    let worker = Arc::new(Mutex::new(worker));
    cache.lock().insert(voice_id, Arc::downgrade(&worker));
    Ok(worker)
}

fn ensure_kokoro_runtime(root: &Path, progress: Option<&Sender<InstallProgress>>) -> Result<()> {
    let runtime = root.join("kokoro").join("runtime");
    if runtime.join("kokoro_onnx").is_dir() && runtime.join("onnxruntime").is_dir() {
        return Ok(());
    }
    install_python_package(
        &root.join("kokoro"),
        &runtime,
        "kokoro_onnx",
        &format!("kokoro-onnx=={KOKORO_PACKAGE_VERSION}"),
        10,
        progress,
        "Установка движка Kokoro",
    )
}

fn ensure_piper_runtime(root: &Path, progress: Option<&Sender<InstallProgress>>) -> Result<()> {
    let runtime = root.join("piper").join("runtime");
    if runtime.join("piper_tts").is_dir() && runtime.join("onnxruntime").is_dir() {
        return Ok(());
    }
    install_python_package(
        &root.join("piper"),
        &runtime,
        "piper_tts",
        &format!("piper-tts=={PIPER_PACKAGE_VERSION}"),
        9,
        progress,
        "Установка движка Piper",
    )
}

fn install_python_package(
    base: &Path,
    runtime: &Path,
    package_dir: &str,
    package_spec: &str,
    minimum_python_minor: u32,
    progress: Option<&Sender<InstallProgress>>,
    progress_stage: &str,
) -> Result<()> {
    fs::create_dir_all(base)?;
    let stage = base.join("runtime.installing");
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(&stage)?;
    report_progress(
        progress,
        &format!("{progress_stage}: поиск Python 3.{minimum_python_minor}–3.13"),
        0,
        None,
    );

    let (program, prefix) = find_python_launcher(minimum_python_minor)?;
    report_progress(
        progress,
        &format!("{progress_stage}: загрузка библиотек через pip"),
        0,
        None,
    );
    let mut command = Command::new(program);
    command.args(prefix)
        .args([
            "-m", "pip", "install",
            "--disable-pip-version-check",
            "--no-warn-script-location",
            "--no-cache-dir",
            "--only-binary=:all:",
            "--progress-bar", "off",
            "--target",
        ])
        .arg(&stage)
        .arg(package_spec)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console(&mut command);
    let mut child = command.spawn()
        .with_context(|| format!("Не удалось запустить pip для {package_spec}"))?;
    if let Err(error) = crate::platform::assign_child_process(child.id()) {
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&stage);
        return Err(error).context("Не удалось зарегистрировать установщик локального TTS");
    }
    let output = child.wait_with_output()
        .context("Не удалось дождаться установки локального TTS")?;
    report_progress(progress, "Проверка установленного Python-движка", 0, None);
    if !output.status.success()
        || !stage.join(package_dir).is_dir()
        || !stage.join("onnxruntime").is_dir()
    {
        let details = String::from_utf8_lossy(&output.stderr);
        let mut detail = details.lines().rev().take(10)
            .collect::<Vec<_>>().into_iter().rev()
            .collect::<Vec<_>>().join("\n");
        if detail.is_empty() {
            detail = String::from_utf8_lossy(&output.stdout)
                .chars().rev().take(1000).collect::<String>().chars().rev().collect();
        }
        let _ = fs::remove_dir_all(&stage);
        bail!("pip не установил {package_spec}. {detail}");
    }
    if runtime.exists() {
        fs::remove_dir_all(runtime)?;
    }
    fs::rename(&stage, runtime)
        .context("Не удалось сохранить TTS runtime рядом с VRCLT.exe")?;
    report_progress(progress, "Движок установлен", 1, Some(1));
    Ok(())
}

fn add_runtime_dll_paths(command: &mut Command, runtime: &Path) {
    let mut paths = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .collect::<Vec<_>>();
    paths.insert(0, runtime.join("onnxruntime").join("capi"));
    paths.insert(0, runtime.join("piper_tts"));
    paths.insert(0, runtime.join("kokoro_onnx"));
    if let Ok(value) = std::env::join_paths(paths) {
        command.env("PATH", value);
    }
}

async fn download_file(
    url: &str,
    destination: &Path,
    max_bytes: usize,
    expected_sha256: Option<&str>,
    expected_size: Option<u64>,
    progress: Option<&Sender<InstallProgress>>,
    stage: &str,
) -> Result<()> {
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(900))
        .build()?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    let total = response.content_length().or(expected_size);
    if let Some(size) = total {
        ensure!(size <= max_bytes as u64, "{stage}: файл слишком большой");
    }
    report_progress(progress, stage, 0, total);
    let parent = destination.parent().context("У файла модели нет каталога")?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::Builder::new()
        .prefix(TEMP_DOWNLOAD_PREFIX)
        .tempfile_in(parent)?;
    let mut hasher = sha2::Sha256::new();
    let mut downloaded = 0usize;
    while let Some(chunk) = response.chunk().await? {
        downloaded = downloaded.saturating_add(chunk.len());
        ensure!(downloaded <= max_bytes, "{stage}: превышен допустимый размер файла");
        hasher.update(&chunk);
        temp.write_all(&chunk)?;
        report_progress(progress, stage, downloaded as u64, total);
    }
    ensure!(downloaded > 0, "{stage}: сервер вернул пустой файл");
    if let Some(expected) = expected_size {
        ensure!(downloaded as u64 == expected, "{stage}: размер загруженного файла не совпадает с каталогом");
    }
    if let Some(expected) = expected_sha256 {
        let actual = format!("{:x}", hasher.finalize());
        ensure!(actual.eq_ignore_ascii_case(expected), "{stage}: SHA-256 не совпадает");
    }
    temp.as_file().sync_all()?;
    if destination.exists() {
        fs::remove_file(destination)?;
    }
    temp.persist(destination).map_err(|error| error.error)?;
    Ok(())
}

fn file_sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn tts_root() -> Result<PathBuf> {
    let executable = std::env::current_exe().context("Не удалось определить путь к VRCLT.exe")?;
    Ok(executable.parent().context("Не найден каталог VRCLT.exe")?
        .join("data").join("models").join("tts"))
}

fn kokoro_onnx_language(language_code: &str) -> Result<String> {
    let code = match language_code {
        "en-US" => "en-us",
        "en-GB" => "en-gb",
        "es" => "es",
        "fr" => "fr-fr",
        "hi" => "hi",
        "it" => "it",
        "ja" => "ja",
        "pt-BR" => "pt-br",
        "zh" => "zh",
        _ => bail!("Kokoro не поддерживает язык {language_code}"),
    };
    Ok(code.to_owned())
}

fn piper_voice_root() -> Result<PathBuf> {
    Ok(tts_root()?.join("piper").join("voices"))
}

fn valid_voice_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 100
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn find_python_launcher(minimum_python_minor: u32) -> Result<(String, Vec<String>)> {
    let mut candidates = Vec::<(String, Vec<String>)>::new();
    for minor in (minimum_python_minor..=13).rev() {
        candidates.push(("py.exe".into(), vec![format!("-3.{minor}")]));
        candidates.push(("py".into(), vec![format!("-3.{minor}")]));
    }
    candidates.push(("python.exe".into(), Vec::new()));
    candidates.push(("python".into(), Vec::new()));

    let check = format!(
        "import sys, pip; raise SystemExit(0 if (3, {minimum_python_minor}) <= sys.version_info[:2] < (3, 14) else 1)"
    );
    for (program, prefix) in candidates {
        let mut command = Command::new(&program);
        command.args(&prefix).arg("-c").arg(&check)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut command);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => continue,
        };
        if let Err(error) = crate::platform::assign_child_process(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Не удалось зарегистрировать проверку Python для завершения");
        }
        if child.wait().is_ok_and(|status| status.success()) {
            return Ok((program, prefix));
        }
    }
    bail!(
        "Python 3.{minimum_python_minor}–3.13 с pip не найден. Установи подходящую версию Python и повтори установку голоса."
    )
}

fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn wav_to_pcm24k(wav: &[u8]) -> Result<Vec<u8>> {
    ensure!(wav.len() >= 44 && &wav[..4] == b"RIFF" && &wav[8..12] == b"WAVE",
        "Piper вернул некорректный WAV");
    let mut offset = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut data = None;
    while offset + 8 <= wav.len() {
        let id = &wav[offset..offset+4];
        let size = u32::from_le_bytes(wav[offset+4..offset+8].try_into().unwrap()) as usize;
        let start = offset + 8;
        let end = start.saturating_add(size).min(wav.len());
        if id == b"fmt " && size >= 16 {
            channels = u16::from_le_bytes(wav[start+2..start+4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(wav[start+4..start+8].try_into().unwrap());
            bits = u16::from_le_bytes(wav[start+14..start+16].try_into().unwrap());
        } else if id == b"data" {
            data = Some(&wav[start..end]);
        }
        offset = end + (size & 1);
    }
    ensure!(channels == 1 && bits == 16 && sample_rate > 0, "Piper должен вернуть mono PCM16");
    let data = data.context("В WAV Piper не найдены аудиоданные")?;
    let samples = data.chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0],pair[1]]) as f32)
        .collect::<Vec<_>>();
    ensure!(!samples.is_empty(), "Piper вернул пустое аудио");
    let target_count = ((samples.len() as u64 * 24_000) / sample_rate as u64).max(1) as usize;
    let mut output = Vec::with_capacity(target_count * 2);
    for index in 0..target_count {
        let source = index as f64 * sample_rate as f64 / 24_000.0;
        let left = (source.floor() as usize).min(samples.len()-1);
        let right = (left + 1).min(samples.len()-1);
        let fraction = (source - left as f64).clamp(0.0,1.0) as f32;
        let value = samples[left] * (1.0-fraction) + samples[right] * fraction;
        let value = value.round().clamp(i16::MIN as f32,i16::MAX as f32) as i16;
        output.extend_from_slice(&value.to_le_bytes());
    }
    Ok(output)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kokoro_catalog_contains_all_multilingual_voices_without_russian() {
        assert_eq!(KOKORO_VOICES.len(), 54);
        let languages = kokoro_languages(crate::labels::Lang::En);
        let codes = languages.iter().map(|(code, _)| *code).collect::<Vec<_>>();
        for required in ["en-GB", "en-US", "es", "fr", "hi", "it", "ja", "pt-BR", "zh"] {
            assert!(codes.contains(&required), "Missing Kokoro language {required}");
        }
        assert!(!codes.iter().any(|code| code.to_ascii_lowercase().starts_with("ru")));
        for voice in KOKORO_VOICES {
            assert!(valid_voice_id(voice.id));
            assert!(kokoro_onnx_language(voice.language_code).is_ok());
            assert!(!voice.voice_name_ru.trim().is_empty());
            assert!(!voice.language_name_ru.trim().is_empty());
        }
    }

    #[test]
    fn kokoro_catalog_localizes_languages_for_russian_interface() {
        let languages = kokoro_languages(crate::labels::Lang::Ru);
        assert!(languages.contains(&("en-US", "Английский (США)")));
        assert!(languages.contains(&("en-GB", "Английский (Великобритания)")));
        assert!(languages.contains(&("pt-BR", "Португальский (Бразилия)")));
    }

    #[test]
    fn piper_voice_labels_are_localized() {
        let voice = PiperVoiceInfo {
            id: "en_US-lessac-medium".into(),
            language_code: "en_US".into(),
            language_name: "English (United States)".into(),
            country_name: "United States".into(),
            voice_name: "Lessac".into(),
            quality: "medium".into(),
            model_file: "voice.onnx".into(),
            config_file: "voice.onnx.json".into(),
            model_size: 1,
            config_size: 1,
            speakers: vec![(0, "Speaker 0".into())],
        };
        assert_eq!(
            voice.language_label(crate::labels::Lang::Ru),
            "Английский (США)"
        );
        assert_eq!(
            voice.label(crate::labels::Lang::Ru),
            "Лессак · среднее качество"
        );
        assert_eq!(
            voice.label(crate::labels::Lang::En),
            "Lessac · medium"
        );
        assert_eq!(
            localized_speaker_name("Speaker 0", crate::labels::Lang::Ru),
            "Спикер 0"
        );
    }

    #[test]
    fn piper_catalog_filters_russian_and_keeps_language_quality_and_speakers() {
        let catalog = serde_json::json!({
            "en_US-example-medium": {
                "name": "Example",
                "quality": "medium",
                "language": {
                    "code": "en_US",
                    "name_english": "English",
                    "country_english": "United States"
                },
                "files": {
                    "en/en_US/example/medium/en_US-example-medium.onnx": {"size_bytes": 123456},
                    "en/en_US/example/medium/en_US-example-medium.onnx.json": {"size_bytes": 789}
                },
                "speaker_id_map": {"Second": 1, "First": 0}
            },
            "ru_RU-example-medium": {
                "name": "Russian Example",
                "quality": "medium",
                "language": {
                    "code": "ru_RU",
                    "name_english": "Russian",
                    "country_english": "Russia"
                },
                "files": {
                    "ru/ru_RU/example/medium/ru_RU-example-medium.onnx": {"size_bytes": 123456},
                    "ru/ru_RU/example/medium/ru_RU-example-medium.onnx.json": {"size_bytes": 789}
                }
            }
        });
        let voices = parse_piper_catalog(&serde_json::to_vec(&catalog).unwrap()).unwrap();
        assert_eq!(voices.len(), 1);
        let voice = &voices[0];
        assert_eq!(voice.id, "en_US-example-medium");
        assert_eq!(voice.language_code, "en_US");
        assert_eq!(voice.quality, "medium");
        assert_eq!(voice.model_size, 123456);
        assert_eq!(voice.config_size, 789);
        assert_eq!(voice.speakers, vec![(0, "First".into()), (1, "Second".into())]);
    }

    #[test]
    fn removing_kokoro_voice_removes_voice_file_and_cached_archive() {
        let temp = tempfile::tempdir().unwrap();
        let voice = temp.path().join("af_heart.bin");
        let packed = temp.path().join("af_heart.npz");
        fs::write(&voice, b"voice").unwrap();
        fs::write(&packed, b"cache").unwrap();

        remove_kokoro_voice_files(temp.path(), "af_heart").unwrap();

        assert!(!voice.exists());
        assert!(!packed.exists());
    }

    #[test]
    fn removing_piper_voice_removes_model_and_config() {
        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("en_US-example-medium.onnx");
        let config = temp.path().join("en_US-example-medium.onnx.json");
        fs::write(&model, b"model").unwrap();
        fs::write(&config, b"{}").unwrap();

        remove_piper_voice_files(temp.path(), "en_US-example-medium").unwrap();

        assert!(!model.exists());
        assert!(!config.exists());
    }

    #[test]
    fn piper_catalog_rejects_unsafe_voice_ids() {
        let catalog = serde_json::json!({
            "../en_US-unsafe": {
                "name": "Unsafe",
                "quality": "low",
                "language": {
                    "code": "en_US",
                    "name_english": "English",
                    "country_english": "United States"
                },
                "files": {
                    "en/en_US/unsafe/low/voice.onnx": {"size_bytes": 123456},
                    "en/en_US/unsafe/low/voice.onnx.json": {"size_bytes": 789}
                }
            }
        });
        assert!(parse_piper_catalog(&serde_json::to_vec(&catalog).unwrap()).is_err());
    }
}
