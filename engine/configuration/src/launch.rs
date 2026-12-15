use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
};

/// A child request can be inspected and tested before any OS process exists.
/// The platform adapter retains ownership of pipe and window configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPlan {
    program: OsString,
    directory: Option<PathBuf>,
    arguments: Vec<OsString>,
    environment: BTreeMap<OsString, Option<OsString>>,
}

impl LaunchPlan {
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self {
            program: program.as_ref().to_owned(),
            directory: None,
            arguments: Vec::new(),
            environment: BTreeMap::new(),
        }
    }

    pub fn program(&self) -> &OsStr {
        &self.program
    }
    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }
    pub fn arguments(&self) -> impl Iterator<Item = &OsStr> {
        self.arguments.iter().map(OsString::as_os_str)
    }
    pub fn environment(&self) -> impl Iterator<Item = (&OsStr, Option<&OsStr>)> {
        self.environment
            .iter()
            .map(|(key, value)| (key.as_os_str(), value.as_deref()))
    }

    pub fn current_dir(&mut self, path: impl AsRef<Path>) -> &mut Self {
        self.directory = Some(path.as_ref().to_owned());
        self
    }
    pub fn arg(&mut self, value: impl AsRef<OsStr>) -> &mut Self {
        self.arguments.push(value.as_ref().to_owned());
        self
    }
    pub fn args<I, S>(&mut self, values: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        for value in values {
            self.arg(value);
        }
        self
    }
    pub fn env(&mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> &mut Self {
        self.environment
            .insert(env_key(key.as_ref()), Some(value.as_ref().to_owned()));
        self
    }
    pub fn env_remove(&mut self, key: impl AsRef<OsStr>) -> &mut Self {
        self.environment.insert(env_key(key.as_ref()), None);
        self
    }

    pub fn apply(&self, command: &mut Command) {
        if let Some(directory) = &self.directory {
            command.current_dir(directory);
        }
        command.args(&self.arguments);
        for (key, value) in &self.environment {
            match value {
                Some(value) => {
                    command.env(key, value);
                }
                None => {
                    command.env_remove(key);
                }
            }
        }
    }
}

fn env_key(key: &OsStr) -> OsString {
    #[cfg(windows)]
    if let Some(key) = key.to_str() {
        return key.to_ascii_uppercase().into();
    }
    key.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_remain_literal_and_each_adapter_receives_an_independent_request() {
        let mut plan = LaunchPlan::new("kovak.exe");
        plan.current_dir("a folder")
            .args(["run", "a game.exe", "--", "$(not-a-shell)"]);
        plan.env_remove("KOVAK_FRAME_RATE")
            .env("KOVAK_FRAME_RATE", "144");
        for _ in 0..2 {
            let mut command = Command::new(plan.program());
            plan.apply(&mut command);
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                plan.arguments().collect::<Vec<_>>()
            );
            assert_eq!(command.get_current_dir(), Some(Path::new("a folder")));
            assert_eq!(
                command.get_envs().collect::<Vec<_>>(),
                vec![(OsStr::new("KOVAK_FRAME_RATE"), Some(OsStr::new("144")))]
            );
        }
    }

    #[test]
    fn an_explicit_removal_does_not_turn_into_an_empty_environment_value() {
        let mut plan = LaunchPlan::new("kovak.exe");
        plan.env("KOVAK_LOG", "debug").env_remove("KOVAK_LOG");
        assert_eq!(
            plan.environment().collect::<Vec<_>>(),
            vec![(OsStr::new("KOVAK_LOG"), None)]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_environment_aliases_do_not_erase_later_overrides() {
        let mut plan = LaunchPlan::new("kovak.exe");
        plan.env_remove("kovak_log").env("KOVAK_LOG", "info");
        let mut command = Command::new(plan.program());
        plan.apply(&mut command);
        assert_eq!(
            command.get_envs().collect::<Vec<_>>(),
            vec![(OsStr::new("KOVAK_LOG"), Some(OsStr::new("info")))]
        );
    }
}
