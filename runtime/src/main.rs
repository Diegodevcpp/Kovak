//! Project Kovak's command-line composition root.
//! Runtime behavior lives in application use cases and engine libraries.
mod agility;
mod application;
mod cli;
mod commands;
mod copyback;
mod heap_events;
mod hooks;
mod mods;
mod patches;
mod pieces;
mod run;
mod shader;
mod startup;
mod subrender;
mod translate;

use anyhow::Result;
use clap::Parser;
pub(crate) use cli::{Cli, Console, Unimplemented};
pub(crate) use commands::{census, configuration::default_paths, inspect};
pub(crate) use patches::{first_person as first_person_fov, streaming as mips, weather};

fn main() -> Result<()> {
    let cli = Cli::parse();
    startup::initialize(cli.profile.as_deref())?;
    application::run(cli.command)
}
