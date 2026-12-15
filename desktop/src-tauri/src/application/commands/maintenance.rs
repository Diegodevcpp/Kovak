use super::super::{Launcher, Reply, reply};
use crate::{config::Config, pcsetup, process};
use std::path::PathBuf;
use tauri::{State, async_runtime};

pub(crate) fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.kovak_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
pub(crate) async fn pc_checks(
    state: State<'_, Launcher>,
    config: Config,
    console: String,
    texture: String,
) -> Reply<Vec<pcsetup::Check>> {
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || pcsetup::run_checks(&config, &root, &console, &texture))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn pc_fix(
    state: State<'_, Launcher>,
    config: Config,
    id: String,
) -> Reply<String> {
    let root = runtime_root(&state, &config);
    let result = async_runtime::spawn_blocking(move || pcsetup::apply(&id, &config, &root))
        .await
        .map_err(|error| error.to_string())?;
    reply(result)
}

#[tauri::command]
pub(crate) fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Vec<pcsetup::SaveSource> {
    pcsetup::find_saves(&data_dir, extra.as_deref())
}

#[tauri::command]
pub(crate) fn import_saves(
    state: State<'_, Launcher>,
    source: PathBuf,
    data_dir: PathBuf,
) -> Reply<String> {
    state.import_saves(&source, &data_dir)
}
