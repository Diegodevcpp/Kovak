use crate::environment::canonical_key;
use std::{collections::BTreeMap, fmt, fs::File, io::Read, path::Path};

const MAX_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile(BTreeMap<String, String>);

#[derive(Debug)]
pub struct ProfileError {
    line: usize,
    reason: String,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "profile: {}", self.reason)
        } else {
            write!(f, "profile line {}: {}", self.line, self.reason)
        }
    }
}
impl std::error::Error for ProfileError {}

impl Profile {
    pub fn load(path: &Path) -> Result<Self, ProfileError> {
        let read_error = |e: std::io::Error| error(0, e.to_string());
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(read_error)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(error(0, "file exceeds 64 KiB"));
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| error(0, "file must be UTF-8"))?;
        Self::parse(text)
    }

    pub fn parse(text: &str) -> Result<Self, ProfileError> {
        if text.len() as u64 > MAX_BYTES {
            return Err(error(0, "file exceeds 64 KiB"));
        }
        if text.contains('\0') {
            return Err(error(0, "NUL characters are not allowed"));
        }
        let mut values = BTreeMap::new();
        for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let number = index + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line
                .strip_prefix("export ")
                .map(str::trim_start)
                .unwrap_or(line);
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| error(number, "expected NAME=value"))?;
            let key = canonical_key(key.trim()).ok_or_else(|| {
                error(
                    number,
                    "only uppercase KOVAK_* or legacy LARP_* names are supported",
                )
            })?;
            let value = parse_value(value.trim(), number)?;
            if values.insert(key.clone(), value).is_some() {
                return Err(error(number, format!("duplicate option {key}")));
            }
        }
        Ok(Self(values))
    }

    pub fn values(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }
}

fn error(line: usize, reason: impl Into<String>) -> ProfileError {
    ProfileError {
        line,
        reason: reason.into(),
    }
}

fn parse_value(value: &str, line: usize) -> Result<String, ProfileError> {
    let value = if let Some(quote @ ('\'' | '"')) = value.chars().next() {
        let rest = &value[quote.len_utf8()..];
        let end = rest
            .find(quote)
            .ok_or_else(|| error(line, "unterminated quoted value"))?;
        let suffix = rest[end + quote.len_utf8()..].trim_start();
        if !suffix.is_empty() && !suffix.starts_with('#') {
            return Err(error(line, "unexpected text after quoted value"));
        }
        &rest[..end]
    } else {
        let comment = value.char_indices().find_map(|(offset, c)| {
            (c == '#' && (offset == 0 || value[..offset].ends_with(char::is_whitespace)))
                .then_some(offset)
        });
        value[..comment.unwrap_or(value.len())].trim_end()
    };
    if value.contains(['\0', '\r', '\n']) {
        return Err(error(line, "control characters are not allowed"));
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_accept_windows_paths_comments_and_linux_exports_without_running_shell_code() {
        let profile = Profile::parse("\u{feff}# personal profile\r\nexport LARP_FRAME_RATE = 144\r\nKOVAK_DATA_DIR='C:\\Games\\My Data' # keep this path\r\nKOVAK_LOG=debug # comment\nKOVAK_TEST=\"$(do-not-execute) # literal\"\n").unwrap();
        let values: BTreeMap<_, _> = profile.values().collect();
        assert_eq!(values["KOVAK_FRAME_RATE"], "144");
        assert_eq!(values["KOVAK_DATA_DIR"], "C:\\Games\\My Data");
        assert_eq!(values["KOVAK_TEST"], "$(do-not-execute) # literal");
        assert_eq!(values["KOVAK_LOG"], "debug");
    }

    #[test]
    fn malformed_or_ambiguous_profiles_fail_without_partial_results() {
        for text in [
            "PATH=bad",
            "KOVAK_=1",
            "KOVAK_lower=1",
            "KOVAK_FPS",
            "KOVAK_FPS='144",
            "KOVAK_FPS='144' trailing",
            "LARP_FPS=60\nKOVAK_FPS=144",
            "KOVAK_FPS=144\0",
        ] {
            assert!(Profile::parse(text).is_err(), "{text:?}");
        }
        let error = Profile::parse("# comment\nKOVAK_LOG=info\nNOT_ALLOWED=value").unwrap_err();
        assert!(error.to_string().contains("line 3"));
        assert!(!error.to_string().contains("value"));
    }

    #[test]
    fn empty_overrides_and_hashes_inside_values_are_preserved() {
        let profile = Profile::parse("KOVAK_LOG=\nKOVAK_TAG=abc#123").unwrap();
        assert_eq!(
            profile.values().collect::<Vec<_>>(),
            vec![("KOVAK_LOG", ""), ("KOVAK_TAG", "abc#123")]
        );
        assert!(Profile::parse(&" ".repeat(MAX_BYTES as usize + 1)).is_err());
    }
}
