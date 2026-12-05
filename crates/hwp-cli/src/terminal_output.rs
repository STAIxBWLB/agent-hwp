//! Presentation policy for the shared CLI output standard v1.

use anstyle::{AnsiColor, Style};
use clap::ValueEnum;

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum Color {
    #[default]
    Auto,
    Always,
    Never,
}

impl Color {
    pub fn enabled(
        self,
        tty: bool,
        machine: bool,
        env: impl Fn(&str) -> Option<String>,
    ) -> bool {
        if machine {
            return false;
        }
        match self {
            Self::Always => return true,
            Self::Never => return false,
            Self::Auto => {}
        }
        if env("NO_COLOR").is_some_and(|value| !value.is_empty()) {
            return false;
        }
        let force = env("FORCE_COLOR");
        if [force.as_deref(), env("CLICOLOR_FORCE").as_deref()]
            .into_iter()
            .flatten()
            .any(|value| !value.is_empty() && value != "0")
        {
            return true;
        }
        if force.as_deref() == Some("0") || env("CLICOLOR").as_deref() == Some("0") {
            return false;
        }
        tty && env("TERM").as_deref() != Some("dumb")
    }
}

pub fn ascii_markers(explicit: bool, env: impl Fn(&str) -> Option<String>) -> bool {
    explicit
        || ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .filter_map(env)
            .find(|value| !value.is_empty())
            .is_some_and(|value| {
                let locale = value.to_ascii_lowercase();
                !locale.contains("utf-8") && !locale.contains("utf8")
            })
}

#[derive(Clone, Copy)]
pub enum Role {
    Header,
    Section,
    Key,
    Value,
    Success,
    Warning,
    Error,
    Hint,
    Accent,
}

impl Role {
    pub const fn style(self) -> Style {
        match self {
            Self::Header => AnsiColor::Blue.on_default().bold(),
            Self::Section => AnsiColor::Magenta.on_default().bold(),
            Self::Key => AnsiColor::Blue.on_default(),
            Self::Value => Style::new(),
            Self::Success => AnsiColor::Green.on_default().bold(),
            Self::Warning => AnsiColor::Yellow.on_default().bold(),
            Self::Error => AnsiColor::Red.on_default().bold(),
            Self::Hint => AnsiColor::BrightBlack.on_default(),
            Self::Accent => AnsiColor::Cyan.on_default(),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Marker {
    Ok,
    Fail,
    Warn,
    Absent,
    Unknown,
    Pending,
    Active,
    Next,
    Section,
}

impl Marker {
    pub const fn parts(self) -> (&'static str, &'static str, Role) {
        match self {
            Self::Ok => ("✓", "ok", Role::Success),
            Self::Fail => ("✗", "x", Role::Error),
            Self::Warn => ("⚠", "!", Role::Warning),
            Self::Absent => ("-", "-", Role::Hint),
            Self::Unknown => ("?", "?", Role::Hint),
            Self::Pending => ("~", "~", Role::Hint),
            Self::Active => ("*", "*", Role::Success),
            Self::Next => ("→", "->", Role::Accent),
            Self::Section => ("▸", ">", Role::Section),
        }
    }

    pub const fn text(self, ascii: bool) -> &'static str {
        let (glyph, fallback, _) = self.parts();
        if ascii { fallback } else { glyph }
    }
}

pub const fn clap_styles() -> clap::builder::Styles {
    clap::builder::Styles::styled()
        .header(Role::Header.style())
        .usage(Role::Section.style())
        .literal(Role::Key.style())
        .placeholder(Role::Accent.style())
        .error(Role::Error.style())
        .valid(Role::Success.style())
        .invalid(Role::Warning.style())
}
