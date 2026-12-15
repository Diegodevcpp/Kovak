use super::super::{Launcher, Reply, reply};
use crate::{config::Config, mods};
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub(crate) fn list_mods(config: Config) -> mods::ModList {
    mods::list(&config)
}

#[tauri::command]
pub(crate) fn check_mods_dir(config: Config, path: PathBuf) -> Reply<PathBuf> {
    reply(mods::validate_extra_dir(&config, &path))
}

#[tauri::command]
pub(crate) fn toggle_mod(
    state: State<'_, Launcher>,
    config: Config,
    path: PathBuf,
    enabled: bool,
) -> Reply<PathBuf> {
    state.change_mod(|| mods::set_enabled(&config, &path, enabled))
}

#[tauri::command]
pub(crate) fn toggle_vise(state: State<'_, Launcher>, config: Config, enabled: bool) -> Reply<()> {
    state.change_mod(|| mods::set_vise_enabled(&config, enabled))
}

#[tauri::command]
pub(crate) fn toggle_vise_item(
    state: State<'_, Launcher>,
    config: Config,
    kind: String,
    name: String,
    enabled: bool,
) -> Reply<()> {
    state.change_mod(|| mods::set_vise_item_enabled(&config, &kind, &name, enabled))
}

#[tauri::command]
pub(crate) fn open_mods_folder(config: Config, kind: String) -> Reply<()> {
    reply((|| {
        let dir = mods::open_target(&config, &kind)?;
        super::files::open_directory(&dir)
    })())
}
