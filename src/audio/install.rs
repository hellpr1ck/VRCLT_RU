use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::Path,
    sync::mpsc::Sender,
};

pub const TEMP_DOWNLOAD_PREFIX: &str = ".vrclt-install-";

/// Snapshot of a streamed local component installation.
#[derive(Clone, Debug, Default)]
pub struct InstallProgress {
    pub stage: String,
    pub downloaded: u64,
    pub total: Option<u64>,
}

pub fn report_progress(
    sender: Option<&Sender<InstallProgress>>,
    stage: &str,
    downloaded: u64,
    total: Option<u64>,
) {
    if let Some(sender) = sender {
        let _ = sender.send(InstallProgress {
            stage: stage.to_owned(),
            downloaded,
            total,
        });
    }
}

/// Remove orphaned downloads left when Windows terminates VRCLT before tempfile cleanup.
pub fn cleanup_download_temps(directory: &Path) -> Result<()> {
    if !directory.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)
        .with_context(|| format!("Не удалось проверить временные файлы: {}", directory.display()))?
    {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_file()
            && entry.file_name().to_string_lossy().starts_with(TEMP_DOWNLOAD_PREFIX)
        {
            fs::remove_file(entry.path()).with_context(|| {
                format!("Не удалось удалить незавершённую загрузку: {}", entry.path().display())
            })?;
        }
    }
    Ok(())
}

/// Remove a leftover file or directory without following symbolic links.
pub fn remove_stale_artifact(path: &Path) -> Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).with_context(|| {
            format!("Не удалось проверить временный файл: {}", path.display())
        }),
    };
    if metadata.file_type().is_dir() {
        fs::remove_dir_all(path)
            .with_context(|| format!("Не удалось удалить временный каталог: {}", path.display()))?;
    } else {
        fs::remove_file(path)
            .with_context(|| format!("Не удалось удалить временный файл: {}", path.display()))?;
    }
    Ok(())
}

/// Rename first, then delete. If the process is killed during deletion, startup
/// recovery can safely remove the deterministic tombstone.
pub fn remove_directory_transactionally(path: &Path) -> Result<()> {
    let name = path.file_name().context("У каталога нет имени")?.to_string_lossy();
    let tombstone = path.with_file_name(format!("{name}.removing"));
    remove_stale_artifact(&tombstone)?;
    if path.exists() {
        fs::rename(path, &tombstone)
            .with_context(|| format!("Не удалось подготовить удаление: {}", path.display()))?;
    }
    remove_stale_artifact(&tombstone)?;
    ensure!(
        !path.exists() && !tombstone.exists(),
        "Каталог не удалён полностью: {}",
        path.display()
    );
    Ok(())
}

/// Remove one installed file through a tombstone so interruption cannot leave
/// a half-deleted voice looking installed.
pub fn remove_file_transactionally(path: &Path) -> Result<()> {
    let name = path.file_name().context("У файла нет имени")?.to_string_lossy();
    let tombstone = path.with_file_name(format!("{name}.removing"));
    remove_stale_artifact(&tombstone)?;
    if path.exists() {
        fs::rename(path, &tombstone)
            .with_context(|| format!("Не удалось подготовить удаление: {}", path.display()))?;
    }
    remove_stale_artifact(&tombstone)?;
    ensure!(
        !path.exists() && !tombstone.exists(),
        "Файл не удалён полностью: {}",
        path.display()
    );
    Ok(())
}

/// Remove tombstones created by remove_file_transactionally from one directory.
pub fn cleanup_removing_files(directory: &Path) -> Result<()> {
    if !directory.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().ends_with(".removing") {
            remove_stale_artifact(&entry.path())?;
        }
    }
    Ok(())
}
