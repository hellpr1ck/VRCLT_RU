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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_removes_only_vrclt_download_temps() {
        let temp = tempfile::tempdir().unwrap();
        let partial = temp.path().join(format!("{TEMP_DOWNLOAD_PREFIX}abc.tmp"));
        let keep = temp.path().join("voices.json");
        fs::write(&partial, b"partial download").unwrap();
        fs::write(&keep, b"valid cache").unwrap();

        cleanup_download_temps(temp.path()).unwrap();

        assert!(!partial.exists());
        assert_eq!(fs::read(keep).unwrap().as_slice(), b"valid cache");
    }

    #[test]
    fn file_removal_is_complete_and_idempotent() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("voice.bin");
        fs::write(&file, b"voice").unwrap();

        remove_file_transactionally(&file).unwrap();
        remove_file_transactionally(&file).unwrap();

        assert!(!file.exists());
        assert!(!temp.path().join("voice.bin.removing").exists());
    }

    #[test]
    fn directory_removal_is_complete_and_idempotent() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("runtime");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("engine.dll"), b"engine").unwrap();

        remove_directory_transactionally(&directory).unwrap();
        remove_directory_transactionally(&directory).unwrap();

        assert!(!directory.exists());
        assert!(!temp.path().join("runtime.removing").exists());
    }

    #[test]
    fn startup_cleanup_removes_orphaned_removal_tombstones() {
        let temp = tempfile::tempdir().unwrap();
        let file_tombstone = temp.path().join("voice.bin.removing");
        let directory_tombstone = temp.path().join("runtime.removing");
        fs::write(&file_tombstone, b"partial removal").unwrap();
        fs::create_dir_all(&directory_tombstone).unwrap();
        fs::write(directory_tombstone.join("partial.dll"), b"partial").unwrap();

        cleanup_removing_files(temp.path()).unwrap();

        assert!(!file_tombstone.exists());
        assert!(!directory_tombstone.exists());
    }
}
