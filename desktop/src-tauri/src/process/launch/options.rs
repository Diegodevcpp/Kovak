use super::*;
impl Builder<'_> {
    pub(super) fn graphics(&mut self) {
        let config = self.config;
        let paths = &config.paths;
        let launch = &config.launch;
        let root = self.root;
        let child = &mut self.plan;
        if launch.resolution != DEFAULT {
            let resolution = SETTINGS.iter().find(|def| def.key == "resolution").unwrap();
            child.env(resolution.env.unwrap(), &launch.resolution);
        }
        if launch.dlss_preset != DEFAULT {
            child.env("KOVAK_DLSS_PRESET", &launch.dlss_preset);
        }
        if launch.dlss_int8 != "off" {
            let dir = resolve_runtime_dir(root, &paths.game_dir, "dlss-int8", "dlssg_sm86.dll")
                .unwrap_or_else(|| root.join("dlss-int8"));
            child
                .env("KOVAK_DLSS_INT8", &launch.dlss_int8)
                .env("KOVAK_DLSS_INT8_DIR", dir);
        }
        let owned = [
            (launch.ultimate_edition, "9PN4LLBR8RCH"),
            (launch.vice_city_pack, "9PLVSSH8849X"),
        ]
        .into_iter()
        .filter_map(|(owned, id)| owned.then_some(id))
        .collect::<Vec<_>>();
        if !owned.is_empty() {
            child.env("KOVAK_OWNED", owned.join(","));
        }

        child.env(
            "KOVAK_SUBRENDER_WORKERS",
            if launch.subrender_workers == 0 { "auto".into() } else { launch.subrender_workers.to_string() },
        );
        child
            .env("KOVAK_RT", "hardware")
            .env(
                "KOVAK_LAZY_PIPELINES",
                if launch.lazy_pipelines { "1" } else { "0" },
            )
            .env(
                "KOVAK_PERF_OVERLAY",
                if launch.perf_overlay { "1" } else { "0" },
            )
            .env("KOVAK_ULTRAWIDE", if launch.ultrawide { "1" } else { "0" });
        // Optional mods never block shader preparation or Play. A missing
        // custom folder is reported in Mods and can be cleared there.
        if launch.disable_native_mods {
            child.env(NATIVE_MODS_OVERRIDE, "1");
        } else if let Ok(Some(dir)) = crate::mods::extra_dir(config) {
            child.env("KOVAK_MODS_DIR", dir);
        }
        if launch.hide_pipeline_banner {
            child.env("KOVAK_HIDE_PIPELINE_BANNER", "1");
        }
        if !launch.game_language.is_empty() && launch.game_language != "auto" {
            child.env("KOVAK_GAME_LANGUAGE", &launch.game_language);
        }
        if !launch.allow_tearing {
            child.env("KOVAK_NO_TEARING", "1");
        }
        if launch.vsync {
            child.env("KOVAK_VSYNC", "1");
        }
        if !launch.async_compute {
            child.env("KOVAK_ASYNC_COMPUTE", "0");
        }
        if launch.weather_fix {
            child.env("KOVAK_WEATHER_FIX", "1");
        }
        // GPU crash diagnostics: the engine's device-removed data (DRED) switch,
        // set only when on. Not managed: a `KOVAK_D3D12_DRED` a user set by hand
        // is a diagnostic override and still reaches the game with this off.
        if launch.gpu_crash_diagnostics {
            child.env("KOVAK_D3D12_DRED", "1");
        }
        if let Some(bias) = launch.mip_bias {
            child.env("KOVAK_MIP_BIAS", bias.to_string());
        }
        if let Some(mb) = launch.kept_mips_mb {
            child.env("KOVAK_KEPT_MIPS_MB", mb.to_string());
        }
        if let Some(cap) = launch.dstorage_cache_gb {
            child.env("KOVAK_DSTORAGE_CACHE_GB", cap.to_string());
        }
    }
}
