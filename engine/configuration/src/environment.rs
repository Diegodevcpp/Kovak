use std::{collections::BTreeMap, ffi::OsString};

use crate::Profile;

/// Resolved runtime overrides. Process values win over profile values; an
/// explicit KOVAK spelling wins over its legacy LARP spelling in the same layer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Environment(BTreeMap<String, OsString>);

impl Environment {
    pub fn resolve(
        profile: &Profile,
        process: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Self {
        let inherited: Vec<_> = process.into_iter().collect();
        let mut values = profile
            .values()
            .map(|(key, value)| (key.to_owned(), value.into()))
            .collect::<BTreeMap<_, _>>();
        for canonical in [false, true] {
            for (key, value) in &inherited {
                let Some(key) = key.to_str() else { continue };
                #[cfg(windows)]
                let normalized = key.to_ascii_uppercase();
                #[cfg(windows)]
                let key = normalized.as_str();
                let matches_layer = if canonical {
                    key.starts_with("KOVAK_")
                } else {
                    key.starts_with("LARP_")
                };
                if matches_layer && let Some(key) = canonical_key(key) {
                    values.insert(key, value.clone());
                }
            }
        }
        Self(values)
    }

    pub fn get(&self, key: &str) -> Option<&std::ffi::OsStr> {
        self.0.get(key).map(OsString::as_os_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &std::ffi::OsStr)> {
        self.0
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_os_str()))
    }
}

pub(crate) fn canonical_key(key: &str) -> Option<String> {
    let suffix = key
        .strip_prefix("KOVAK_")
        .or_else(|| key.strip_prefix("LARP_"))?;
    (!suffix.is_empty()
        && suffix
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
    .then(|| format!("KOVAK_{suffix}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ambient(values: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        values
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn explicit_environment_wins_without_rewriting_system_variables() {
        let profile = Profile::parse("KOVAK_FRAME_RATE=60\nKOVAK_RESOLUTION=3840x2160").unwrap();
        let env = Environment::resolve(
            &profile,
            ambient(&[("KOVAK_FRAME_RATE", "144"), ("PATH", "unchanged")]),
        );
        assert_eq!(
            env.get("KOVAK_FRAME_RATE"),
            Some(std::ffi::OsStr::new("144"))
        );
        assert_eq!(
            env.get("KOVAK_RESOLUTION"),
            Some(std::ffi::OsStr::new("3840x2160"))
        );
        assert_eq!(env.get("PATH"), None);
    }

    #[test]
    fn legacy_launchers_work_and_canonical_values_have_priority_in_either_order() {
        let profile = Profile::parse("KOVAK_FRAME_RATE=60").unwrap();
        for values in [
            vec![("LARP_FRAME_RATE", "120"), ("KOVAK_FRAME_RATE", "144")],
            vec![("KOVAK_FRAME_RATE", "144"), ("LARP_FRAME_RATE", "120")],
        ] {
            let env = Environment::resolve(&profile, ambient(&values));
            assert_eq!(
                env.get("KOVAK_FRAME_RATE"),
                Some(std::ffi::OsStr::new("144"))
            );
        }
        let env = Environment::resolve(&profile, ambient(&[("LARP_FRAME_RATE", "120")]));
        assert_eq!(
            env.get("KOVAK_FRAME_RATE"),
            Some(std::ffi::OsStr::new("120"))
        );
    }

    #[test]
    fn an_explicit_empty_value_is_not_replaced_by_a_profile() {
        let env = Environment::resolve(
            &Profile::parse("KOVAK_LOG=debug").unwrap(),
            ambient(&[("KOVAK_LOG", "")]),
        );
        assert_eq!(env.get("KOVAK_LOG"), Some(std::ffi::OsStr::new("")));
    }

    #[cfg(windows)]
    #[test]
    fn process_values_keep_windows_case_insensitive_semantics() {
        let env = Environment::resolve(
            &Profile::parse("KOVAK_LOG=info").unwrap(),
            ambient(&[("kovak_log", "debug")]),
        );
        assert_eq!(env.get("KOVAK_LOG"), Some(std::ffi::OsStr::new("debug")));
    }
}
