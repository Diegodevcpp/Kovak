//! Process configuration shared by the command-line and desktop applications.
//! Parsing and planning never modify the running process or start a child.

mod environment;
mod launch;
mod profile;

pub use environment::Environment;
pub use launch::LaunchPlan;
pub use profile::{Profile, ProfileError};
