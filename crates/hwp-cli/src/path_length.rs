//! Recognizes a failure whose cause is a path that is too long for the file system (#1072).

/// Whether the system refused a path for its length. On Windows a name that is too long counts only
/// after [`hwpx::long_name::explain`], which needs the path.
pub fn is_length_error(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(CODE) || error.to_string().contains(hwpx::long_name::TOO_LONG)
}

/// Whether the failure comes from such a refusal. Many steps keep only the text of a failure, and
/// the text of a system error ends with its code.
pub fn caused(error: &anyhow::Error) -> bool {
    let code = format!("(os error {CODE})");
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(is_length_error)
            || [&code, hwpx::long_name::TOO_LONG]
                .iter()
                .any(|text| cause.to_string().contains(text))
    })
}

/// The advice for a message that `runtime::report_failure` does not follow with its own, or nothing.
pub fn advice(error: &anyhow::Error) -> &'static str {
    if caused(error) {
        ". 경로가 너무 깁니다. 더 짧은 파일 이름이나 디렉터리를 쓰세요"
    } else {
        ""
    }
}

#[cfg(unix)]
const CODE: i32 = libc::ENAMETOOLONG;
// ERROR_FILENAME_EXCED_RANGE. The error kind also stands for a name with a wrong character.
#[cfg(not(unix))]
const CODE: i32 = 206;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_error_is_recognized_in_every_form() {
        let of = |code| std::io::Error::from_raw_os_error(code);
        for (code, want) in [(CODE, true), (2, false), (CODE * 10 + 1, false)] {
            let failures = [
                anyhow::Error::new(of(code)),
                anyhow::Error::new(of(code)).context("a step"),
                anyhow::anyhow!("a step failed: {}", of(code)),
                anyhow::anyhow!("a step failed: {}", of(code)).context("another"),
            ];
            for error in failures {
                assert_eq!(caused(&error), want, "{error:#}");
                assert_eq!(!advice(&error).is_empty(), want, "{error:#}");
            }
        }
    }
}
