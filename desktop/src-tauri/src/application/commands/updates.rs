use super::super::{Launcher, Reply};
use crate::updater;
use std::path::PathBuf;
use tauri::{AppHandle, State};

#[tauri::command]
pub(crate) async fn check_update() -> Reply<updater::UpdateInfo> {
    Err("Updates are unavailable until a Project Kovak release source is configured.".into())
}

#[tauri::command]
pub(crate) async fn previous_releases() -> Reply<Vec<updater::UpdateInfo>> {
    Err(
        "Previous releases are unavailable until a Project Kovak release source is configured."
            .into(),
    )
}

#[tauri::command]
pub(crate) async fn install_update(
    _app: AppHandle,
    _state: State<'_, Launcher>,
    _kovak_exe: PathBuf,
    _version: Option<String>,
) -> Reply<updater::UpdateInfo> {
    Err("Updates are unavailable until a Project Kovak release source is configured.".into())
}
