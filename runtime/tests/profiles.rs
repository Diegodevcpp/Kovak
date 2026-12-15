use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "kovak-profile-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn runtime() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kovak"));
    for prefix in ["KOVAK", "LARP"] {
        for key in ["GAME_DIR", "CACHE_DIR", "DATA_DIR", "PROFILE"] {
            command.env_remove(format!("{prefix}_{key}"));
        }
    }
    command
}

#[test]
fn custom_launchers_can_select_a_profile_and_override_it_in_the_child_environment() {
    let dir = Scratch::new();
    let profile = dir.0.join("4k.env");
    let cache = dir.0.join("cache");
    let data = dir.0.join("my saves");
    fs::write(
        &profile,
        format!(
            "KOVAK_CACHE_DIR='{}'\nKOVAK_DATA_DIR=from-profile\n",
            cache.display()
        ),
    )
    .unwrap();
    let output = runtime()
        .args(["--profile"])
        .arg(&profile)
        .arg("config")
        .env("KOVAK_DATA_DIR", &data)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(&cache.display().to_string()), "{text}");
    assert!(text.contains(&data.display().to_string()), "{text}");
    assert!(!text.contains("from-profile"), "{text}");
}

#[test]
fn legacy_environment_names_still_reach_the_renamed_runtime() {
    let dir = Scratch::new();
    let data = dir.0.join("legacy saves");
    let output = runtime()
        .arg("config")
        .env("LARP_DATA_DIR", &data)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains(&data.display().to_string())
    );
}

#[test]
fn a_bad_explicit_profile_exits_before_the_runtime_uses_any_partial_settings() {
    let dir = Scratch::new();
    let profile = dir.0.join("invalid.env");
    fs::write(&profile, "KOVAK_LOG=info\nPATH=must-not-be-applied\n").unwrap();
    let output = runtime()
        .arg("config")
        .arg("--profile")
        .arg(&profile)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("profile line 2"), "{error}");
    assert!(!error.contains("must-not-be-applied"), "{error}");
    assert!(
        !String::from_utf8(output.stdout)
            .unwrap()
            .contains("data_dir")
    );
}

#[test]
fn a_profile_beside_the_executable_is_found_from_an_unrelated_working_directory() {
    let dir = Scratch::new();
    let executable = dir.0.join("kovak.exe");
    fs::copy(env!("CARGO_BIN_EXE_kovak"), &executable).unwrap();
    let data = dir.0.join("saved data");
    fs::write(
        dir.0.join("kovak.env"),
        format!("KOVAK_DATA_DIR=\"{}\"\n", data.display()),
    )
    .unwrap();
    let elsewhere = dir.0.join("launcher working directory");
    fs::create_dir(&elsewhere).unwrap();
    let mut command = runtime();
    // Reuse the same explicit environment removals for the copied executable.
    let removals = command
        .get_envs()
        .map(|(key, _)| key.to_owned())
        .collect::<Vec<_>>();
    command = Command::new(executable);
    for key in removals {
        command.env_remove(key);
    }
    let output = command
        .arg("config")
        .current_dir(elsewhere)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains(&data.display().to_string())
    );
}
