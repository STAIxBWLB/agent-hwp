//! A small, dependency-free converter from the supported LaTeX math subset to Hancom script.

use std::fmt;

const MAX_MATH_NESTING: usize = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MathMode {
    Latex,
    #[default]
    HwpScript,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathConversion {
    pub source_latex: String,
    pub hwp_script: String,
    pub source_line: usize,
    pub inline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathToken {
    Text(String),
    Command(String),
    Group(Vec<MathToken>),
    Fraction {
        numerator: Vec<MathToken>,
        denominator: Vec<MathToken>,
    },
    Root {
        index: Option<Vec<MathToken>>,
        radicand: Vec<MathToken>,
    },
    Script {
        marker: char,
        value: Vec<MathToken>,
    },
    Accent {
        command: String,
        value: Vec<MathToken>,
    },
    Style {
        command: String,
        value: Vec<MathToken>,
    },
    TextStyle {
        command: String,
        value: String,
    },
    Literal(String),
    Delimiter {
        command: String,
        value: String,
    },
    Matrix {
        command: String,
        rows: Vec<Vec<Vec<MathToken>>>,
    },
    Cases(Vec<Vec<Vec<MathToken>>>),
    Aligned(Vec<Vec<Vec<MathToken>>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathLatexError {
    pub command: String,
    pub source_line: usize,
    kind: MathLatexErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MathLatexErrorKind {
    Unsupported,
    Syntax(String),
}

impl fmt::Display for MathLatexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            MathLatexErrorKind::Unsupported => write!(
                f,
                "unsupported LaTeX command {} at source line {}",
                self.command, self.source_line
            ),
            MathLatexErrorKind::Syntax(reason) => write!(
                f,
                "invalid LaTeX math after {} at source line {}: {reason}",
                self.command, self.source_line
            ),
        }
    }
}

impl std::error::Error for MathLatexError {}

/// Parse the issue's v1 LaTeX subset. `source_line` is the 1-based line of the math event;
/// errors inside a multi-line display advance from that line.
pub fn parse_latex_math(
    source: &str,
    source_line: usize,
) -> Result<Vec<MathToken>, MathLatexError> {
    let mut parser = Parser {
        chars: source.chars().collect(),
        index: 0,
        source_line: source_line.max(1),
        depth: 0,
    };
    let (tokens, stop) = parser.sequence(StopAt::End)?;
    if stop != Stop::End {
        return Err(parser.syntax("math", "unexpected closing delimiter"));
    }
    Ok(tokens)
}

/// Render parsed tokens using HWP equation-script syntax.
pub fn render_hwp_script(tokens: &[MathToken]) -> String {
    render_tokens(tokens)
}

fn render_tokens(tokens: &[MathToken]) -> String {
    let mut output = String::new();
    let mut index = 0;
    while index < tokens.len() {
        if let MathToken::Command(command) = &tokens[index]
            && matches!(command.as_str(), "sum" | "prod" | "int" | "oint" | "lim")
        {
            let mut lower = None;
            let mut upper = None;
            let mut consumed = 1;
            while let Some(MathToken::Script { marker, value }) = tokens.get(index + consumed) {
                let slot = match marker {
                    '_' => &mut lower,
                    '^' => &mut upper,
                    _ => break,
                };
                if slot.replace(value).is_some() {
                    lower = None;
                    upper = None;
                    consumed = 1;
                    break;
                }
                consumed += 1;
            }
            if consumed > 1 && (lower.is_some() || upper.is_some()) {
                append_word(&mut output, command);
                if let Some(value) = lower {
                    append_word(&mut output, "from");
                    append_group(&mut output, value);
                }
                if let Some(value) = upper {
                    append_word(&mut output, "to");
                    append_group(&mut output, value);
                }
                index += consumed;
                continue;
            }
        }
        if is_composite_script_base(&tokens[index]) {
            let script_count = tokens[index + 1..]
                .iter()
                .take_while(|token| matches!(token, MathToken::Script { .. }))
                .count();
            if script_count > 0 {
                let mut base = String::new();
                render_token(&tokens[index], &mut base);
                append_group_text(&mut output, &base);
                for script in &tokens[index + 1..index + 1 + script_count] {
                    render_token(script, &mut output);
                }
                index += script_count + 1;
                continue;
            }
        }
        render_token(&tokens[index], &mut output);
        index += 1;
    }
    output.trim().to_owned()
}

fn render_token(token: &MathToken, output: &mut String) {
    match token {
        MathToken::Text(text) if text.chars().all(char::is_whitespace) => {
            if !output.chars().last().is_some_and(char::is_whitespace) {
                output.push(' ');
            }
        }
        MathToken::Text(text) => append_text_with_reserved_words(output, text),
        MathToken::Command(command) => append_word(output, command),
        MathToken::Group(inner) => append_group(output, inner),
        MathToken::Fraction {
            numerator,
            denominator,
        } => {
            append_group(output, numerator);
            append_word(output, "over");
            append_group(output, denominator);
        }
        MathToken::Root { index, radicand } => {
            if let Some(index) = index {
                append_word(output, "root");
                append_group(output, index);
                append_word(output, "of");
            } else {
                append_word(output, "sqrt");
            }
            append_group(output, radicand);
        }
        MathToken::Script { marker, value } => {
            output.push(*marker);
            append_group(output, value);
        }
        MathToken::Accent { command, value } => {
            append_word(output, command);
            append_group(output, value);
        }
        MathToken::Style { command, value } => {
            append_word(output, command);
            append_group(output, value);
            append_word(output, "it");
        }
        MathToken::TextStyle { command, value } => {
            append_word(output, command);
            output.push('"');
            output.push_str(&value.replace(' ', "~"));
            output.push('"');
            append_word(output, "it");
        }
        MathToken::Literal(value) => {
            append_literal(output, value);
        }
        MathToken::Delimiter { command, value } => {
            append_word(output, command);
            if value == "lbrace" || value == "rbrace" {
                append_word(output, value);
            } else {
                output.push_str(value);
                output.push(' ');
            }
        }
        MathToken::Matrix { command, rows } => {
            output.push_str(command);
            append_rows(output, rows, false);
        }
        MathToken::Cases(rows) => {
            output.push_str("cases");
            append_rows(output, rows, false);
        }
        MathToken::Aligned(rows) => {
            output.push_str("EQALIGN");
            append_rows(output, rows, true);
        }
    }
}

fn append_word(output: &mut String, word: &str) {
    if output
        .chars()
        .last()
        .is_some_and(|last| !last.is_whitespace())
    {
        output.push(' ');
    }
    output.push_str(word);
    output.push(' ');
}

fn append_group(output: &mut String, tokens: &[MathToken]) {
    append_group_text(output, &render_tokens(tokens));
}

fn append_group_text(output: &mut String, text: &str) {
    output.push('{');
    output.push_str(text.trim());
    output.push('}');
}

fn append_literal(output: &mut String, text: &str) {
    output.push('"');
    output.push_str(text);
    output.push('"');
}

fn append_text_with_reserved_words(output: &mut String, text: &str) {
    let chars = text.char_indices().collect::<Vec<_>>();
    let mut position = 0;
    while position < chars.len() {
        let (start, character) = chars[position];
        if !character.is_ascii_alphabetic() {
            output.push(character);
            position += 1;
            continue;
        }

        position += 1;
        while position < chars.len() {
            let (_, next) = chars[position];
            let underscore_word = next == '_'
                && chars
                    .get(position + 1)
                    .is_some_and(|(_, after)| after.is_ascii_alphabetic());
            if next.is_ascii_alphabetic() || underscore_word {
                position += if underscore_word { 2 } else { 1 };
            } else {
                break;
            }
        }

        let end = chars
            .get(position)
            .map_or(text.len(), |(offset, _)| *offset);
        let word = &text[start..end];
        if is_hwp_script_reserved_word(word) {
            append_literal(output, word);
        } else {
            output.push_str(word);
        }
    }
}

fn is_composite_script_base(token: &MathToken) -> bool {
    matches!(
        token,
        MathToken::Fraction { .. }
            | MathToken::Root { .. }
            | MathToken::Accent { .. }
            | MathToken::Style { .. }
            | MathToken::TextStyle { .. }
            | MathToken::Matrix { .. }
            | MathToken::Cases(_)
            | MathToken::Aligned(_)
    )
}

fn is_hwp_script_reserved_word(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "over",
        "sup",
        "sub",
        "box",
        "under",
        "not",
        "atop",
        "sqrt",
        "root",
        "left",
        "right",
        "matrix",
        "pmatrix",
        "bmatrix",
        "dmatrix",
        "cases",
        "eqalign",
        "sum",
        "int",
        "oint",
        "dint",
        "tint",
        "prod",
        "union",
        "inter",
        "lim",
        "from",
        "to",
        "times",
        "div",
        "cdot",
        "dot",
        "pm",
        "mp",
        "inf",
        "infinity",
        "partial",
        "nabla",
        "leq",
        "geq",
        "neq",
        "approx",
        "rightarrow",
        "leftarrow",
        "in",
        "notin",
        "cdots",
        "degree",
        "alpha",
        "beta",
        "gamma",
        "delta",
        "epsilon",
        "zeta",
        "eta",
        "theta",
        "iota",
        "kappa",
        "lambda",
        "mu",
        "nu",
        "xi",
        "pi",
        "rho",
        "sigma",
        "tau",
        "phi",
        "chi",
        "psi",
        "omega",
        "varepsilon",
        "vartheta",
        "varpi",
        "varsigma",
        "varphi",
        "prod_u",
        "rm",
        "it",
        "bold",
        "italic",
        "roman",
        "of",
        "lbrace",
        "rbrace",
        "vec",
        "hat",
        "bar",
        "tilde",
        "rmbold",
    ];
    WORDS.iter().any(|word| text.eq_ignore_ascii_case(word))
}

fn append_rows(output: &mut String, rows: &[Vec<Vec<MathToken>>], aligned: bool) {
    output.push('{');
    for (row_index, row) in rows.iter().enumerate() {
        if row_index > 0 {
            output.push_str(" # ");
        }
        for (column_index, cell) in row.iter().enumerate() {
            if column_index > 0 {
                output.push_str(if aligned { " &" } else { " & " });
            }
            output.push_str(&render_tokens(cell));
        }
    }
    output.push('}');
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopAt<'a> {
    End,
    Group,
    Bracket,
    Environment(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    End,
    Group,
    Bracket,
    Column,
    Row,
    Environment,
}

struct Parser {
    chars: Vec<char>,
    index: usize,
    source_line: usize,
    depth: usize,
}

impl Parser {
    fn sequence(&mut self, stop_at: StopAt<'_>) -> Result<(Vec<MathToken>, Stop), MathLatexError> {
        if self.depth >= MAX_MATH_NESTING {
            return Err(self.syntax("math", "nesting exceeds the supported depth"));
        }
        self.depth += 1;
        let result = self.sequence_inner(stop_at);
        self.depth -= 1;
        result
    }

    fn sequence_inner(
        &mut self,
        stop_at: StopAt<'_>,
    ) -> Result<(Vec<MathToken>, Stop), MathLatexError> {
        let mut tokens = Vec::new();
        while let Some(ch) = self.peek() {
            match ch {
                '}' if stop_at == StopAt::Group => {
                    self.index += 1;
                    return Ok((tokens, Stop::Group));
                }
                ']' if stop_at == StopAt::Bracket => {
                    self.index += 1;
                    return Ok((tokens, Stop::Bracket));
                }
                ']' => {
                    self.index += 1;
                    tokens.push(MathToken::Text("]".to_owned()));
                }
                '}' => {
                    return Err(self.syntax("math", "unexpected closing delimiter"));
                }
                '&' => match stop_at {
                    StopAt::Environment(_) => {
                        self.index += 1;
                        return Ok((tokens, Stop::Column));
                    }
                    _ => {
                        return Err(
                            self.syntax("&", "unescaped alignment marker outside an environment")
                        );
                    }
                },
                '\\' => {
                    let command_line = self.line();
                    self.index += 1;
                    if self.peek() == Some('\\') {
                        self.index += 1;
                        if matches!(stop_at, StopAt::Environment(_)) {
                            return Ok((tokens, Stop::Row));
                        }
                        return Err(self.syntax_at(
                            "\\\\",
                            command_line,
                            "row break outside an environment",
                        ));
                    }
                    let command = self.read_command(command_line)?;
                    if command == "end" {
                        let name = self.read_raw_group("\\end", command_line)?;
                        match stop_at {
                            StopAt::Environment(expected) if name == expected => {
                                return Ok((tokens, Stop::Environment));
                            }
                            _ => {
                                return Err(self.syntax_at(
                                    &format!("\\end{{{name}}}"),
                                    command_line,
                                    "unexpected environment end",
                                ));
                            }
                        }
                    }
                    tokens.push(self.command_token(&command, command_line)?);
                }
                '^' | '_' => {
                    self.index += 1;
                    let value = self.argument("script")?;
                    tokens.push(MathToken::Script { marker: ch, value });
                }
                '{' => {
                    self.index += 1;
                    let (inner, stop) = self.sequence(StopAt::Group)?;
                    if stop != Stop::Group {
                        return Err(self.syntax("group", "missing closing brace"));
                    }
                    tokens.push(MathToken::Group(inner));
                }
                c if c.is_whitespace() => {
                    self.index += 1;
                    tokens.push(MathToken::Text(" ".to_owned()));
                }
                _ => {
                    let start = self.index;
                    let text_line = self.line();
                    while let Some(next) = self.peek() {
                        if next.is_whitespace()
                            || matches!(next, '\\' | '{' | '}' | '[' | ']' | '^' | '_' | '&')
                        {
                            break;
                        }
                        self.index += 1;
                    }
                    if self.index == start {
                        self.index += 1;
                    }
                    let text = self.chars[start..self.index].iter().collect::<String>();
                    if let Some(character) = text.chars().find(|ch| matches!(ch, '#' | '"')) {
                        let remedy = match character {
                            '#' => "escape a literal hash as \\#",
                            '"' => "remove the quote or rewrite it with supported LaTeX notation",
                            _ => unreachable!(),
                        };
                        return Err(self.syntax_at(&character.to_string(), text_line, remedy));
                    }
                    tokens.push(MathToken::Text(text));
                }
            }
        }

        match stop_at {
            StopAt::End => Ok((tokens, Stop::End)),
            StopAt::Group => Err(self.syntax("group", "missing closing brace")),
            StopAt::Bracket => Err(self.syntax("root", "missing closing bracket")),
            StopAt::Environment(name) => {
                Err(self.syntax(&format!("\\begin{{{name}}}"), "missing matching \\end"))
            }
        }
    }

    fn command_token(
        &mut self,
        command: &str,
        command_line: usize,
    ) -> Result<MathToken, MathLatexError> {
        match command {
            "begin" => {
                let name = self.read_raw_group("\\begin", command_line)?;
                self.environment(&name, command_line)
            }
            "frac" | "dfrac" => {
                let numerator = self.required_group(command)?;
                let denominator = self.required_group(command)?;
                Ok(MathToken::Fraction {
                    numerator,
                    denominator,
                })
            }
            "sqrt" => {
                self.skip_whitespace();
                let index = if self.peek() == Some('[') {
                    Some(self.bracket_group("\\sqrt")?)
                } else {
                    None
                };
                let radicand = self.required_group("sqrt")?;
                Ok(MathToken::Root { index, radicand })
            }
            "sum" | "prod" | "int" | "oint" | "lim" => Ok(MathToken::Command(command.to_owned())),
            "mathrm" => Ok(MathToken::Style {
                command: "rm".to_owned(),
                value: self.required_group("mathrm")?,
            }),
            "mathbf" => Ok(MathToken::Style {
                command: "rmbold".to_owned(),
                value: self.required_group("mathbf")?,
            }),
            "text" => {
                let raw = self.read_raw_group("\\text", command_line)?;
                let value = self.normalize_text(&raw, command_line)?;
                Ok(MathToken::TextStyle {
                    command: "rm".to_owned(),
                    value,
                })
            }
            "left" | "right" => {
                let value = self.delimiter(command, command_line)?;
                Ok(MathToken::Delimiter {
                    command: command.to_owned(),
                    value,
                })
            }
            "hat" | "bar" | "vec" | "tilde" => Ok(MathToken::Accent {
                command: command.to_owned(),
                value: self.argument(command)?,
            }),
            "cdot" => Ok(MathToken::Command("cdot".to_owned())),
            "times" => Ok(MathToken::Command("times".to_owned())),
            "le" | "leq" => Ok(MathToken::Command("leq".to_owned())),
            "ge" | "geq" => Ok(MathToken::Command("geq".to_owned())),
            "neq" | "ne" => Ok(MathToken::Command("neq".to_owned())),
            "approx" => Ok(MathToken::Command("approx".to_owned())),
            "infty" => Ok(MathToken::Command("inf".to_owned())),
            "partial" => Ok(MathToken::Command("partial".to_owned())),
            "nabla" => Ok(MathToken::Command("nabla".to_owned())),
            "to" | "rightarrow" => Ok(MathToken::Command("->".to_owned())),
            "varepsilon" | "vartheta" | "varpi" | "varsigma" | "varphi" => {
                Ok(MathToken::Command(command.to_owned()))
            }
            "langle" => Ok(MathToken::Text("<".to_owned())),
            "rangle" => Ok(MathToken::Text(">".to_owned())),
            "lvert" | "rvert" => Ok(MathToken::Text("|".to_owned())),
            "#" | "&" | "%" | "_" | "{" | "}" => Ok(MathToken::Literal(command.to_owned())),
            _ => {
                if let Some(greek) = greek_command(command) {
                    Ok(MathToken::Command(greek.to_owned()))
                } else {
                    Err(self.unsupported(&format!("\\{command}"), command_line))
                }
            }
        }
    }

    fn environment(
        &mut self,
        name: &str,
        command_line: usize,
    ) -> Result<MathToken, MathLatexError> {
        let kind = match name {
            "matrix" | "pmatrix" | "bmatrix" => name,
            "cases" => "cases",
            "aligned" => "aligned",
            _ => return Err(self.unsupported(&format!("\\begin{{{name}}}"), command_line)),
        };
        let mut rows = Vec::new();
        let mut row = Vec::new();
        loop {
            let (cell, stop) = self.sequence(StopAt::Environment(name))?;
            row.push(cell);
            match stop {
                Stop::Column => {}
                Stop::Row => {
                    rows.push(std::mem::take(&mut row));
                }
                Stop::Environment => {
                    if !is_empty_single_cell_row(&row) {
                        rows.push(row);
                    }
                    break;
                }
                _ => {
                    return Err(self.syntax_at(
                        &format!("\\begin{{{name}}}"),
                        command_line,
                        "invalid environment ending",
                    ));
                }
            }
        }
        if let Some(expected) = rows.first().map(Vec::len)
            && rows.iter().any(|row| row.len() != expected)
        {
            return Err(self.syntax_at(
                &format!("\\begin{{{name}}}"),
                command_line,
                "rows have different column counts",
            ));
        }
        Ok(match kind {
            "cases" => MathToken::Cases(rows),
            "aligned" => MathToken::Aligned(rows),
            command => MathToken::Matrix {
                command: command.to_owned(),
                rows,
            },
        })
    }

    fn argument(&mut self, command: &str) -> Result<Vec<MathToken>, MathLatexError> {
        if self.depth >= MAX_MATH_NESTING {
            return Err(self.syntax(command, "nesting exceeds the supported depth"));
        }
        self.depth += 1;
        let result = self.argument_inner(command);
        self.depth -= 1;
        result
    }

    fn argument_inner(&mut self, command: &str) -> Result<Vec<MathToken>, MathLatexError> {
        self.skip_whitespace();
        if self.peek() == Some('{') {
            self.index += 1;
            let (tokens, stop) = self.sequence(StopAt::Group)?;
            if stop == Stop::Group {
                return Ok(tokens);
            }
            return Err(self.syntax(command, "missing closing brace"));
        }
        if self.peek() == Some('\\') {
            let line = self.line();
            self.index += 1;
            let name = self.read_command(line)?;
            if name == "end" {
                return Err(self.syntax_at(command, line, "missing argument"));
            }
            return Ok(vec![self.command_token(&name, line)?]);
        }
        match self.next() {
            Some(ch) if !matches!(ch, '}' | ']' | '&') => Ok(vec![MathToken::Text(ch.to_string())]),
            _ => Err(self.syntax(command, "expected an argument")),
        }
    }

    fn required_group(&mut self, command: &str) -> Result<Vec<MathToken>, MathLatexError> {
        self.skip_whitespace();
        if self.peek() != Some('{') {
            return Err(self.syntax(command, "expected a braced argument"));
        }
        self.index += 1;
        let (tokens, stop) = self.sequence(StopAt::Group)?;
        if stop == Stop::Group {
            Ok(tokens)
        } else {
            Err(self.syntax(command, "missing closing brace"))
        }
    }

    fn bracket_group(&mut self, command: &str) -> Result<Vec<MathToken>, MathLatexError> {
        if self.next() != Some('[') {
            return Err(self.syntax(command, "expected an optional bracket argument"));
        }
        let (tokens, stop) = self.sequence(StopAt::Bracket)?;
        if stop == Stop::Bracket {
            Ok(tokens)
        } else {
            Err(self.syntax(command, "missing closing bracket"))
        }
    }

    fn read_raw_group(&mut self, command: &str, line: usize) -> Result<String, MathLatexError> {
        self.skip_whitespace();
        if self.next() != Some('{') {
            return Err(self.syntax_at(command, line, "expected a braced argument"));
        }
        let mut depth = 1usize;
        let start = self.index;
        while let Some(ch) = self.next() {
            if ch == '\\' {
                if self.peek().is_some() {
                    self.index += 1;
                }
                continue;
            }
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(self.chars[start..self.index - 1].iter().collect());
                    }
                }
                _ => {}
            }
        }
        Err(self.syntax_at(command, line, "missing closing brace"))
    }

    fn normalize_text(&self, raw: &str, line: usize) -> Result<String, MathLatexError> {
        let mut output = String::new();
        let mut chars = raw.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '"' {
                return Err(self.syntax_at(
                    "\\text",
                    line,
                    "double quotes cannot be represented in a Hancom literal span",
                ));
            }
            if ch == '\\' {
                match chars.peek().copied() {
                    Some(escaped @ ('#' | '&' | '%' | '_' | '{' | '}')) => {
                        output.push(escaped);
                        chars.next();
                        continue;
                    }
                    _ => output.push(ch),
                }
            } else if ch.is_whitespace() {
                if !output.ends_with(' ') {
                    output.push(' ');
                }
            } else {
                output.push(ch);
            }
        }
        Ok(output.trim().to_owned())
    }

    fn delimiter(&mut self, command: &str, line: usize) -> Result<String, MathLatexError> {
        self.skip_whitespace();
        if self.peek() == Some('\\') {
            self.index += 1;
            let name = self.read_command(line)?;
            return match name.as_str() {
                "{" | "lbrace" => Ok("lbrace".to_owned()),
                "}" | "rbrace" => Ok("rbrace".to_owned()),
                "langle" => Ok("<".to_owned()),
                "rangle" => Ok(">".to_owned()),
                "lvert" | "rvert" | "vert" => Ok("|".to_owned()),
                _ => Err(self.unsupported(&format!("\\{name}"), line)),
            };
        }
        match self.next() {
            Some(ch @ ('(' | ')' | '[' | ']' | '{' | '}' | '|' | '.')) => Ok(match ch {
                '{' => "lbrace".to_owned(),
                '}' => "rbrace".to_owned(),
                _ => ch.to_string(),
            }),
            _ => Err(self.syntax_at(command, line, "expected a supported delimiter")),
        }
    }

    fn read_command(&mut self, line: usize) -> Result<String, MathLatexError> {
        let start = self.index;
        if self.peek().is_some_and(char::is_alphabetic) {
            while self.peek().is_some_and(char::is_alphabetic) {
                self.index += 1;
            }
        } else if self.peek().is_some() {
            self.index += 1;
        } else {
            return Err(self.syntax_at("\\", line, "expected a command name"));
        }
        Ok(self.chars[start..self.index].iter().collect())
    }

    fn skip_whitespace(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.index += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.index).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.index += 1;
        Some(ch)
    }

    fn line(&self) -> usize {
        self.source_line
            + self.chars[..self.index]
                .iter()
                .filter(|ch| **ch == '\n')
                .count()
    }

    fn unsupported(&self, command: &str, line: usize) -> MathLatexError {
        MathLatexError {
            command: command.to_owned(),
            source_line: line,
            kind: MathLatexErrorKind::Unsupported,
        }
    }

    fn syntax(&self, command: &str, reason: &str) -> MathLatexError {
        self.syntax_at(command, self.line(), reason)
    }

    fn syntax_at(&self, command: &str, line: usize, reason: &str) -> MathLatexError {
        MathLatexError {
            command: command.to_owned(),
            source_line: line,
            kind: MathLatexErrorKind::Syntax(reason.to_owned()),
        }
    }
}

fn is_empty_single_cell_row(row: &[Vec<MathToken>]) -> bool {
    row.len() == 1
        && row[0].iter().all(
            |token| matches!(token, MathToken::Text(text) if text.chars().all(char::is_whitespace)),
        )
}

fn greek_command(command: &str) -> Option<&'static str> {
    Some(match command {
        "alpha" => "alpha",
        "beta" => "beta",
        "gamma" => "gamma",
        "delta" => "delta",
        "epsilon" => "epsilon",
        "zeta" => "zeta",
        "eta" => "eta",
        "theta" => "theta",
        "iota" => "iota",
        "kappa" => "kappa",
        "lambda" => "lambda",
        "mu" => "mu",
        "nu" => "nu",
        "xi" => "xi",
        "omicron" => "omicron",
        "pi" => "pi",
        "rho" => "rho",
        "sigma" => "sigma",
        "tau" => "tau",
        "upsilon" => "upsilon",
        "phi" => "phi",
        "chi" => "chi",
        "psi" => "psi",
        "omega" => "omega",
        "Gamma" => "GAMMA",
        "Delta" => "DELTA",
        "Theta" => "THETA",
        "Lambda" => "LAMBDA",
        "Xi" => "XI",
        "Pi" => "PI",
        "Sigma" => "SIGMA",
        "Upsilon" => "UPSILON",
        "Phi" => "PHI",
        "Psi" => "PSI",
        "Omega" => "OMEGA",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(source: &str) -> String {
        render_hwp_script(&parse_latex_math(source, 1).expect("supported LaTeX"))
    }

    #[test]
    fn supported_commands_have_hancom_script_mappings() {
        for (latex, expected) in [
            (r"\frac{a}{b}", "{a} over {b}"),
            (r"\dfrac{a}{b}", "{a} over {b}"),
            ("x^2", "x^{2}"),
            ("x_i", "x_{i}"),
            (r"\sqrt{x}", "sqrt {x}"),
            (r"\sqrt[3]{x}", "root {3} of {x}"),
            (r"\sum_{i=1}^{n}", "sum from {i=1} to {n}"),
            (r"\prod_{i=1}^{n}", "prod from {i=1} to {n}"),
            (r"\int_{0}^{1}", "int from {0} to {1}"),
            (r"\oint_C", "oint from {C}"),
            (r"\lim_{x\to0}", "lim from {x -> 0}"),
            (r"\mathrm{d}x", "rm {d} it x"),
            (r"\mathbf{x}", "rmbold {x} it"),
            (r"\text{when x > 0}", "rm \"when~x~>~0\" it"),
            (r"\text{one   two}", "rm \"one~two\" it"),
            (r"\text{ leading}", "rm \"leading\" it"),
            (r"\text{trailing }", "rm \"trailing\" it"),
            (r"\text{no-space}", "rm \"no-space\" it"),
            (r"\text{a~b}", "rm \"a~b\" it"),
            ("[0,1]", "[0,1]"),
            ("(0,1]", "(0,1]"),
            ("x_{[i]}", "x_{[i]}"),
            (r"\left(x\right)", "left ( x right )"),
            (r"a\cdot b", "a cdot b"),
            (r"a\times b", "a times b"),
            (r"a\le b", "a leq b"),
            (r"a\ge b", "a geq b"),
            (r"a\neq b", "a neq b"),
            (r"a\approx b", "a approx b"),
            (r"\infty", "inf"),
            (r"\partial", "partial"),
            (r"\nabla", "nabla"),
            (r"\hat{x}", "hat {x}"),
            (r"\bar{x}", "bar {x}"),
            (r"\vec{x}", "vec {x}"),
            (r"\tilde{x}", "tilde {x}"),
            (
                r"\begin{matrix}a&b\\c&d\end{matrix}",
                "matrix{a & b # c & d}",
            ),
            (r"\begin{matrix}[a]\end{matrix}", "matrix{[a]}"),
            (
                r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
                "pmatrix{a & b # c & d}",
            ),
            (
                r"\begin{bmatrix}a&b\\c&d\end{bmatrix}",
                "bmatrix{a & b # c & d}",
            ),
            (
                r"\begin{cases}x&x>0\\0&x=0\end{cases}",
                "cases{x & x>0 # 0 & x=0}",
            ),
            (
                r"\begin{aligned}x&=1\\y&=2\end{aligned}",
                "EQALIGN{x &=1 # y &=2}",
            ),
            (r"\begin{aligned}x&=1\\\end{aligned}", "EQALIGN{x &=1}"),
            (r"\begin{cases}x&x>0\\\end{cases}", "cases{x & x>0}"),
            (r"\begin{matrix}a\\\end{matrix}", "matrix{a}"),
        ] {
            assert_eq!(convert(latex), expected, "{latex}");
        }
    }

    #[test]
    fn trailing_row_break_ignores_whitespace_before_environment_end() {
        for (latex, expected) in [
            (r"\begin{aligned}x&=1\\  \end{aligned}", "EQALIGN{x &=1}"),
            (r"\begin{cases}x&x>0\\  \end{cases}", "cases{x & x>0}"),
            (r"\begin{matrix}a\\  \end{matrix}", "matrix{a}"),
            (
                r"\begin{matrix}a\\
\end{matrix}",
                "matrix{a}",
            ),
        ] {
            assert_eq!(convert(latex), expected, "{latex}");
        }
    }

    #[test]
    fn composite_bases_are_grouped_before_scripts_and_keyword_text_is_quoted() {
        for (latex, expected) in [
            (r"\frac{a}{b}^2", "{{a} over {b}}^{2}"),
            (r"\sqrt{x}^2", "{sqrt {x}}^{2}"),
            (r"\hat{x}^2", "{hat {x}}^{2}"),
            (r"\mathrm{x}^2", "{rm {x} it}^{2}"),
            (r"V_{in} + R_{to}", "V_{\"in\"} + R_{\"to\"}"),
            ("P(in)", "P(\"in\")"),
            ("2pi", "2\"pi\""),
            ("a+over", "a+\"over\""),
            (r"T_{sub}", "T_{\"sub\"}"),
            ("sup", "\"sup\""),
            ("box", "\"box\""),
            ("under", "\"under\""),
            ("not", "\"not\""),
            ("bar", "\"bar\""),
            ("rmbold", "\"rmbold\""),
            ("EQALIGN", "\"EQALIGN\""),
        ] {
            assert_eq!(convert(latex), expected, "{latex}");
        }
    }

    #[test]
    fn every_standard_greek_command_is_mapped() {
        for (command, script) in [
            ("alpha", "alpha"),
            ("beta", "beta"),
            ("gamma", "gamma"),
            ("delta", "delta"),
            ("epsilon", "epsilon"),
            ("zeta", "zeta"),
            ("eta", "eta"),
            ("theta", "theta"),
            ("iota", "iota"),
            ("kappa", "kappa"),
            ("lambda", "lambda"),
            ("mu", "mu"),
            ("nu", "nu"),
            ("xi", "xi"),
            ("omicron", "omicron"),
            ("pi", "pi"),
            ("rho", "rho"),
            ("sigma", "sigma"),
            ("tau", "tau"),
            ("upsilon", "upsilon"),
            ("phi", "phi"),
            ("chi", "chi"),
            ("psi", "psi"),
            ("omega", "omega"),
            ("Gamma", "GAMMA"),
            ("Delta", "DELTA"),
            ("Theta", "THETA"),
            ("Lambda", "LAMBDA"),
            ("Xi", "XI"),
            ("Pi", "PI"),
            ("Sigma", "SIGMA"),
            ("Upsilon", "UPSILON"),
            ("Phi", "PHI"),
            ("Psi", "PSI"),
            ("Omega", "OMEGA"),
            ("varepsilon", "varepsilon"),
            ("vartheta", "vartheta"),
            ("varpi", "varpi"),
            ("varsigma", "varsigma"),
            ("varphi", "varphi"),
        ] {
            assert_eq!(convert(&format!(r"\{command}")), script, r"\{command}");
        }
    }

    #[test]
    fn unsupported_commands_report_the_command_and_original_line() {
        let error = parse_latex_math("x +\n\\unknown{1}", 8).unwrap_err();
        assert_eq!(error.command, "\\unknown");
        assert_eq!(error.source_line, 9);
        assert!(error.to_string().contains("\\unknown"));
        assert!(error.to_string().contains("source line 9"));
    }

    #[test]
    fn raw_hancom_control_characters_are_rejected_with_a_remedy_and_source_line() {
        let hash_error = parse_latex_math("x +\n# y", 4).unwrap_err();
        assert_eq!(hash_error.command, "#");
        assert_eq!(hash_error.source_line, 5);
        assert!(
            hash_error
                .to_string()
                .contains("escape a literal hash as \\#")
        );

        let quote_error = parse_latex_math("x + \"quoted\"", 7).unwrap_err();
        assert_eq!(quote_error.command, "\"");
        assert_eq!(quote_error.source_line, 7);
        assert!(
            quote_error
                .to_string()
                .contains("rewrite it with supported LaTeX notation")
        );
        assert!(parse_latex_math(r"x + \#", 1).is_ok());
    }

    #[test]
    fn escaped_ampersand_and_hash_are_quoted_hancom_literals() {
        assert_eq!(convert(r"\& + \#"), "\"&\" + \"#\"");
    }

    #[test]
    fn malformed_groups_and_unescaped_alignment_fail_closed() {
        assert!(
            parse_latex_math(r"\frac{a}{b", 3)
                .unwrap_err()
                .to_string()
                .contains("missing closing brace")
        );
        assert!(
            parse_latex_math("a & b", 3)
                .unwrap_err()
                .to_string()
                .contains("source line 3")
        );
    }

    #[test]
    fn nested_math_is_bounded_and_escaped_text_braces_are_literals() {
        let nesting = MAX_MATH_NESTING + 1;
        let source = format!("{}x{}", "{".repeat(nesting), "}".repeat(nesting));
        assert!(
            parse_latex_math(&source, 1)
                .unwrap_err()
                .to_string()
                .contains("nesting exceeds the supported depth")
        );
        let accent_chain = format!(r#"{}x"#, r#"\hat"#.repeat(nesting));
        assert!(
            parse_latex_math(&accent_chain, 1)
                .unwrap_err()
                .to_string()
                .contains("nesting exceeds the supported depth")
        );
        assert_eq!(
            convert(r"\text{literal \{ brace}"),
            "rm \"literal~{~brace\" it"
        );
    }
}
