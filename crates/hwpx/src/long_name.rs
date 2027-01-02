//! Names a path component that Windows refuses for its length (#1072).

use std::path::Path;

/// What [`explain`] adds to the message. The code of the system alone does not say it.
pub const TOO_LONG: &str = "a name in the path is longer than 255 characters";

/// Windows reports a name past 255 characters as one with a wrong character (ERROR_INVALID_NAME).
/// The error keeps its kind and its text, with [`TOO_LONG`] before them.
pub fn explain(error: std::io::Error, path: &Path) -> std::io::Error {
    if cfg!(windows) && error.raw_os_error() == Some(123) && has_long_name(path) {
        return std::io::Error::new(error.kind(), format!("{TOO_LONG}: {error}"));
    }
    error
}

fn has_long_name(path: &Path) -> bool {
    path.components()
        .any(|name| name.as_os_str().to_string_lossy().encode_utf16().count() > 255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_past_the_limit_is_named_on_windows_only() {
        let of = |code, name: &str| {
            let error = std::io::Error::from_raw_os_error(code);
            explain(error, &Path::new("dir").join(name)).to_string()
        };
        // The limit counts UTF-16 units: two for each of the second name's characters.
        for name in ["n".repeat(256), "😀".repeat(128)] {
            assert_eq!(of(123, &name).contains(TOO_LONG), cfg!(windows), "{name}");
            assert!(has_long_name(&Path::new("dir").join(&name).join("a")));
            assert!(!of(5, &name).contains(TOO_LONG), "{name}");
        }
        assert!(!of(123, &"n".repeat(255)).contains(TOO_LONG));
    }
}
