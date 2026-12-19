//! Optional offline multilingual speech recognition using whisper.cpp base.
use anyhow::{Context, Result, bail, ensure};
use parking_lot::Mutex;
use reqwest::{Client, multipart};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, OnceLock, Weak},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;
use std::sync::mpsc::Sender;
use super::install::{
    InstallProgress, TEMP_DOWNLOAD_PREFIX, cleanup_download_temps,
    remove_directory_transactionally, remove_stale_artifact, report_progress,
};

const CPU_RUNTIME_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";
const CPU_RUNTIME_SHA256: &str =
    "ecca07b277d943e9b9f4712856a144b857271a6b333104e5119e1988e80db582b";
const CUDA_RUNTIME_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip";
const CUDA_RUNTIME_SHA256: &str =
    "34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039";
const MODEL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/0b364b566045a405be7225ee1e415a073e04da77/ggml-base.bin";
const MODEL_SHA256: &str =
    "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe";
const MODEL_NAME: &str = "ggml-base.bin";
const LEGACY_MODEL_NAME: &str = "ggml-tiny.bin";
const MODEL_MIN_BYTES: u64 = 140 * 1024 * 1024;
const MODEL_MAX_BYTES: usize = 160 * 1024 * 1024;
const CPU_RUNTIME_MAX_BYTES: usize = 20 * 1024 * 1024;
const CPU_RUNTIME_MAX_UNPACKED: u64 = 50 * 1024 * 1024;
const CUDA_RUNTIME_MAX_BYTES: usize = 800 * 1024 * 1024;
const CUDA_RUNTIME_MAX_UNPACKED: u64 = 2 * 1024 * 1024 * 1024;
const SERVER_START_TIMEOUT: Duration = Duration::from_secs(90);
const MIN_LANGUAGE_CONFIDENCE: f64 = 0.50;

static START_LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
static SHARED_SERVER: OnceLock<Mutex<Weak<LocalWhisper>>> = OnceLock::new();

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub struct LocalWhisper {
    child: Mutex<Child>,
    client: Client,
    base_url: String,
    inference_lock: AsyncMutex<()>,
    backend: Backend,
}

#[derive(Clone, Debug)]
pub struct Transcription {
    pub text: String,
    pub language: String,
    pub confidence: Option<f64>,
}

impl Transcription {
    /// Require both Russian as the most likely language and a reasonable
    /// probability before the microphone channel is allowed to translate.
    pub fn is_confident_russian(&self) -> bool {
        self.language == "ru"
            && self.confidence
                .map(|probability| probability >= MIN_LANGUAGE_CONFIDENCE)
                .unwrap_or(false)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Cpu,
    Cuda,
}

impl Backend {
    pub fn from_setting(value: &str) -> Self {
        if value.eq_ignore_ascii_case("cuda") {
            Self::Cuda
        } else {
            Self::Cpu
        }
    }

    pub fn setting(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Cuda => "cuda",
        }
    }

    fn runtime_dir(self, root: &Path) -> PathBuf {
        root.join(match self {
            Self::Cpu => "runtime-cpu",
            Self::Cuda => "runtime-cuda",
        })
    }

    fn marker(self, root: &Path) -> PathBuf {
        root.join(match self {
            Self::Cpu => "runtime-cpu.complete",
            Self::Cuda => "runtime-cuda.complete",
        })
    }

    fn runtime_spec(self) -> (&'static str, &'static str, usize, u64) {
        match self {
            Self::Cpu => (
                CPU_RUNTIME_URL,
                CPU_RUNTIME_SHA256,
                CPU_RUNTIME_MAX_BYTES,
                CPU_RUNTIME_MAX_UNPACKED,
            ),
            Self::Cuda => (
                CUDA_RUNTIME_URL,
                CUDA_RUNTIME_SHA256,
                CUDA_RUNTIME_MAX_BYTES,
                CUDA_RUNTIME_MAX_UNPACKED,
            ),
        }
    }
}

impl LocalWhisper {
    /// Share one resident server between the selected CPU or CUDA backend.
    pub async fn shared(backend: Backend) -> Result<Arc<Self>> {
        let _guard = START_LOCK.get_or_init(|| AsyncMutex::new(())).lock().await;
        let cache = SHARED_SERVER.get_or_init(|| Mutex::new(Weak::new()));
        if let Some(server) = cache.lock().upgrade() {
            ensure!(
                server.backend == backend,
                "Останови перевод перед переключением Whisper CPU/GPU"
            );
            return Ok(server);
        }

        ensure!(
            Self::is_installed(backend)?,
            "Выбранный движок Whisper не установлен. Открой «Сервисы» и нажми «Установить»."
        );
        let server = Arc::new(Self::start(backend).await?);
        *cache.lock() = Arc::downgrade(&server);
        Ok(server)
    }

    /// Download the common multilingual base model and selected CPU/CUDA runtime.
    pub async fn install(
        backend: Backend,
        progress: Option<Sender<InstallProgress>>,
    ) -> Result<()> {
        report_progress(progress.as_ref(), "Подготовка Whisper", 0, None);
        let _guard = START_LOCK.get_or_init(|| AsyncMutex::new(())).lock().await;
        ensure!(
            !SHARED_SERVER
                .get()
                .is_some_and(|cache| cache.lock().upgrade().is_some()),
            "Останови перевод перед установкой или удалением Whisper"
        );

        if backend == Backend::Cuda {
            tokio::task::spawn_blocking(cuda_device_info).await??;
        }

        let root = data_root()?;
        fs::create_dir_all(&root).with_context(|| {
            format!("Не удалось создать каталог Whisper: {}", root.display())
        })?;
        let legacy_root = legacy_data_root()?;
        let target_root = root.clone();
        tokio::task::spawn_blocking(move || migrate_legacy_install(&legacy_root, &target_root))
            .await??;

        let model_path = root.join(MODEL_NAME);
        let model_valid = model_path.is_file()
            && tokio::task::spawn_blocking({
                let path = model_path.clone();
                move || file_sha256(&path)
            })
            .await??
            .eq_ignore_ascii_case(MODEL_SHA256);
        if !model_valid {
            let stage = download_verified_to_temp(
                MODEL_URL,
                MODEL_MAX_BYTES,
                MODEL_SHA256,
                "Whisper base model",
                &root,
                progress.as_ref(),
                "Загрузка модели Whisper",
            )
            .await?;
            let destination = model_path.clone();
            tokio::task::spawn_blocking(move || {
                if destination.exists() {
                    fs::remove_file(&destination)?;
                }
                stage.persist(destination).map(|_| ()).map_err(|e| e.error)
            })
            .await??;
        }
        fs::write(root.join("model.complete"), b"ready")?;

        let runtime_dir = backend.runtime_dir(&root);
        let runtime_marker = backend.marker(&root);
        if !runtime_marker.is_file()
            || find_file(&runtime_dir, "whisper-server.exe")?.is_none()
            || (backend == Backend::Cuda
                && find_file(&runtime_dir, "ggml-cuda.dll")?.is_none())
        {
            if runtime_dir.exists() {
                tokio::task::spawn_blocking({
                    let path = runtime_dir.clone();
                    move || fs::remove_dir_all(path)
                })
                .await??;
            }

            let (url, digest, max_bytes, max_unpacked) = backend.runtime_spec();
            let archive = download_verified_to_temp(
                url,
                max_bytes,
                digest,
                match backend {
                    Backend::Cpu => "Whisper CPU runtime",
                    Backend::Cuda => "Whisper CUDA runtime",
                },
                &root,
                progress.as_ref(),
                match backend {
                    Backend::Cpu => "Загрузка Whisper CPU",
                    Backend::Cuda => "Загрузка Whisper CUDA",
                },
            )
            .await?;

            let stage_dir = root.join(match backend {
                Backend::Cpu => "runtime-cpu.installing",
                Backend::Cuda => "runtime-cuda.installing",
            });
            if stage_dir.exists() {
                let old = stage_dir.clone();
                tokio::task::spawn_blocking(move || fs::remove_dir_all(old)).await??;
            }
            report_progress(
                progress.as_ref(),
                "Распаковка движка Whisper",
                0,
                None,
            );
            let archive_path = archive.path().to_path_buf();
            let stage_target = stage_dir.clone();
            tokio::task::spawn_blocking(move || {
                extract_zip_file(&archive_path, &stage_target, max_unpacked)?;
                find_file(&stage_target, "whisper-server.exe")?
                    .context("В архиве Whisper не найден whisper-server.exe")?;
                if backend == Backend::Cuda {
                    find_file(&stage_target, "ggml-cuda.dll")?
                        .context("В CUDA-архиве Whisper не найден ggml-cuda.dll")?;
                }
                drop(archive);
                Ok::<_, anyhow::Error>(())
            })
            .await??;

            if runtime_dir.exists() {
                let old = runtime_dir.clone();
                tokio::task::spawn_blocking(move || fs::remove_dir_all(old)).await??;
            }
            tokio::task::spawn_blocking({
                let stage = stage_dir.clone();
                let destination = runtime_dir.clone();
                move || fs::rename(stage, destination)
            })
            .await??;
            fs::write(&runtime_marker, b"ready")?;
        }

        ensure!(Self::is_installed(backend)?, "Whisper не прошёл проверку установки");
        remove_stale_artifact(&root.join(LEGACY_MODEL_NAME))?;
        report_progress(progress.as_ref(), "Whisper установлен", 1, Some(1));
        Ok(())
    }

    pub fn is_installed(backend: Backend) -> Result<bool> {
        let root = data_root()?;
        if !root.join("model.complete").is_file() || !backend.marker(&root).is_file() {
            return Ok(false);
        }
        let model = root.join(MODEL_NAME);
        if !fs::metadata(model)
            .map(|metadata| metadata.len() >= MODEL_MIN_BYTES)
            .unwrap_or(false)
        {
            return Ok(false);
        }
        let runtime = backend.runtime_dir(&root);
        if find_file(&runtime, "whisper-server.exe")?.is_none() {
            return Ok(false);
        }
        if backend == Backend::Cuda && find_file(&runtime, "ggml-cuda.dll")?.is_none() {
            return Ok(false);
        }
        Ok(true)
    }

    pub fn uninstall_backend(backend: Backend) -> Result<()> {
        ensure!(
            !SHARED_SERVER
                .get()
                .is_some_and(|cache| cache.lock().upgrade().is_some()),
            "Останови перевод перед удалением Whisper"
        );
        let root = data_root()?;
        remove_backend_at(&root, backend)
    }

    /// Recover incomplete downloads, extraction folders, and interrupted removals.
    /// A runtime is kept only when its required executable files are present.
    pub fn recover_interrupted_install() -> Result<()> {
        let root = data_root()?;
        let models = root.parent().context("Не найден каталог моделей")?;
        remove_stale_artifact(&models.join("whisper.removing"))?;
        if !root.exists() {
            return Ok(());
        }

        cleanup_download_temps(&root)?;
        for backend in [Backend::Cpu, Backend::Cuda] {
            let runtime = backend.runtime_dir(&root);
            let stage = root.join(match backend {
                Backend::Cpu => "runtime-cpu.installing",
                Backend::Cuda => "runtime-cuda.installing",
            });
            let runtime_name = runtime.file_name()
                .context("У каталога Whisper нет имени")?
                .to_string_lossy();
            let tombstone = runtime.with_file_name(format!("{runtime_name}.removing"));
            remove_stale_artifact(&stage)?;
            remove_stale_artifact(&tombstone)?;

            let runtime_valid = find_file(&runtime, "whisper-server.exe")?.is_some()
                && (backend != Backend::Cuda
                    || find_file(&runtime, "ggml-cuda.dll")?.is_some());
            let marker = backend.marker(&root);
            if runtime_valid {
                if !marker.is_file() {
                    fs::write(&marker, b"ready")?;
                }
            } else {
                remove_stale_artifact(&marker)?;
                remove_stale_artifact(&runtime)?;
            }
        }

        let model = root.join(MODEL_NAME);
        let model_marker = root.join("model.complete");
        let model_size_valid = fs::metadata(&model)
            .map(|metadata| metadata.len() >= MODEL_MIN_BYTES)
            .unwrap_or(false);
        if model_marker.is_file() && !model_size_valid {
            remove_stale_artifact(&model_marker)?;
            remove_stale_artifact(&model)?;
        } else if model.exists() && !model_marker.is_file() {
            let valid = model_size_valid
                && file_sha256(&model)?.eq_ignore_ascii_case(MODEL_SHA256);
            if valid {
                fs::write(&model_marker, b"ready")?;
            } else {
                remove_stale_artifact(&model)?;
            }
        }
        if fs::metadata(&model).is_ok_and(|metadata| metadata.len() >= MODEL_MIN_BYTES) {
            remove_stale_artifact(&root.join(LEGACY_MODEL_NAME))?;
        }
        Ok(())
    }

    async fn start(backend: Backend) -> Result<Self> {
        let root = data_root()?;
        ensure!(
            Self::is_installed(backend)?,
            "Выбранный движок Whisper не установлен"
        );
        if backend == Backend::Cuda {
            tokio::task::spawn_blocking(cuda_device_info).await??;
        }
        let runtime_dir = backend.runtime_dir(&root);
        let server_path = find_file(&runtime_dir, "whisper-server.exe")?
            .context("Не найден установленный whisper-server.exe")?;
        let model_path = root.join(MODEL_NAME);
        let model_valid = tokio::task::spawn_blocking({
            let path = model_path.clone();
            move || file_sha256(&path)
        })
        .await??
        .eq_ignore_ascii_case(MODEL_SHA256);
        ensure!(model_valid, "Контрольная сумма установленной модели Whisper не совпадает");

        let port = {
            let listener = TcpListener::bind(("127.0.0.1", 0))
                .context("Не удалось выбрать локальный порт Whisper")?;
            listener.local_addr()?.port()
        };
        let base_url = format!("http://127.0.0.1:{port}");
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(75))
            .build()
            .context("Не удалось создать HTTP-клиент Whisper")?;

        let thread_count = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(2)
            .clamp(1, 8)
            .to_string();
        let mut command = Command::new(&server_path);
        command
            .arg("-m")
            .arg(&model_path)
            .arg("-t")
            .arg(thread_count)
            .args(["-l", "auto", "--host", "127.0.0.1", "--port"])
            .arg(port.to_string());
        if backend == Backend::Cpu {
            command.arg("-ng");
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut command);
        let spawned = command
            .spawn()
            .with_context(|| format!("Не удалось запустить {}", server_path.display()))?;
        if let Err(error) = crate::platform::assign_child_process(spawned.id()) {
            let mut child = spawned;
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Не удалось зарегистрировать Whisper для корректного завершения");
        }
        let mut child = ChildGuard(Some(spawned));

        let started = Instant::now();
        let mut ready = false;
        while started.elapsed() < SERVER_START_TIMEOUT {
            if let Some(status) = child
                .0
                .as_mut()
                .context("Whisper-процесс потерян")?
                .try_wait()
                .context("Не удалось проверить whisper-server")?
            {
                bail!("whisper-server завершился при запуске (код: {status})");
            }
            if let Ok(Ok(response)) = tokio::time::timeout(
                Duration::from_secs(2),
                client.get(format!("{base_url}/health")).send(),
            )
            .await
                && response.status().is_success()
            {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        if !ready {
            bail!("Whisper не загрузил модель за 90 секунд");
        }

        let child = child.0.take().context("Whisper-процесс потерян после запуска")?;
        Ok(Self {
            child: Mutex::new(child),
            client,
            base_url,
            inference_lock: AsyncMutex::new(()),
            backend,
        })
    }

    pub async fn transcribe(&self, wav: Vec<u8>) -> Result<Transcription> {
        let _guard = self.inference_lock.lock().await;
        ensure!(!wav.is_empty(), "Для Whisper не получено аудио");

        let file = multipart::Part::bytes(wav)
            .file_name("utterance.wav")
            .mime_str("audio/wav")?;
        let form = multipart::Form::new()
            .part("file", file)
            .text("language", "auto")
            // Compare multiple complete word sequences for acoustically similar words.
            .text("beam_size", "5")
            // Keep linguistic context between segments in longer phrases.
            .text("no_context", "false")
            .text("response_format", "verbose_json")
            .text("no_timestamps", "true");

        let response = self
            .client
            .post(format!("{}/inference", self.base_url))
            .multipart(form)
            .send()
            .await
            .context("Локальный запрос Whisper не выполнен")?;
        let status = response.status();
        let body = response.bytes().await?;
        ensure!(
            status.is_success(),
            "Whisper HTTP {status}: {}",
            String::from_utf8_lossy(&body).chars().take(220).collect::<String>()
        );
        let value: Value =
            serde_json::from_slice(&body).context("Whisper вернул некорректный JSON")?;
        parse_transcription(&value)
    }
}

impl Drop for LocalWhisper {
    fn drop(&mut self) {
        let mut child = self.child.lock();
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn parse_transcription(value: &Value) -> Result<Transcription> {
    let text = value["text"].as_str().unwrap_or("").trim().to_owned();
    let best = value["language_probabilities"]
        .as_object()
        .and_then(|probabilities| {
            probabilities
                .iter()
                .filter_map(|(language, score)| {
                    score
                        .as_f64()
                        .filter(|score| score.is_finite())
                        .map(|score| (language.to_owned(), score))
                })
                .max_by(|left, right| left.1.total_cmp(&right.1))
        });

    let language = best
        .as_ref()
        .map(|(language, _)| normalize_language(language))
        .filter(|language| !language.is_empty())
        .or_else(|| {
            ["detected_language", "language"]
                .iter()
                .find_map(|key| value[*key].as_str().map(normalize_language))
                .filter(|language| !language.is_empty())
        })
        .unwrap_or_else(|| "auto".into());

    let confidence = best
        .as_ref()
        .map(|(_, score)| *score)
        .or_else(|| {
            value["detected_language_probability"]
                .as_f64()
                .filter(|probability| probability.is_finite())
        });

    Ok(Transcription {
        text,
        language,
        confidence,
    })
}

fn normalize_language(language: &str) -> String {
    let normalized = language.trim().to_ascii_lowercase();
    let base = normalized.split(['-', '_']).next().unwrap_or("");
    match base {
        "russian" => "ru".into(),
        "english" => "en".into(),
        "german" => "de".into(),
        "french" => "fr".into(),
        "spanish" => "es".into(),
        "dutch" => "nl".into(),
        "japanese" => "ja".into(),
        "korean" => "ko".into(),
        "chinese" => "zh".into(),
        "portuguese" => "pt".into(),
        "ukrainian" => "uk".into(),
        "polish" => "pl".into(),
        "italian" => "it".into(),
        "turkish" => "tr".into(),
        "arabic" => "ar".into(),
        "hindi" => "hi".into(),
        "swedish" => "sv".into(),
        "danish" => "da".into(),
        "norwegian" => "no".into(),
        "finnish" => "fi".into(),
        "czech" => "cs".into(),
        "greek" => "el".into(),
        "hebrew" => "he".into(),
        "indonesian" => "id".into(),
        "vietnamese" => "vi".into(),
        "thai" => "th".into(),
        "persian" => "fa".into(),
        "hungarian" => "hu".into(),
        "romanian" => "ro".into(),
        "bulgarian" => "bg".into(),
        "serbian" => "sr".into(),
        "croatian" => "hr".into(),
        "catalan" => "ca".into(),
        "afrikaans" => "af".into(),
        "belarusian" => "be".into(),
        "estonian" => "et".into(),
        "latvian" => "lv".into(),
        "lithuanian" => "lt".into(),
        "slovak" => "sk".into(),
        "slovenian" => "sl".into(),
        "tagalog" | "filipino" => "tl".into(),
        "yiddish" => "yi".into(),
        code if (2..=3).contains(&code.len())
            && code.chars().all(|character| character.is_ascii_alphabetic()) =>
        {
            code.into()
        }
        _ => String::new(),
    }
}

fn remove_backend_at(root: &Path, backend: Backend) -> Result<()> {
    let runtime = backend.runtime_dir(root);
    let marker = backend.marker(root);
    remove_directory_transactionally(&runtime)?;
    remove_stale_artifact(&marker)?;
    ensure!(
        !runtime.exists() && !marker.exists(),
        "Движок Whisper {} не удалён полностью",
        backend.setting()
    );
    Ok(())
}

async fn download_verified_to_temp(
    url: &str,
    max_bytes: usize,
    expected_sha256: &str,
    label: &str,
    directory: &Path,
    progress: Option<&Sender<InstallProgress>>,
    progress_stage: &str,
) -> Result<tempfile::NamedTempFile> {
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(900))
        .build()?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    let content_length = response.content_length();
    if let Some(size) = content_length {
        ensure!(size <= max_bytes as u64, "{label}: файл превышает допустимый размер");
    }
    report_progress(progress, progress_stage, 0, content_length);

    let mut stage = tempfile::Builder::new()
        .prefix(TEMP_DOWNLOAD_PREFIX)
        .tempfile_in(directory)?;
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    while let Some(chunk) = response.chunk().await? {
        total = total.saturating_add(chunk.len());
        ensure!(total <= max_bytes, "{label}: файл превышает допустимый размер");
        hasher.update(&chunk);
        stage.write_all(&chunk)?;
        report_progress(progress, progress_stage, total as u64, content_length);
    }
    ensure!(total > 0, "{label}: файл пуст");
    stage.as_file().sync_all()?;
    let actual = format!("{:x}", hasher.finalize());
    ensure!(
        actual.eq_ignore_ascii_case(expected_sha256),
        "{label}: контрольная сумма SHA-256 не совпадает"
    );
    Ok(stage)
}

fn data_root() -> Result<PathBuf> {
    let executable = std::env::current_exe().context("Не удалось определить путь к VRCLT.exe")?;
    let directory = executable
        .parent()
        .context("У VRCLT.exe не найден родительский каталог")?;
    Ok(directory.join("data").join("models").join("whisper"))
}

fn legacy_data_root() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .context("Windows не предоставил LOCALAPPDATA")?;
    Ok(base.join("vrclt").join("models").join("whisper"))
}

fn migrate_legacy_install(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target)?;
    let target_runtime = target.join("runtime-cpu");
    let target_model = target.join(MODEL_NAME);

    // PR #13 already stored the CPU runtime beside VRCLT.exe, using the old
    // runtime/ layout. Move that installation in place before checking AppData.
    let in_place_runtime = target.join("runtime");
    if target.join("runtime.complete").is_file()
        && !target.join("runtime-cpu.complete").is_file()
        && find_file(&in_place_runtime, "whisper-server.exe")?.is_some()
    {
        if target_runtime.exists() {
            fs::remove_dir_all(&target_runtime)?;
        }
        if fs::rename(&in_place_runtime, &target_runtime).is_err() {
            copy_directory(&in_place_runtime, &target_runtime)?;
            fs::remove_dir_all(&in_place_runtime)?;
        }
        fs::write(target.join("runtime-cpu.complete"), b"ready")?;
        let _ = fs::remove_file(target.join("runtime.complete"));
    }

    if !source.is_dir() {
        return Ok(());
    }
    let source_runtime = source.join("runtime");
    let source_model = source.join(MODEL_NAME);
    if !source.join("runtime.complete").is_file()
        || find_file(&source_runtime, "whisper-server.exe")?.is_none()
        || !source_model.is_file()
    {
        return Ok(());
    }

    if !target.join("runtime-cpu.complete").is_file() {
        if target_runtime.exists() {
            fs::remove_dir_all(&target_runtime)?;
        }
        copy_directory(&source_runtime, &target_runtime)?;
        ensure!(
            find_file(&target_runtime, "whisper-server.exe")?.is_some(),
            "Старая CPU-сборка Whisper не прошла проверку"
        );
        fs::write(target.join("runtime-cpu.complete"), b"ready")?;
    }

    if !target_model.is_file() {
        fs::copy(&source_model, &target_model)?;
    }
    let digest = file_sha256(&target_model)?;
    if !digest.eq_ignore_ascii_case(MODEL_SHA256) {
        bail!("Старая модель Whisper повреждена; исходная копия оставлена без изменений");
    }
    fs::write(target.join("model.complete"), b"ready")?;
    fs::remove_dir_all(source)
        .context("Whisper перенесён, но старый каталог в AppData удалить не удалось")?;
    Ok(())
}

/// Copy a directory tree when a rename cannot cross filesystem boundaries.
fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    ensure!(
        source.is_dir(),
        "Каталог старой сборки Whisper не найден: {}",
        source.display()
    );
    fs::create_dir_all(destination)?;

    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let file_type = entry.file_type()?;

        if file_type.is_dir() {
            copy_directory(&source_path, &destination_path)?;
        } else if file_type.is_file() {
            fs::copy(&source_path, &destination_path).with_context(|| {
                format!("Не удалось скопировать файл {}", source_path.display())
            })?;
        } else {
            bail!(
                "В сборке Whisper найден неподдерживаемый тип файла: {}",
                source_path.display()
            );
        }
    }

    Ok(())
}

fn cuda_device_info() -> Result<String> {
    let mut candidates = Vec::new();
    if let Some(windows) = std::env::var_os("WINDIR") {
        candidates.push(PathBuf::from(windows).join("System32").join("nvidia-smi.exe"));
    }
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(
            PathBuf::from(program_files)
                .join("NVIDIA Corporation")
                .join("NVSMI")
                .join("nvidia-smi.exe"),
        );
    }
    candidates.push(PathBuf::from("nvidia-smi.exe"));

    let mut last_error = String::new();
    for candidate in candidates {
        let mut command = Command::new(&candidate);
        command.args(["--query-gpu=name,driver_version", "--format=csv,noheader"]);
        hide_console(&mut command);
        let mut child = match command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            Ok(child) => child,
            Err(error) => {
                last_error = error.to_string();
                continue;
            }
        };
        if let Err(error) = crate::platform::assign_child_process(child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Не удалось зарегистрировать NVIDIA-SMI для завершения");
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            last_error = format!("nvidia-smi завершился с кодом {}", output.status);
            continue;
        }
        let line = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_owned();
        if line.is_empty() {
            last_error = "NVIDIA GPU не обнаружена".into();
            continue;
        }
        let Some((name, driver)) = line.rsplit_once(',') else {
            last_error = "Не удалось прочитать версию драйвера NVIDIA".into();
            continue;
        };
        let mut version = driver.trim().split('.');
        let major = version.next().and_then(|part| part.parse::<u32>().ok()).unwrap_or(0);
        let minor = version.next().and_then(|part| part.parse::<u32>().ok()).unwrap_or(0);
        ensure!(
            major > 551 || major == 551 && minor >= 61,
            "Для Whisper CUDA 12.4 нужен драйвер NVIDIA 551.61 или новее. Сейчас установлен {driver}."
        );
        return Ok(name.trim().to_owned());
    }
    bail!("Не удалось обнаружить NVIDIA GPU через nvidia-smi: {last_error}")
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

fn extract_zip_file(archive_path: &Path, destination: &Path, max_unpacked: u64) -> Result<()> {
    fs::create_dir_all(destination)?;
    let archive_file = fs::File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(archive_file)?;
    let mut remaining = max_unpacked;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let relative = entry
            .enclosed_name()
            .context("В архиве Whisper найден небезопасный путь")?;
        if entry.is_symlink() {
            continue;
        }
        let path = destination.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&path)?;
            continue;
        }
        ensure!(
            entry.size() <= remaining,
            "Распакованный архив Whisper превышает допустимый размер"
        );
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::File::create(path)?;
        let written = std::io::copy(&mut entry.by_ref().take(remaining + 1), &mut file)?;
        ensure!(
            written <= remaining,
            "Распакованный архив Whisper превышает допустимый размер"
        );
        remaining -= written;
    }
    Ok(())
}

fn find_file(root: &Path, name: &str) -> Result<Option<PathBuf>> {
    if !root.exists() {
        return Ok(None);
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            return Ok(Some(path));
        }
        if path.is_dir()
            && let Some(found) = find_file(&path, name)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000 | 0x0000_4000);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_setting_defaults_safely_to_cpu_and_accepts_cuda() {
        assert_eq!(Backend::from_setting("cpu"), Backend::Cpu);
        assert_eq!(Backend::from_setting("cuda"), Backend::Cuda);
        assert_eq!(Backend::from_setting("CUDA"), Backend::Cuda);
        assert_eq!(Backend::from_setting("invalid"), Backend::Cpu);
        assert_eq!(Backend::Cpu.setting(), "cpu");
        assert_eq!(Backend::Cuda.setting(), "cuda");
    }

    #[test]
    fn removing_cpu_engine_deletes_its_runtime_but_keeps_cuda_and_shared_model() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cpu = Backend::Cpu.runtime_dir(root);
        let cuda = Backend::Cuda.runtime_dir(root);
        fs::create_dir_all(&cpu).unwrap();
        fs::create_dir_all(&cuda).unwrap();
        fs::write(cpu.join("whisper-server.exe"), b"cpu").unwrap();
        fs::write(cuda.join("whisper-server.exe"), b"cuda").unwrap();
        fs::write(root.join(MODEL_NAME), b"shared model").unwrap();
        fs::write(Backend::Cpu.marker(root), b"ready").unwrap();
        fs::write(Backend::Cuda.marker(root), b"ready").unwrap();

        remove_backend_at(root, Backend::Cpu).unwrap();

        assert!(!cpu.exists());
        assert!(!Backend::Cpu.marker(root).exists());
        assert!(cuda.join("whisper-server.exe").is_file());
        assert!(Backend::Cuda.marker(root).is_file());
        assert!(root.join(MODEL_NAME).is_file());
    }

    #[test]
    fn removing_cuda_engine_deletes_its_runtime_but_keeps_cpu_and_shared_model() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let cpu = Backend::Cpu.runtime_dir(root);
        let cuda = Backend::Cuda.runtime_dir(root);
        fs::create_dir_all(&cpu).unwrap();
        fs::create_dir_all(&cuda).unwrap();
        fs::write(cpu.join("whisper-server.exe"), b"cpu").unwrap();
        fs::write(cuda.join("whisper-server.exe"), b"cuda").unwrap();
        fs::write(cuda.join("ggml-cuda.dll"), b"cuda").unwrap();
        fs::write(root.join(MODEL_NAME), b"shared model").unwrap();
        fs::write(Backend::Cpu.marker(root), b"ready").unwrap();
        fs::write(Backend::Cuda.marker(root), b"ready").unwrap();

        remove_backend_at(root, Backend::Cuda).unwrap();

        assert!(!cuda.exists());
        assert!(!Backend::Cuda.marker(root).exists());
        assert!(cpu.join("whisper-server.exe").is_file());
        assert!(Backend::Cpu.marker(root).is_file());
        assert!(root.join(MODEL_NAME).is_file());
    }

    #[test]
    fn parses_russian_language_probability_and_punctuation() {
        let value = serde_json::json!({
            "text": "Привет! Ты уже идёшь?",
            "detected_language": "russian",
            "detected_language_probability": 0.91,
            "language_probabilities": {"ru": 0.91, "en": 0.02}
        });
        let result = parse_transcription(&value).unwrap();
        assert_eq!(result.text, "Привет! Ты уже идёшь?");
        assert_eq!(result.language, "ru");
        assert!(result.is_confident_russian());
    }

    #[test]
    fn rejects_missing_language_confidence() {
        let uncertain = parse_transcription(&serde_json::json!({
            "text": "Добрый день.",
            "language": "Russian"
        })).unwrap();
        assert!(!uncertain.is_confident_russian());
    }

    #[test]
    fn rejects_english_and_uncertain_microphone_audio() {
        let english = parse_transcription(&serde_json::json!({
            "text": "Hello, how are you?",
            "detected_language_probability": 0.95,
            "language_probabilities": {"en": 0.95, "ru": 0.01}
        })).unwrap();
        assert!(!english.is_confident_russian());

        let uncertain = parse_transcription(&serde_json::json!({
            "text": "Да.",
            "detected_language_probability": 0.31,
            "language_probabilities": {"ru": 0.31, "en": 0.29}
        })).unwrap();
        assert!(!uncertain.is_confident_russian());
    }
}
