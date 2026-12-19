use std::sync::mpsc::Sender;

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
