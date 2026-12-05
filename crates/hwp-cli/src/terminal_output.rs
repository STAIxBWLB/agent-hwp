//! Presentation policy for the shared CLI output standard v1.

use std::io::{IsTerminal as _, Write as _};

use anstream::{AutoStream, ColorChoice};
use anstyle::{AnsiColor, Style};
use clap::ValueEnum;
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::i18n::{Lang, ReportLabel};

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum Color {
    #[default]
    Auto,
    Always,
    Never,
}

impl Color {
    pub fn enabled(self, tty: bool, machine: bool, env: impl Fn(&str) -> Option<String>) -> bool {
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

#[derive(Clone, Copy, PartialEq, Eq)]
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

/// Resolve each stream independently. Machine output overrides all other color settings.
pub struct OutputPolicy {
    ascii: bool,
    lang: Lang,
    columns: Option<usize>,
    stdout: ColorChoice,
    stderr: ColorChoice,
    stderr_tty: bool,
}

impl OutputPolicy {
    pub fn new(color: Color, ascii: bool, machine: bool) -> Self {
        let env = |key: &str| std::env::var(key).ok();
        let stdout_tty = std::io::stdout().is_terminal();
        let stderr_tty = std::io::stderr().is_terminal();
        let choice = |tty| {
            if color.enabled(tty, machine, env) {
                ColorChoice::Always
            } else {
                ColorChoice::Never
            }
        };
        Self {
            ascii: ascii_markers(ascii, env),
            lang: Lang::En,
            columns: env("COLUMNS")
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|&width| width >= 16)
                .or(stdout_tty.then_some(80)),
            stdout: choice(stdout_tty),
            stderr: choice(stderr_tty),
            stderr_tty,
        }
    }

    pub fn with_language(mut self, lang: Lang) -> Self {
        self.lang = lang;
        self
    }

    pub fn language(&self) -> Lang {
        self.lang
    }

    pub fn report_table<const N: usize>(
        &self,
        title: ReportLabel,
        labels: [ReportLabel; N],
        flexible: usize,
        rows: Vec<[String; N]>,
    ) -> std::io::Result<()> {
        let header = Role::Header.style();
        let mut stream = AutoStream::new(std::io::stdout().lock(), self.stdout);
        let title = title.text(self.lang);
        writeln!(stream, "{header}{title}{header:#}")?;
        if rows.is_empty() {
            let marker = Marker::Absent.text(self.ascii);
            return writeln!(
                stream,
                "  {marker:2} {}",
                ReportLabel::Empty.text(self.lang)
            );
        }
        let section = Role::Section.style();
        let marker = Marker::Section.text(self.ascii);
        let label = ReportLabel::Results.text(self.lang);
        writeln!(
            stream,
            "\n{section}{marker} {label} ({}){section:#}",
            rows.len()
        )?;

        let headings = labels.map(|label| label.text(self.lang));
        let mut widths = headings.map(|heading| heading.width());
        let rows: Vec<_> = rows
            .into_iter()
            .map(|row| row.map(|cell| printable(&cell)))
            .collect();
        for row in &rows {
            for (column, text) in row.iter().enumerate() {
                widths[column] = widths[column].max(text.width().min(32));
            }
        }
        for (column, width) in widths.iter_mut().enumerate() {
            if column != flexible
                && rows
                    .iter()
                    .all(|row| row[column].is_empty() || row[column] == "-")
            {
                *width = 0;
            }
        }
        let visible = widths.iter().filter(|&&width| width > 0).count();
        let desired = rows
            .iter()
            .map(|row| row[flexible].width())
            .max()
            .unwrap_or(0)
            .max(headings[flexible].width());
        let budget = self.columns.map_or(usize::MAX, |columns| {
            columns.saturating_sub(2 * (visible - 1))
        });
        while widths.iter().sum::<usize>() > budget {
            let Some(column) = (0..N).filter(|&c| widths[c] > 1).max_by_key(|&c| widths[c]) else {
                break;
            };
            widths[column] -= 1;
        }
        let fixed = (0..N)
            .filter(|&column| column != flexible)
            .map(|column| widths[column])
            .sum();
        widths[flexible] = budget.saturating_sub(fixed).min(desired).max(1);
        table_line(&mut stream, headings, &widths, Role::Key.style())?;
        for row in rows {
            let value = row[flexible].as_str();
            let mut parts = chunks(value, widths[flexible]);
            let mut cells = row
                .each_ref()
                .map(|text| if text.is_empty() { "-" } else { text.as_str() });
            cells[flexible] = parts.next().unwrap_or("-");
            table_line(&mut stream, cells, &widths, Role::Value.style())?;
            for part in parts {
                let mut cells = [""; N];
                cells[flexible] = part;
                table_line(&mut stream, cells, &widths, Role::Value.style())?;
            }
        }
        Ok(())
    }

    pub fn report_row(
        &self,
        role: Role,
        label: &str,
        value: std::fmt::Arguments<'_>,
    ) -> std::io::Result<()> {
        let style = role.style();
        let mut stream = AutoStream::new(std::io::stdout().lock(), self.stdout);
        let value = printable(&value.to_string());
        let value = self.columns.map_or_else(
            || value.as_str().into(),
            |columns| shorten(&value, columns.saturating_sub(label.width())),
        );
        writeln!(stream, "{style}{label}{style:#}{value}")
    }

    pub fn report_facts(
        &self,
        title: ReportLabel,
        facts: &[(ReportLabel, String)],
    ) -> std::io::Result<()> {
        self.report_row(Role::Header, title.text(self.lang), format_args!(""))?;
        self.fact_lines(facts)
    }

    pub fn group_facts(
        &self,
        title: ReportLabel,
        facts: &[(ReportLabel, String)],
    ) -> std::io::Result<()> {
        self.report_row(Role::Value, "", format_args!(""))?;
        let marker = self.marker(Marker::Section);
        self.report_row(
            Role::Section,
            &format!("{marker} {}", title.text(self.lang)),
            format_args!(""),
        )?;
        self.fact_lines(facts)
    }

    pub fn marker(&self, marker: Marker) -> &'static str {
        marker.text(self.ascii)
    }

    pub fn check_report(
        &self,
        title: ReportLabel,
        facts: &[(ReportLabel, String)],
        findings: &[(Marker, String)],
    ) -> std::io::Result<()> {
        self.report_facts(title, facts)?;
        if findings.is_empty() {
            self.confirmation(ReportLabel::Clean.text(self.lang))?;
        } else {
            self.section(ReportLabel::Findings, findings.len())?;
            for (marker, finding) in findings {
                let (glyph, ascii, role) = marker.parts();
                let symbol = if self.ascii { ascii } else { glyph };
                let label = if *marker == Marker::Fail {
                    ReportLabel::Error
                } else {
                    ReportLabel::Warning
                };
                let label = label.text(self.lang);
                let prefix = format!("  {symbol:2} {label}: ");
                let mut stream = AutoStream::new(std::io::stdout().lock(), self.stdout);
                let style = role.style();
                let value = printable(finding);
                let width = self.columns.map_or(usize::MAX, |columns| {
                    columns.saturating_sub(prefix.width()).max(1)
                });
                let mut lines = chunks(&value, width);
                writeln!(
                    stream,
                    "{style}{prefix}{style:#}{}",
                    lines.next().unwrap_or_default()
                )?;
                for line in lines {
                    writeln!(stream, "{:indent$}{line}", "", indent = prefix.width())?;
                }
            }
        }
        let errors = findings
            .iter()
            .filter(|(marker, _)| *marker == Marker::Fail)
            .count();
        let warnings = findings.len() - errors;
        let summary = match self.lang {
            Lang::En => format!("{errors} errors, {warnings} warnings"),
            Lang::Ko => format!("오류 {errors}건, 경고 {warnings}건"),
        };
        let label = ReportLabel::Summary.text(self.lang);
        self.report_row(Role::Key, &format!("{label}:"), format_args!(" {summary}"))
    }

    pub fn confirmation(&self, message: &str) -> std::io::Result<()> {
        self.report_row(
            Role::Success,
            self.marker(Marker::Ok),
            format_args!(" {message}"),
        )
    }

    pub fn operation_status(&self, marker: Marker, detail: &str) {
        let mut stream = AutoStream::new(std::io::stderr().lock(), self.stderr);
        let (_, _, role) = marker.parts();
        let style = role.style();
        let symbol = self.marker(marker);
        let detail = diagnostic_reason(detail);
        let _ = writeln!(stream, "  {style}{symbol:2}{style:#} {detail}");
    }

    pub fn warning(&self, label: ReportLabel, detail: &str) {
        let mut stream = AutoStream::new(std::io::stderr().lock(), self.stderr);
        let style = Role::Warning.style();
        if self.stderr_tty {
            let marker = self.marker(Marker::Warn);
            let _ = write!(stream, "{style}{marker}{style:#} ");
        }
        let level = ReportLabel::Warning.text(self.lang);
        let label = label.text(self.lang);
        let detail = diagnostic_reason(detail);
        let _ = writeln!(stream, "{style}ahwp: {level}: {label}:{style:#} {detail}");
    }

    pub fn diagnostic(&self, label: ReportLabel, detail: &str) {
        let mut stream = AutoStream::new(std::io::stderr().lock(), self.stderr);
        let style = Role::Hint.style();
        let _ = writeln!(
            stream,
            "{style}ahwp: {}:{style:#} {}",
            label.text(self.lang),
            diagnostic_reason(detail)
        );
    }

    /// Writes the report's document-text lines without truncating them.
    pub fn diff_line(&self, text: &str) -> std::io::Result<()> {
        let mut stream = AutoStream::new(std::io::stdout().lock(), self.stdout);
        let mut prefix = "";
        for line in text.split('\n') {
            let line = printable(line);
            if let Some(width) = self.columns {
                let mut remaining = line.as_str();
                if remaining.is_empty() {
                    writeln!(stream)?;
                }
                while !remaining.is_empty() {
                    let part = chunks(remaining, width - prefix.len())
                        .next()
                        .expect("nonempty line");
                    writeln!(stream, "{prefix}{part}")?;
                    remaining = &remaining[part.len()..];
                    prefix = "  ";
                }
            } else {
                writeln!(stream, "{prefix}{line}")?;
            }
            prefix = "  ";
        }
        Ok(())
    }

    fn fact_lines(&self, facts: &[(ReportLabel, String)]) -> std::io::Result<()> {
        let key_width = facts
            .iter()
            .map(|(label, _)| label.text(self.lang).width())
            .max()
            .unwrap_or(0);
        for (label, value) in facts {
            let label = label.text(self.lang);
            let padding = key_width - label.width() + 1;
            self.report_row(
                Role::Key,
                &format!("{label}:"),
                format_args!("{:padding$}{value}", ""),
            )?;
        }
        Ok(())
    }

    pub fn section(&self, label: ReportLabel, count: usize) -> std::io::Result<()> {
        self.report_row(Role::Value, "", format_args!(""))?;
        let marker = Marker::Section.text(self.ascii);
        let label = label.text(self.lang);
        self.report_row(
            Role::Section,
            &format!("{marker} {label}"),
            format_args!(" ({count})"),
        )
    }

    pub fn report_entry(&self, name: &str, bytes: u64) -> std::io::Result<()> {
        let name = printable(name);
        let Some(columns) = self.columns else {
            return self.report_row(Role::Value, "", format_args!("  {name:<40} {bytes:>10} B"));
        };
        let size = format!("{bytes} B");
        let cap = columns.saturating_sub(4 + size.width()).min(32);
        let name = shorten(&name, cap);
        let pad = cap.saturating_sub(name.width());
        self.report_row(Role::Value, "", format_args!("  {name}{:pad$}  {size}", ""))
    }

    pub fn print_clap(
        &self,
        error: &clap::Error,
        target: &mut clap::Command,
        lang: crate::i18n::Lang,
    ) {
        let rendered = error.render();
        if !error.use_stderr() {
            let mut stream = AutoStream::new(std::io::stdout().lock(), self.stdout);
            let text = rendered.ansi().to_string();
            let text = if lang == crate::i18n::Lang::Ko {
                text.replace(
                    "Print help (see more with '--help')",
                    "간단한 도움말 보기 (--help로 자세히 보기)",
                )
                .replace(
                    "Print help (see a summary with '-h')",
                    "자세한 도움말 보기 (-h로 요약 보기)",
                )
                .replace(
                    "Print this message or the help of the given subcommand(s)",
                    "현재 명령이나 하위 명령의 도움말 보기",
                )
                .replace(
                    "Print help for the subcommand(s)",
                    "하위 명령의 도움말 보기",
                )
                .replace("Print help", "도움말 보기")
                .replace("Print version", "버전 보기")
                .replace("Possible values:", "가능한 값:")
                .replace("Usage:", "사용법:")
                .replace("Arguments:", "인자:")
                .replace("[COMMAND]", "[command]")
                .replace("<COMMAND>", "<command>")
            } else {
                text
            };
            let _ = write!(stream, "{text}");
            return;
        }

        let mut stream = AutoStream::new(std::io::stderr().lock(), self.stderr);
        let rendered = rendered.ansi().to_string();
        let message = rendered
            .rsplit_once("\n\nFor more information, try ")
            .map_or(rendered.as_str(), |(message, _)| message);
        let message = message.trim_end();
        let has_usage = anstream::adapter::strip_str(message)
            .to_string()
            .lines()
            .any(|line| line.starts_with("Usage:"));
        let mut message = message.to_owned();
        if !has_usage {
            message.push_str(&format!("\n\n{}", target.render_usage().ansi()));
        }
        if lang == crate::i18n::Lang::Ko {
            message = message.replacen("error:", "오류:", 1);
            let mut offset = 0;
            for line in message.split_inclusive('\n') {
                if anstream::adapter::strip_str(line)
                    .to_string()
                    .starts_with("Usage:")
                    && let Some(start) = line.find("Usage:")
                {
                    let start = offset + start;
                    message.replace_range(start..start + "Usage:".len(), "사용법:");
                    break;
                }
                offset += line.len();
            }
        }
        let _ = writeln!(stream, "{message}");
        let name = target.get_bin_name().unwrap_or("ahwp");
        let suffix = name.strip_prefix("ahwp").unwrap_or_default();
        let accent = Role::Accent.style();
        match lang {
            crate::i18n::Lang::En => {
                let _ = writeln!(
                    stream,
                    "\nRun '{accent}ahwp help{suffix}{accent:#}' for details."
                );
            }
            crate::i18n::Lang::Ko => {
                let _ = writeln!(
                    stream,
                    "\n자세한 내용은 '{accent}ahwp help{suffix}{accent:#}'를 실행하세요."
                );
            }
        }
    }

    pub fn error(&self, what: &str, why: &str, next: Option<&str>) {
        let mut stream = AutoStream::new(std::io::stderr().lock(), self.stderr);
        let style = Role::Error.style();
        if self.stderr_tty {
            let marker = Marker::Fail.text(self.ascii);
            let _ = write!(stream, "{style}{marker}{style:#} ");
        }
        let what = printable(what);
        let why = diagnostic_reason(why);
        let _ = writeln!(stream, "{style}ahwp: {what}:{style:#} {why}");
        if let Some(next) = next {
            let accent = Role::Accent.style();
            let marker = Marker::Next.text(self.ascii);
            let _ = writeln!(stream, "  {accent}{marker} {next}{accent:#}");
        }
    }
}

fn table_line<const N: usize>(
    output: &mut impl std::io::Write,
    cells: [&str; N],
    widths: &[usize; N],
    style: Style,
) -> std::io::Result<()> {
    let last = (0..N)
        .rfind(|&column| widths[column] > 0 && !cells[column].is_empty())
        .unwrap_or(0);
    for (column, cell) in cells.into_iter().enumerate().take(last + 1) {
        if widths[column] == 0 {
            continue;
        }
        let cell = shorten(cell, widths[column]);
        write!(output, "{style}{cell}{style:#}")?;
        if column != last {
            let padding = widths[column].saturating_sub(cell.width()) + 2;
            write!(output, "{:padding$}", "")?;
        }
    }
    writeln!(output)
}

fn chunks(mut text: &str, width: usize) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let mut used = 0;
        let mut cut = text.len();
        for (offset, ch) in text.char_indices() {
            let next = used + ch.width().unwrap_or(0);
            if offset > 0 && next > width {
                cut = offset;
                break;
            }
            used = next;
        }
        let (part, rest) = text.split_at(cut);
        text = rest;
        Some(part)
    })
}

fn diagnostic_reason(text: &str) -> String {
    let mut report = String::new();
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            report.push_str("\n  ");
        }
        report.extend(line.chars().filter(|ch| !ch.is_control()));
    }
    report
}

fn printable(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { '?' } else { ch })
        .collect()
}

fn shorten(text: &str, width: usize) -> std::borrow::Cow<'_, str> {
    if text.width() <= width {
        return text.into();
    }
    let ellipsis = &"..."[..width.min(3)];
    let mut remaining = width - ellipsis.len();
    let end = text
        .char_indices()
        .find_map(|(at, ch)| {
            let width = ch.width().unwrap_or(0);
            if width > remaining {
                Some(at)
            } else {
                remaining -= width;
                None
            }
        })
        .unwrap_or(text.len());
    format!("{}{ellipsis}", &text[..end]).into()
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

#[cfg(test)]
mod tests {
    use super::{Color, Marker, Role, ascii_markers};
    use clap::ValueEnum as _;
    use serde_json::Value;

    const FIXTURE_ROOT: &str = include_str!("../../../fixtures/cli-output-v1/tokens/v1.json");

    #[test]
    fn multiline_diagnostics_indent_lines_and_remove_other_controls() {
        let control = char::from(27);
        let text = format!("original cause\r\nnext{control} detail\nthird line\n");
        assert_eq!(
            super::diagnostic_reason(&text),
            "original cause\n  next detail\n  third line"
        );
    }

    #[test]
    fn color_precedence_matches_shared_cases() {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../fixtures/cli-output-v1/fixtures/v1/color.json"
        ))
        .unwrap();
        for case in cases {
            let flag = case["flag"].as_str().unwrap_or("auto");
            let choice = Color::from_str(flag, false);
            let Some(expected) = case["expected"].as_bool() else {
                assert!(choice.is_err(), "{}", case["id"]);
                continue;
            };
            let env = &case["env"];
            let value = |key: &str| env[key].as_str().map(str::to_owned);
            let tty = env["isTTY"].as_bool().unwrap();
            let color = choice.unwrap();
            assert_eq!(color.enabled(tty, false, value), expected, "{}", case["id"]);
            assert!(!color.enabled(tty, true, value), "{}", case["id"]);
        }
    }

    #[test]
    fn roles_and_markers_match_shared_tokens() {
        let tokens: Value = serde_json::from_str(FIXTURE_ROOT).unwrap();
        for (name, role) in [
            ("header", Role::Header),
            ("section", Role::Section),
            ("key", Role::Key),
            ("value", Role::Value),
            ("success", Role::Success),
            ("warning", Role::Warning),
            ("error", Role::Error),
            ("hint", Role::Hint),
            ("accent", Role::Accent),
        ] {
            let style = role.style();
            let expected = tokens["roles"][name].as_str().unwrap();
            let rendered = style.render().to_string();
            if expected.is_empty() {
                assert!(rendered.is_empty(), "{name}");
            } else {
                let codes = rendered
                    .split('m')
                    .filter_map(|fragment| fragment.strip_prefix(char::from(27)))
                    .filter_map(|fragment| fragment.strip_prefix('['))
                    .collect::<Vec<_>>()
                    .join(";");
                assert_eq!(codes, expected, "{name}");
            }
        }
        for (name, marker) in [
            ("ok", Marker::Ok),
            ("fail", Marker::Fail),
            ("warn", Marker::Warn),
            ("absent", Marker::Absent),
            ("unknown", Marker::Unknown),
            ("pending", Marker::Pending),
            ("active", Marker::Active),
            ("next", Marker::Next),
        ] {
            assert_eq!(marker.text(false), tokens["markers"][name]["glyph"]);
            assert_eq!(marker.text(true), tokens["markers"][name]["ascii"]);
        }
        assert!(ascii_markers(false, |key| (key == "LANG").then(|| "C".to_owned())));
        assert_eq!(Marker::Next.text(true), "->");
    }
}
