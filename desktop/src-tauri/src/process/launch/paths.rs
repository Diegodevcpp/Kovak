use super::*;
impl Builder<'_> {
    pub(super) fn storage(&mut self) -> Result<()> {
        let config = self.config;
        let paths = &config.paths;
        let root = self.root;
        let child = &mut self.plan;
        config::validate_path("gameDir", &paths.game_dir)?;
        config::validate_path("cacheDir", &paths.cache_dir)?;
        config::validate_path("shaderReplace", &paths.shader_replace)?;

        fs::create_dir_all(&paths.cache_dir).context("Creating the shader cache directory")?;
        child
            .env("KOVAK_GAME_DIR", &paths.game_dir)
            .env("KOVAK_CACHE_DIR", &paths.cache_dir);
        let source_shaders =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/shaders/replace");
        let shader_replace = if !paths.shader_replace.as_os_str().is_empty() {
            if !paths.shader_replace.is_dir() {
                anyhow::bail!(
                    "The configured shader-replace folder does not exist: {}. Extract the full kovak-win64.zip archive or fix Shader Replacements in Settings -> Advanced.",
                    paths.shader_replace.display()
                );
            }
            Some(paths.shader_replace.clone())
        } else {
            [root.join("shader-replace"), source_shaders]
                .into_iter()
                .find(|path| path.is_dir())
        };
        let Some(dir) = shader_replace else {
            anyhow::bail!(
                "Missing 'shader-replace' folder next to kovak.exe ({}). Extract the full kovak-win64.zip archive (including the shader-replace folder) into one folder, not just the .exe files.",
                root.join("shader-replace").display()
            );
        };
        child.env("KOVAK_SHADER_REPLACE", dir);

        Ok(())
    }
    pub(super) fn game_files(&mut self) -> Result<()> {
        let config = self.config;
        let paths = &config.paths;
        let root = self.root;
        let child = &mut self.plan;
        // A moved game folder can leave a stale, automatically saved path (#311).
        // Only a missing file should fall back. Keep reporting invalid or inaccessible paths.
        let saved_bindings = !paths.bindings.as_os_str().is_empty()
            && paths
                .bindings
                .try_exists()
                .context("Checking the key bindings file (Settings -> Keybinds)")?;
        if saved_bindings {
            config::validate_path("bindings", &paths.bindings)
                .context("Key bindings file (Settings -> Keybinds)")?;
        }
        let data = config::data_dir(&paths.data_dir)?;
        child.env("KOVAK_DATA_DIR", data);
        let dlss_dir = resolve_runtime_dir(root, &paths.game_dir, "dlss", "nvngx_dlss.dll")
            .unwrap_or_else(|| root.join("dlss"));
        let fsr_dir = resolve_runtime_dir(
            root,
            &paths.game_dir,
            "fsr",
            "amd_fidelityfx_loader_dx12.dll",
        )
        .unwrap_or_else(|| root.join("fsr"));
        let xess_dir = resolve_runtime_dir(root, &paths.game_dir, "xess", "libxess.dll")
            .or_else(|| resolve_runtime_dir(root, &paths.game_dir, "xess", "libxess_fg.dll"))
            .unwrap_or_else(|| root.join("xess"));
        let streamline_dir =
            resolve_runtime_dir(root, &paths.game_dir, "streamline", "sl.interposer.dll");
        child
            .env("KOVAK_DLSS_PATH", dlss_dir)
            .env("KOVAK_FSR_PATH", fsr_dir)
            .env("KOVAK_XESS_PATH", &xess_dir);
        if let Some(ref dir) = streamline_dir {
            child.env("KOVAK_STREAMLINE_DIR", dir);
        }
        let bindings_file = if saved_bindings {
            Some(paths.bindings.clone())
        } else {
            let candidate = paths.game_dir.join("bindings.ini");
            if candidate.is_file() {
                Some(candidate)
            } else if crate::bindings::save(&candidate, crate::bindings::Bindings::default())
                .is_ok()
            {
                Some(candidate)
            } else {
                let fallback = paths.data_dir.join("bindings.ini");
                if fallback.is_file()
                    || crate::bindings::save(&fallback, crate::bindings::Bindings::default())
                        .is_ok()
                {
                    Some(fallback)
                } else {
                    None
                }
            }
        };
        if let Some(bindings) = bindings_file {
            child.env("KOVAK_MNK_BINDINGS", bindings);
        }
        child.env("KOVAK_OVERLAY_THEME", overlay_theme_env(&config.theme));

        let launch = &config.launch;
        let saved_settings = crate::settings::load(&paths.data_dir).unwrap_or_default();
        let xess_fg_mult =
            if saved_settings.get("frame_generator").map(String::as_str) == Some("xess") {
                match saved_settings.get("frame_generation").map(String::as_str) {
                    Some("2x") => Some("2"),
                    Some("3x") => Some("3"),
                    Some("4x") => Some("4"),
                    _ => None,
                }
            } else {
                None
            };
        if let Some(mult) = xess_fg_mult {
            child.env("KOVAK_XESS_FG", mult);
        } else if let Some(mfg) =
            resolve_mfg_unlocker(root, &paths.game_dir, launch, streamline_dir.is_some())?
        {
            child.env("KOVAK_MFG_UNLOCKER", mfg);
            // Project Kovak already configures the unlocker: keep its first-launch menu closed.
            let ini = root.join(MFG_UI_INI);
            // Only a missing file is an empty one: a file that cannot be read as
            // text keeps the user's settings instead of being replaced.
            let text = match fs::read_to_string(&ini) {
                Ok(text) => Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
                Err(error) => {
                    eprintln!("could not read {}: {error}", ini.display());
                    None
                }
            };
            if let Some(seen) = text.as_deref().and_then(mfg_menu_marked_seen) {
                if let Err(error) = fs::write(&ini, seen) {
                    eprintln!("could not write {}: {error}", ini.display());
                }
            }
        }
        Ok(())
    }
}
