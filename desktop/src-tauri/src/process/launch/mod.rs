//! Resolve a launch in named phases; only the process adapter constructs OS commands.
use super::*;
use kovak_config::LaunchPlan;
mod input;
mod options;
mod paths;

pub(super) fn prepare(config: &Config, root: &Path, kind: Kind) -> Result<LaunchPlan> {
    let mut builder = Builder {
        config,
        root,
        plan: LaunchPlan::new(&config.paths.kovak_exe),
    };
    builder.base()?;
    if kind != Kind::Profile {
        builder.storage()?;
    }
    if kind == Kind::Play {
        builder.game_files()?;
        builder.graphics();
        builder.input();
        builder.arguments();
    }
    Ok(builder.plan)
}

struct Builder<'a> {
    config: &'a Config,
    root: &'a Path,
    plan: LaunchPlan,
}
impl Builder<'_> {
    fn base(&mut self) -> Result<()> {
        let config = self.config;
        let paths = &config.paths;
        let root = self.root;
        let child = &mut self.plan;
        ensure!(
            !config::is_launcher_exe(&paths.kovak_exe),
            "Project Kovak Executable is set to kovak-launcher.exe (the launcher itself). Select kovak.exe in Settings -> Game & Paths."
        );
        if let Some(reason) = crate::cpu::incompatibility(&paths.kovak_exe) {
            anyhow::bail!(reason);
        }
        child.current_dir(root);

        // Clear only the launcher's own `KOVAK_*` keys: user overrides such as
        // `KOVAK_PIPELINE_WORKERS` or `KOVAK_RT_FAST_TRACE` reach the game (#57, #66).
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy().to_ascii_uppercase();
            if is_managed_kovak_env(&name) {
                child.env_remove(key);
            }
        }
        child.env("KOVAK_LOG", "info").env("NO_COLOR", "1");

        Ok(())
    }
    fn arguments(&mut self) {
        let config = self.config;
        let paths = &config.paths;
        let launch = &config.launch;
        let child = &mut self.plan;
        child
            .arg("run")
            .arg(paths.game_dir.join(GAME_EXE))
            .arg("--execute")
            .args(["--console", &launch.console]);
        for (flag, value) in [
            ("--stream-budget", launch.stream_budget),
            ("--card-budget", launch.card_budget),
        ] {
            if let Some(value) = value {
                child.arg(flag).arg(value.to_string());
            }
        }
        child.arg("--");
        if launch.skip_intro {
            child.arg("-skipToIIS");
        }
    }
}
