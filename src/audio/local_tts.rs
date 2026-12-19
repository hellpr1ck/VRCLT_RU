//! Local Kokoro and Piper speech synthesis with per-voice installers.
use super::install::{InstallProgress, report_progress};
use anyhow::{Context, Result, bail, ensure};
use parking_lot::Mutex;
use reqwest::Client;
use serde_json::{Value, json};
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
    "fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478";
const KOKORO_MODEL_FILE: &str = "kokoro-v1.0.int8.onnx";
const KOKORO_MODEL_MAX: usize = 130 * 1024 * 1024;
const KOKORO_PACKAGE_VERSION: &str = "0.6.1";
const KOKORO_VOICE_MAX: usize = 4 * 1024 * 1024;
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
    pub voice_name: String,
    pub quality: String,
    pub model_file: String,
    pub config_file: String,
    pub model_size: u64,
    pub config_size: u64,
    pub speakers: Vec<(u32, String)>,
}

impl PiperVoiceInfo {
    pub fn label(&self) -> String {
        format!("{} · {}", self.voice_name, self.quality)
    }
}

#[derive(Clone, Debug)]
pub struct KokoroVoiceInfo {
    pub id: &'static str,
    pub language_code: &'static str,
    pub language_name: &'static str,
    pub voice_name: &'static str,
}

pub const KOKORO_VOICES: &[KokoroVoiceInfo] = &[
    KokoroVoiceInfo { id: "af_alloy", language_code: "en-US", language_name: "English (US)", voice_name: "Alloy" },
    KokoroVoiceInfo { id: "af_aoede", language_code: "en-US", language_name: "English (US)", voice_name: "Aoede" },
    KokoroVoiceInfo { id: "af_bella", language_code: "en-US", language_name: "English (US)", voice_name: "Bella" },
    KokoroVoiceInfo { id: "af_heart", language_code: "en-US", language_name: "English (US)", voice_name: "Heart" },
    KokoroVoiceInfo { id: "af_jessica", language_code: "en-US", language_name: "English (US)", voice_name: "Jessica" },
    KokoroVoiceInfo { id: "af_kore", language_code: "en-US", language_name: "English (US)", voice_name: "Kore" },
    KokoroVoiceInfo { id: "af_nicole", language_code: "en-US", language_name: "English (US)", voice_name: "Nicole" },
    KokoroVoiceInfo { id: "af_nova", language_code: "en-US", language_name: "English (US)", voice_name: "Nova" },
    KokoroVoiceInfo { id: "af_river", language_code: "en-US", language_name: "English (US)", voice_name: "River" },
    KokoroVoiceInfo { id: "af_sarah", language_code: "en-US", language_name: "English (US)", voice_name: "Sarah" },
    KokoroVoiceInfo { id: "af_sky", language_code: "en-US", language_name: "English (US)", voice_name: "Sky" },
    KokoroVoiceInfo { id: "am_adam", language_code: "en-US", language_name: "English (US)", voice_name: "Adam" },
    KokoroVoiceInfo { id: "am_echo", language_code: "en-US", language_name: "English (US)", voice_name: "Echo" },
    KokoroVoiceInfo { id: "am_eric", language_code: "en-US", language_name: "English (US)", voice_name: "Eric" },
    KokoroVoiceInfo { id: "am_fenrir", language_code: "en-US", language_name: "English (US)", voice_name: "Fenrir" },
    KokoroVoiceInfo { id: "am_liam", language_code: "en-US", language_name: "English (US)", voice_name: "Liam" },
    KokoroVoiceInfo { id: "am_michael", language_code: "en-US", language_name: "English (US)", voice_name: "Michael" },
    KokoroVoiceInfo { id: "am_onyx", language_code: "en-US", language_name: "English (US)", voice_name: "Onyx" },
    KokoroVoiceInfo { id: "am_puck", language_code: "en-US", language_name: "English (US)", voice_name: "Puck" },
    KokoroVoiceInfo { id: "am_santa", language_code: "en-US", language_name: "English (US)", voice_name: "Santa" },
    KokoroVoiceInfo { id: "bf_alice", language_code: "en-GB", language_name: "English (UK)", voice_name: "Alice" },
    KokoroVoiceInfo { id: "bf_emma", language_code: "en-GB", language_name: "English (UK)", voice_name: "Emma" },
    KokoroVoiceInfo { id: "bf_isabella", language_code: "en-GB", language_name: "English (UK)", voice_name: "Isabella" },
    KokoroVoiceInfo { id: "bf_lily", language_code: "en-GB", language_name: "English (UK)", voice_name: "Lily" },
    KokoroVoiceInfo { id: "bm_daniel", language_code: "en-GB", language_name: "English (UK)", voice_name: "Daniel" },
    KokoroVoiceInfo { id: "bm_fable", language_code: "en-GB", language_name: "English (UK)", voice_name: "Fable" },
    KokoroVoiceInfo { id: "bm_george", language_code: "en-GB", language_name: "English (UK)", voice_name: "George" },
    KokoroVoiceInfo { id: "bm_lewis", language_code: "en-GB", language_name: "English (UK)", voice_name: "Lewis" },
    KokoroVoiceInfo { id: "ef_dora", language_code: "es", language_name: "Spanish", voice_name: "Dora" },
    KokoroVoiceInfo { id: "em_alex", language_code: "es", language_name: "Spanish", voice_name: "Alex" },
    KokoroVoiceInfo { id: "em_santa", language_code: "es", language_name: "Spanish", voice_name: "Santa" },
    KokoroVoiceInfo { id: "ff_siwis", language_code: "fr", language_name: "French", voice_name: "Siwis" },
    KokoroVoiceInfo { id: "hf_alpha", language_code: "hi", language_name: "Hindi", voice_name: "Alpha" },
    KokoroVoiceInfo { id: "hf_beta", language_code: "hi", language_name: "Hindi", voice_name: "Beta" },
    KokoroVoiceInfo { id: "hm_omega", language_code: "hi", language_name: "Hindi", voice_name: "Omega" },
    KokoroVoiceInfo { id: "hm_psi", language_code: "hi", language_name: "Hindi", voice_name: "Psi" },
    KokoroVoiceInfo { id: "if_sara", language_code: "it", language_name: "Italian", voice_name: "Sara" },
    KokoroVoiceInfo { id: "im_nicola", language_code: "it", language_name: "Italian", voice_name: "Nicola" },
    KokoroVoiceInfo { id: "jf_alpha", language_code: "ja", language_name: "Japanese", voice_name: "Alpha" },
    KokoroVoiceInfo { id: "jf_gongitsune", language_code: "ja", language_name: "Japanese", voice_name: "Gongitsune" },
    KokoroVoiceInfo { id: "jf_nezumi", language_code: "ja", language_name: "Japanese", voice_name: "Nezumi" },
    KokoroVoiceInfo { id: "jf_tebukuro", language_code: "ja", language_name: "Japanese", voice_name: "Tebukuro" },
    KokoroVoiceInfo { id: "jm_kumo", language_code: "ja", language_name: "Japanese", voice_name: "Kumo" },
    KokoroVoiceInfo { id: "pf_dora", language_code: "pt-BR", language_name: "Português (Brasil)", voice_name: "Dora" },
    KokoroVoiceInfo { id: "pm_alex", language_code: "pt-BR", language_name: "Português (Brasil)", voice_name: "Alex" },
    KokoroVoiceInfo { id: "pm_santa", language_code: "pt-BR", language_name: "Português (Brasil)", voice_name: "Santa" },
    KokoroVoiceInfo { id: "zf_xiaobei", language_code: "zh", language_name: "Chinese", voice_name: "Xiaobei" },
    KokoroVoiceInfo { id: "zf_xiaoni", language_code: "zh", language_name: "Chinese", voice_name: "Xiaoni" },
    KokoroVoiceInfo { id: "zf_xiaoxiao", language_code: "zh", language_name: "Chinese", voice_name: "Xiaoxiao" },
    KokoroVoiceInfo { id: "zf_xiaoyi", language_code: "zh", language_name: "Chinese", voice_name: "Xiaoyi" },
    KokoroVoiceInfo { id: "zm_yunjian", language_code: "zh", language_name: "Chinese", voice_name: "Yunjian" },
    KokoroVoiceInfo { id: "zm_yunxi", language_code: "zh", language_name: "Chinese", voice_name: "Yunxi" },
    KokoroVoiceInfo { id: "zm_yunxia", language_code: "zh", language_name: "Chinese", voice_name: "Yunxia" },
    KokoroVoiceInfo { id: "zm_yunyang", language_code: "zh", language_name: "Chinese", voice_name: "Yunyang" },
];

pub fn kokoro_languages() -> Vec<(&'static str, &'static str)> {
    let mut languages = BTreeMap::new();
    for voice in KOKORO_VOICES {
        languages.insert(voice.language_code, voice.language_name);
    }
    languages.into_iter().collect()
}

pub fn kokoro_voice_installed(voice: &str) -> bool {
    let Ok(root) = tts_root() else { return false };
    let voice_path = root.join("kokoro").join(format!("{voice}.bin"));
    let model_path = root.join("kokoro").join(KOKORO_MODEL_FILE);
    voice_path.is_file()
        && model_path.is_file()
        && fs::metadata(model_path).map(|m| m.len() > 80 * 1024 * 1024).unwrap_or(false)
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

    let model_path = root.join(KOKORO_MODEL_FILE);
    if !model_path.is_file() || fs::metadata(&model_path)?.len() < 80 * 1024 * 1024 {
        download_file(
            KOKORO_MODEL_URL,
            &model_path,
            KOKORO_MODEL_MAX,
            Some(KOKORO_MODEL_SHA256),
            None,
            progress.as_ref(),
            "Загрузка модели Kokoro",
        ).await?;
    }
    let voice_path = root.join(format!("{}.bin", info.id));
    if !voice_path.is_file() || fs::metadata(&voice_path)?.len() < 16 * 1024 {
        let url = format!(
            "https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/main/voices/{}.bin",
            info.id
        );
        download_file(
            &url,
            &voice_path,
            KOKORO_VOICE_MAX,
            None,
            None,
            progress.as_ref(),
            &format!("Загрузка голоса Kokoro: {}", info.voice_name),
        ).await?;
    }
    report_progress(progress.as_ref(), "Голос Kokoro установлен", 1, Some(1));
    Ok(())
}

pub fn remove_kokoro_voice(voice: &str) -> Result<()> {
    ensure!(KOKORO_VOICES.iter().any(|item| item.id == voice), "Неизвестный голос Kokoro");
    let path = tts_root()?.join("kokoro").join(format!("{voice}.bin"));
    if path.exists() {
        fs::remove_file(&path).context("Не удалось удалить голос Kokoro")?;
    }
    let packed = tts_root()?.join("kokoro").join(format!("{voice}.npz"));
    if packed.exists() {
        fs::remove_file(packed).context("Не удалось удалить кеш голоса Kokoro")?;
    }
    Ok(())
}

pub fn uninstall_kokoro() -> Result<()> {
    let path = tts_root()?.join("kokoro");
    if path.exists() {
        fs::remove_dir_all(path).context("Не удалось удалить файлы Kokoro")?;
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
            let _ = fs::write(&cache, &bytes);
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
        if language_code.is_empty() || language_code.to_ascii_lowercase().starts_with("ru") {
            continue;
        }
        let Some(files) = value["files"].as_object() else { continue };
        let Some((model_file, model_meta)) = files.iter().find(|(path, _)| path.ends_with(".onnx")) else { continue };
        let config_file = format!("{model_file}.json");
        let Some(config_meta) = files.get(&config_file) else { continue };
        let model_size = model_meta["size_bytes"].as_u64().unwrap_or(0);
        let config_size = config_meta["size_bytes"].as_u64().unwrap_or(0);
        if model_size == 0 || config_size == 0 || model_size > 600 * 1024 * 1024 {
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
        let language_name = language["name_english"].as_str().unwrap_or(&language_code).to_owned();
        let country = language["country_english"].as_str().unwrap_or("");
        let language_name = if country.is_empty() {
            language_name
        } else {
            format!("{language_name} ({country})")
        };
        voices.push(PiperVoiceInfo {
            id: id.clone(),
            language_code,
            language_name,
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
    model.is_file()
        && config.is_file()
        && fs::metadata(&model).map(|m| m.len() == voice.model_size).unwrap_or(false)
        && fs::metadata(&config).map(|m| m.len() == voice.config_size).unwrap_or(false)
}

pub fn piper_voice_installed_id(voice_id: &str) -> bool {
    if !valid_voice_id(voice_id) {
        return false;
    }
    let Ok(root) = piper_voice_root() else { return false };
    let model = root.join(format!("{voice_id}.onnx"));
    let config = root.join(format!("{voice_id}.onnx.json"));
    model.is_file()
        && config.is_file()
        && fs::metadata(model).map(|m| m.len() > 1024).unwrap_or(false)
        && fs::metadata(config).map(|m| m.len() > 0).unwrap_or(false)
}

pub async fn install_piper_voice(
    voice: &PiperVoiceInfo,
    progress: Option<Sender<InstallProgress>>,
) -> Result<()> {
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
            &format!("Загрузка Piper: {} (модель)", voice.id),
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
            &format!("Загрузка Piper: {} (настройки)", voice.id),
        ).await?;
    }
    report_progress(progress.as_ref(), "Голос Piper установлен", 1, Some(1));
    Ok(())
}

pub fn remove_piper_voice(voice_id: &str) -> Result<()> {
    ensure!(valid_voice_id(voice_id), "Некорректный идентификатор голоса Piper");
    let root = piper_voice_root()?;
    for path in [root.join(format!("{voice_id}.onnx")), root.join(format!("{voice_id}.onnx.json"))] {
        if path.exists() {
            fs::remove_file(path).context("Не удалось удалить голос Piper")?;
        }
    }
    Ok(())
}

pub fn uninstall_piper() -> Result<()> {
    let root = tts_root()?.join("piper");
    if root.exists() {
        fs::remove_dir_all(root).context("Не удалось удалить Piper и установленные голоса")?;
    }
    Ok(())
}

pub enum LocalTts {
    Kokoro(Arc<Mutex<KokoroWorker>>),
    Piper(Arc<Mutex<PiperWorker>>, u32),
}

impl LocalTts {
    pub async fn prepare(provider: &str, language: &str, voice: &str, speaker_id: u32) -> Result<Self> {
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
                    return Ok(Self::Kokoro(worker));
                }
                let root = tts_root()?.join("kokoro");
                let model = root.join(KOKORO_MODEL_FILE);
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
                Ok(Self::Kokoro(worker))
            }
            "piper" => {
                ensure!(valid_voice_id(voice), "Некорректный идентификатор голоса Piper");
                let target_base = language.trim().to_ascii_lowercase()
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
                Ok(Self::Piper(worker, speaker_id))
            }
            _ => bail!("Локальный TTS-провайдер не выбран"),
        }
    }

    pub async fn synthesize(&self, text: &str) -> Result<Vec<u8>> {
        match self {
            Self::Kokoro(worker) => {
                let worker = worker.clone();
                let text = text.to_owned();
                tokio::task::spawn_blocking(move || worker.lock().synthesize(&text)).await?
            }
            Self::Piper(worker, speaker_id) => {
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
        let (program, prefix) = find_python_launcher()?;
        let mut command = Command::new(program);
        command.args(prefix)
            .args(["-u", "-c", SCRIPT])
            .arg(model)
            .arg(voice_path)
            .arg(&voice_id)
            .arg(&language)
            .env("PYTHONPATH", &runtime)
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
        Self::from_child(child)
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
        let ready: Value = serde_json::from_str(&line).context("Kokoro вернул некорректный статус запуска")?;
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
        self.input.write_all(b"\\n")?;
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
        ensure!(terminator[0] == b"\\n", "Нарушена граница ответа Kokoro");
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
    voice_id: String,
}

impl PiperWorker {
    fn start(voice_id: String, model: PathBuf, config: PathBuf, runtime: PathBuf) -> Result<Self> {
        const SCRIPT: &str = include_str!("piper_worker.py");
        let (program, prefix) = find_python_launcher()?;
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
        Self::from_child(child, voice_id)
    }

    fn from_child(mut child: Child, voice_id: String) -> Result<Self> {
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
        let ready: Value = serde_json::from_str(&line).context("Piper вернул некорректный статус запуска")?;
        if !ready["ready"].as_bool().unwrap_or(false) {
            let detail = ready["error"].as_str().unwrap_or("Не удалось загрузить голос Piper");
            let _ = child.kill();
            let _ = child.wait();
            bail!("Piper: {detail}");
        }
        Ok(Self { child, input, output, voice_id })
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
    let id = voice_id.clone();
    let worker = tokio::task::spawn_blocking(move || PiperWorker::start(id, model, config, runtime)).await??;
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
        progress,
        "Установка движка Piper",
    )
}

fn install_python_package(
    base: &Path,
    runtime: &Path,
    package_dir: &str,
    package_spec: &str,
    progress: Option<&Sender<InstallProgress>>,
    progress_stage: &str,
) -> Result<()> {
    fs::create_dir_all(base)?;
    let stage = base.join("runtime.installing");
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(&stage)?;
    report_progress(progress, progress_stage, 0, None);

    let candidates: &[(&str, &[&str])] = &[
        ("python.exe", &[]),
        ("python", &[]),
        ("py.exe", &["-3"]),
        ("py", &["-3"]),
    ];
    let mut last_error = String::new();
    for (program, prefix) in candidates {
        let mut command = Command::new(program);
        command.args(*prefix)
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
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                last_error = error.to_string();
                continue;
            }
        };
        if let Err(error) = crate::platform::assign_child_process(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            last_error = format!("Не удалось зарегистрировать установщик: {error}");
            continue;
        }
        let output = child.wait_with_output()
            .context("Не удалось дождаться установки локального TTS")?;
        if output.status.success()
            && stage.join(package_dir).is_dir()
            && stage.join("onnxruntime").is_dir()
        {
            if runtime.exists() {
                fs::remove_dir_all(runtime)?;
            }
            fs::rename(&stage, runtime)
                .context("Не удалось сохранить TTS runtime рядом с VRCLT.exe")?;
            report_progress(progress, "Движок установлен", 1, Some(1));
            return Ok(());
        }
        last_error = String::from_utf8_lossy(&output.stderr)
            .lines()
            .rev()
            .take(8)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\\n");
        if last_error.is_empty() {
            last_error = String::from_utf8_lossy(&output.stdout)
                .chars()
                .rev()
                .take(800)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
        }
    }
    let _ = fs::remove_dir_all(&stage);
    bail!(
        "Не удалось установить {package_spec}. Для Kokoro нужен Python 3.10–3.13, для Piper — Python 3.9+. {last_error}"
    )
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
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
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
    temp.persist(destination).map_err(|error| error.error)?;
    Ok(())
}

fn tts_root() -> Result<PathBuf> {
    let executable = std::env::current_exe().context("Не удалось определить путь к VRCLT.exe")?;
    Ok(executable.parent().context("Не найден каталог VRCLT.exe")?
        .join("data").join("models").join("tts"))
}

fn kokoro_model_path() -> Result<PathBuf> {
    Ok(tts_root()?.join("kokoro").join(KOKORO_MODEL_FILE))
}

fn kokoro_voice_path(voice: &str) -> Result<PathBuf> {
    ensure!(KOKORO_VOICES.iter().any(|item| item.id == voice), "Неизвестный голос Kokoro");
    Ok(tts_root()?.join("kokoro").join(format!("{voice}.bin")))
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

fn find_python_launcher() -> Result<(String, Vec<String>)> {
    for (program, args) in [
        ("python.exe", Vec::<String>::new()),
        ("python", Vec::new()),
        ("py.exe", vec!["-3".into()]),
        ("py", vec!["-3".into()]),
    ] {
        let mut command = Command::new(program);
        command.args(&args).arg("--version").stdout(Stdio::null()).stderr(Stdio::null());
        hide_console(&mut command);
        if let Ok(status) = command.status() {
            if status.success() {
                return Ok((program.to_owned(), args));
            }
        }
    }
    bail!("Python 3.9+ не найден. Установи Python с pip и повтори установку голоса Piper.")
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
