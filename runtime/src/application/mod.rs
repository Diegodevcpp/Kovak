//! Command use cases. Parsing and process initialization belong to the entry point.
use crate::{census, cli::Command, inspect, mods, run, shader, translate};
use anyhow::Result;

pub(crate) fn run(command: Command) -> Result<()> {
    match command {
        Command::Benchmark { command } => crate::commands::benchmark::run(command),
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::Census {
            paths,
            strict,
            missing,
        } => census::run(paths, strict, missing),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Translate {
            paths,
            validate,
            pipelines,
            list,
            jobs,
        } => {
            // `KOVAK_VIEW_LIMIT=<null slot>`: translate as on a host whose view heap is capped
            // there, with the end of the title's slots that follows from it.
            if let Some(n) = std::env::var("KOVAK_VIEW_LIMIT")
                .ok()
                .and_then(|v| v.parse().ok())
            {
                kovak_hle::translate_as_host(n);
            }
            if pipelines {
                kovak_loader::report_unhandled_crashes();
            }
            translate::run(paths, validate, pipelines, list, jobs)
        }
        Command::PrepareShaders {
            paths,
            pipelines,
            prepare_mode,
            jobs,
        } => {
            use translate::PrepareMode;
            // Include the faulting module in the launcher's current-run diagnostics.
            kovak_loader::report_unhandled_crashes();
            let mode = prepare_mode.unwrap_or(if pipelines {
                PrepareMode::Full
            } else {
                PrepareMode::Fast
            });
            translate::prepare_shaders(paths, mode, jobs)
        }
        Command::Run {
            exe,
            unimplemented,
            strict,
            execute,
            console,
            stream_budget,
            card_budget,
            title_args,
            frame_capture,
            capture_seconds,
        } => {
            let _capture = if execute {
                Some(kovak_gpu::performance::CaptureGuard::start_from_environment(
                    frame_capture.as_deref(), capture_seconds, env!("KOVAK_BUILD_ID")
                ).map_err(anyhow::Error::msg)?)
            } else {
                anyhow::ensure!(frame_capture.is_none() && capture_seconds.is_none(), "frame capture requires --execute");
                None
            };
            // Mods load before the title is mapped and started, as upstream project's do.
            if execute {
                mods::start_ultrawide(exe.parent());
                mods::load_mods();
            }
            run::run(
                &exe,
                unimplemented,
                strict,
                execute,
                console,
                stream_budget,
                card_budget,
                &title_args,
            )
        }
        Command::Config => crate::commands::configuration::show(),
        Command::Nvprofile => std::process::exit(kovak_hle::nvprofile::command()),
    }
}
