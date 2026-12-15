use super::Reply;
#[cfg(test)]
use anyhow::Result;
use std::sync::Mutex;

pub(crate) fn settings_write(io: &Mutex<bool>) -> Reply<std::sync::MutexGuard<'_, bool>> {
    let frozen = io.lock().unwrap();
    if *frozen {
        return Err("An update is in progress".into());
    }
    Ok(frozen)
}
#[cfg(test)]
pub(crate) fn freeze_for_update<T>(
    io: &Mutex<bool>,
    update: impl FnOnce() -> Result<T>,
) -> Result<T> {
    *io.lock().unwrap() = true;
    let result = update();
    // On success the replacement process owns settings from now on.
    if result.is_err() {
        *io.lock().unwrap() = false;
    }
    result
}
#[test]
pub(crate) fn updater_drains_saves_rejects_late_writes_and_reopens_only_on_failure() {
    let io = Mutex::new(false);
    let writer = settings_write(&io).unwrap();
    std::thread::scope(|scope| {
        let child = scope.spawn(|| {
            freeze_for_update(&io, || -> Result<()> {
                assert!(settings_write(&io).is_err());
                anyhow::bail!("simulated update failure")
            })
        });
        assert!(!child.is_finished());
        drop(writer);
        assert!(child.join().unwrap().is_err());
    });
    assert!(settings_write(&io).is_ok());
    freeze_for_update(&io, || Ok(())).unwrap();
    assert!(settings_write(&io).is_err());
}
