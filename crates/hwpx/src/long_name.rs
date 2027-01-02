//! Tells that Windows refused a path for its length, where its error code does not (#1072).

use std::path::Path;

/// What [`mark`] adds to the message.
pub const TOO_LONG: &str = "the path or a name in it is too long";

/// Says that the path is too long. The error keeps its kind and its text.
pub fn mark(error: std::io::Error) -> std::io::Error {
    std::io::Error::new(error.kind(), format!("{TOO_LONG}: {error}"))
}

/// Marks the error Windows gives for a name past 255 characters: a name with a wrong character
/// (ERROR_INVALID_NAME).
pub fn explain(error: std::io::Error, path: &Path) -> std::io::Error {
    if cfg!(windows) && error.raw_os_error() == Some(123) && has_long_name(path) {
        return mark(error);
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
