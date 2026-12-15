use super::super::{Launcher, Reply};
use crate::{
    bindings,
    config::{self, Config},
    settings::{self, Values},
};
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub(crate) fn save_config(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    state.write_settings(|| config.save(&state.base))
}

#[tauri::command]
pub(crate) fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    state.read_settings(|| config::data_dir(&data_dir).and_then(|dir| settings::load(&dir)))
}

#[tauri::command]
pub(crate) fn save_settings(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    changes: Values,
) -> Reply<Values> {
    state.write_settings(|| {
        config::data_dir(&data_dir).and_then(|dir| settings::save(&dir, &changes))
    })
}

#[tauri::command]
pub(crate) fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    state.read_settings(|| {
        bindings::load(&bindings::resolve_path(
            &bindings_path,
            &game_dir,
            &state.base,
        ))
    })
}

#[tauri::command]
pub(crate) fn save_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    bindings: bindings::Bindings,
) -> Reply<bindings::BindingsPayload> {
    state.write_settings(|| {
        bindings::save(
            &bindings::resolve_path(&bindings_path, &game_dir, &state.base),
            bindings,
        )
    })
}

#[tauri::command]
pub(crate) fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    state.write_settings(|| {
        bindings::reset(&bindings::resolve_path(
            &bindings_path,
            &game_dir,
            &state.base,
        ))
    })
}
