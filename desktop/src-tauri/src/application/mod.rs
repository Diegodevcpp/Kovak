//! Application operations and persistence policy, independent of IPC decoding.
pub(crate) mod commands;
mod persistence;

use crate::{config::Config, process, save_import, settings::Values};
use anyhow::Result;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tauri::AppHandle;

pub(crate) type Reply<T> = std::result::Result<T, String>;
pub(super) fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Clone)]
pub(crate) struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<bool>>,
    runner: process::Runner,
}

impl Launcher {
    pub(crate) fn new(base: PathBuf) -> Self {
        Self {
            base,
            operations: Arc::default(),
            settings_io: Arc::default(),
            runner: process::Runner::default(),
        }
    }

    pub(super) fn read_settings<T>(&self, read: impl FnOnce() -> Result<T>) -> Reply<T> {
        let _read = self.settings_io.lock().unwrap();
        reply(read())
    }

    pub(super) fn write_settings<T>(&self, write: impl FnOnce() -> Result<T>) -> Reply<T> {
        let _write = persistence::settings_write(&self.settings_io)?;
        reply(write())
    }

    pub(super) fn start(
        &self,
        app: AppHandle,
        config: Config,
        kind: process::Kind,
        changes: Values,
    ) -> Reply<()> {
        let _operation = self
            .operations
            .try_lock()
            .map_err(|_| "Runtime installation is in progress".to_owned())?;
        let _settings = self.settings_io.lock().unwrap();
        reply(self.runner.start(app, &self.base, config, kind, changes))
    }

    pub(crate) fn stop(&self) -> Reply<()> {
        reply(self.runner.stop())
    }

    pub(super) fn change_mod<T>(&self, change: impl FnOnce() -> Result<T>) -> Reply<T> {
        let _operation = self
            .operations
            .try_lock()
            .map_err(|_| "Another launcher operation is in progress".to_owned())?;
        if self.runner.busy() {
            return Err("Stop the current operation before changing mods.".into());
        }
        reply(change())
    }

    pub(super) fn import_saves(&self, source: &Path, data_dir: &Path) -> Reply<String> {
        // Preserve the process-start lock order: operation, then settings.
        let _operation = self
            .operations
            .try_lock()
            .map_err(|_| "Another launcher operation is in progress".to_owned())?;
        let _settings = self.settings_io.lock().unwrap();
        if self.runner.busy() {
            return Err("Stop the current operation before importing saves.".into());
        }
        reply(save_import::import_saves(source, data_dir))
    }
}
