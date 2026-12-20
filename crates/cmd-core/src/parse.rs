//! Phase 2: turns one logical line (already percent-expanded) into a [`Node`] tree. The grammar is
//! written out in `docs/SPEC.md`, "Phase 2 grammar"; this is a recursive-descent reading of it.
//!
//! What makes cmd unusual, and why this is hand-written rather than generated from a context-free
//! grammar: a `)` closes a block only while one is open, `(` opens one only where a command starts,
//! a digit is a handle only at the start of a token, REM swallows its operators, and the body of IF
//! and FOR runs greedily to the end of the line.

use crate::ast::*;

/// Why a logical line did not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// A block is still open: the reader must append the next physical line and try again.
    Incomplete,
    /// `<token> was unexpected at this time.`
    Unexpected(String),
    /// `The syntax of the command is incorrect.`
    Syntax,
    /// An error with its own message (an invalid `%~`, COMMAND.COM's *FOR cannot be nested*).
    Message(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Incomplete => write!(f, "The syntax of the command is incorrect."),
            ParseError::Unexpected(t) => write!(f, "{t} was unexpected at this time."),
            ParseError::Syntax => write!(f, "The syntax of the command is incorrect."),
            ParseError::Message(m) => f.write_str(m),
        }
    }
}

/// A parsed logical line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub node: Node,
    /// The line started with `@`, a label or nothing at all: ECHO ON does not show it.
    pub quiet: bool,
}

/// Parses one logical line. Newlines in `text` separate the commands of an open block.
pub fn parse_line(text: &str) -> Result<Line, ParseError> {
    parse_line_as(text, false)
}

/// Parses one line the way COMMAND.COM does (`dos`): only `|`, `<` and `>` are operators — `&`,
/// `&&`, `||`, parentheses, carets and a handle number before `<` or `>` are plain text — IF knows only `==`, EXIST and ERRORLEVEL and
/// has no ELSE, and FOR takes no switches and no nested FOR (recorded from MS-DOS 6.22).
pub fn parse_line_as(text: &str, dos: bool) -> Result<Line, ParseError> {
    let mut p = Parser { c: text.chars().collect(), i: 0, depth: 0, dos };
    p.skip_leading();
    let at = p.peek() == Some('@');
    let label = p.peek() == Some(':');
    let node = p.parse_seq(None)?;
    p.skip_ws();
    if let Some(ch) = p.peek() {
        if ch != '\n' {
            return Err(ParseError::Unexpected(p.peek_word().unwrap_or_else(|| ch.to_string())));
        }
    }
    let quiet = at || label || node == Node::Empty;
    Ok(Line { node, quiet })
}

/// Splits a command into its name and the rest, the way cmd finds an internal command: `echo.`,
/// `cd..` and `dir/w` name `echo`, `cd` and `dir`. `is_internal` tells a built-in name.
pub fn split_command(text: &str, is_internal: impl Fn(&str) -> bool) -> (&str, &str) {
    let text = text.trim_start_matches(is_delim);
    if let Some(quoted) = text.strip_prefix('"') {
        let end = quoted.find('"').map(|k| k + 2).unwrap_or(text.len());
        let end = end + text[end..].find(|c: char| is_delim(c) || c == '"').unwrap_or(text.len() - end);
        return (&text[..end], &text[end..]);
    }
    let end = text.find(|c: char| is_delim(c) || c == '(' || c == '"').unwrap_or(text.len());
    let token = &text[..end];
    if is_internal(token) {
        return (token, &text[end..]);
    }
    for (k, ch) in token.char_indices() {
        if "./\\:+[]".contains(ch) && k > 0 && is_internal(&token[..k]) {
            return (&token[..k], &text[k..]);
        }
    }
    (token, &text[end..])
}

/// The characters cmd treats as delimiters between a command and its arguments.
pub fn is_delim(c: char) -> bool {
    matches!(c, ' ' | '\t' | ',' | ';' | '=' | '\u{0b}' | '\u{0c}')
}

struct Parser {
    c: Vec<char>,
    i: usize,
    depth: usize,
    /// COMMAND.COM's grammar (see `parse_line_as`).
    dos: bool,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn peek_at(&self, k: usize) -> Option<char> {
        self.c.get(self.i + k).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.i += 1;
        }
    }

    /// Blanks between two redirections belong to neither the command nor its arguments: cmd.exe
    /// shows `echo y>a 2>nul` as `echo y 1>a 2>nul` and writes `y` (spec §3, phase 3). Before an
    /// argument they stay (`echo 2>f x` prints ` x`).
    fn skip_ws_before_redir(&mut self) {
        let mut j = self.i;
        while matches!(self.c.get(j), Some(' ' | '\t')) {
            j += 1;
        }
        let redir = match self.c.get(j) {
            Some('<' | '>') => true,
            Some(d) if !self.dos && d.is_ascii_digit() => matches!(self.c.get(j + 1), Some('<' | '>')),
            _ => false,
        };
        if redir {
            self.i = j;
        }
    }

    fn skip_leading(&mut self) {
        while matches!(self.peek(), Some(c) if is_delim(c)) {
            self.i += 1;
        }
    }

    fn at_terminator(&self) -> bool {
        match self.peek() {
            None | Some('\n') => true,
            Some(')') => self.depth > 0,
            _ => false,
        }
    }

    /// The word at the cursor, as written, up to a delimiter or special character.
    fn peek_word(&self) -> Option<String> {
        let w: String =
            self.c[self.i..].iter().take_while(|&&ch| !is_delim(ch) && !"()&|<>\n\"".contains(ch)).collect();
        (!w.is_empty()).then_some(w)
    }

    fn peek_keyword(&self) -> String {
        self.peek_word().unwrap_or_default().to_lowercase()
    }

    fn consume(&mut self, n: usize) {
        self.i += n;
    }

    fn parse_seq(&mut self, first: Option<Node>) -> Result<Node, ParseError> {
        let mut left = self.parse_andor(first)?;
        loop {
            self.skip_ws();
            if !self.dos && self.peek() == Some('&') && self.peek_at(1) != Some('&') {
                self.consume(1);
                self.skip_ws();
                if self.at_terminator() {
                    break;
                }
                let right = self.parse_andor(None)?;
                left = Node::Seq(Box::new(left), Box::new(right));
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_andor(&mut self, first: Option<Node>) -> Result<Node, ParseError> {
        let mut left = self.parse_pipe(first)?;
        if self.dos {
            return Ok(left);
        }
        loop {
            self.skip_ws();
            let op = match (self.peek(), self.peek_at(1)) {
                (Some('&'), Some('&')) => "&&",
                (Some('|'), Some('|')) => "||",
                _ => break,
            };
            self.consume(2);
            let right = self.parse_pipe(None)?;
            if right == Node::Empty {
                return Err(ParseError::Unexpected(op.into()));
            }
            left = if op == "&&" {
                Node::And(Box::new(left), Box::new(right))
            } else {
                Node::Or(Box::new(left), Box::new(right))
            };
        }
        Ok(left)
    }

    fn parse_pipe(&mut self, first: Option<Node>) -> Result<Node, ParseError> {
        let mut left = match first {
            Some(node) => node,
            None => self.parse_command()?,
        };
        loop {
            self.skip_ws();
            if self.peek() == Some('|') && self.peek_at(1) != Some('|') {
                self.consume(1);
                let right = self.parse_command()?;
                if right == Node::Empty || left == Node::Empty {
                    return Err(ParseError::Unexpected("|".into()));
                }
                left = Node::Pipe(Box::new(left), Box::new(right));
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_command(&mut self) -> Result<Node, ParseError> {
        let mut quiet = false;
        loop {
            match self.peek() {
                Some(c) if is_delim(c) => self.consume(1),
                Some('@') => {
                    quiet = true;
                    self.consume(1)
                }
                _ => break,
            }
        }
        if self.at_terminator() {
            return Ok(Node::Empty);
        }
        match self.peek() {
            Some('(') if !self.dos => return self.parse_block(),
            Some(op @ ('&' | '|')) => {
                let tok = if self.peek_at(1) == Some(op) { format!("{op}{op}") } else { op.to_string() };
                return Err(ParseError::Unexpected(tok));
            }
            Some(':') => {
                self.skip_to_line_end();
                return Ok(Node::Empty);
            }
            Some(')') if !self.dos => {
                self.skip_to_line_end();
                return Ok(Node::Empty);
            }
            _ => {}
        }
        match self.peek_keyword().as_str() {
            // `IF /?`, `FOR /?`, `REM /?` ask for usage like any other command.
            "if" | "for" | "rem" if self.keyword_asks_help() => self.parse_simple(quiet),
            "if" => self.parse_if(),
            "for" => self.parse_for(),
            "rem" => {
                let start = self.i;
                self.skip_to_line_end();
                Ok(Node::Rem(self.c[start..self.i].iter().collect::<String>().trim_end().to_string()))
            }
            _ => self.parse_simple(quiet),
        }
    }

    /// Whether the keyword at the cursor is followed by `/?` as its first argument.
    fn keyword_asks_help(&self) -> bool {
        let mut j = self.i + self.peek_keyword().chars().count();
        while self.c.get(j).is_some_and(|&c| is_delim(c)) {
            j += 1;
        }
        self.c.get(j) == Some(&'/')
            && self.c.get(j + 1) == Some(&'?')
            && self.c.get(j + 2).is_none_or(|&c| is_delim(c) || matches!(c, '\n' | '&' | '|' | '<' | '>' | ')'))
    }

    fn skip_to_line_end(&mut self) {
        while !matches!(self.peek(), None | Some('\n')) {
            self.i += 1;
        }
    }

    fn parse_block(&mut self) -> Result<Node, ParseError> {
        self.consume(1);
        self.depth += 1;
        let mut body = Vec::new();
        loop {
            while matches!(self.peek(), Some(c) if c == '\n' || is_delim(c)) {
                self.consume(1);
            }
            match self.peek() {
                None => return Err(ParseError::Incomplete),
                Some(')') => {
                    self.consume(1);
                    break;
                }
                _ => {}
            }
            let node = self.parse_seq(None)?;
            if node != Node::Empty {
                body.push(node);
            }
            self.skip_ws();
            match self.peek() {
                None => return Err(ParseError::Incomplete),
                Some('\n') | Some(')') => {}
                Some(_) => return Err(ParseError::Unexpected(self.peek_word().unwrap_or_default())),
            }
        }
        self.depth -= 1;
        let mut redirs = Vec::new();
        loop {
            self.skip_ws();
            match (self.peek(), self.peek_at(1)) {
                (Some('<' | '>'), _) => redirs.push(self.parse_redir(None)?),
                (Some(d), Some('<' | '>')) if d.is_ascii_digit() => {
                    self.consume(1);
                    redirs.push(self.parse_redir(Some(d as u8 - b'0'))?)
                }
                _ => break,
            }
        }
        Ok(Node::Block { body, redirs })
    }

    fn parse_simple(&mut self, quiet: bool) -> Result<Node, ParseError> {
        let mut text = String::new();
        let mut redirs = Vec::new();
        let mut in_quote = false;
        let mut token_start = true;
        while let Some(ch) = self.peek() {
            if in_quote {
                if ch == '\n' {
                    break;
                }
                if ch == '"' {
                    in_quote = false;
                }
                text.push(ch);
                self.consume(1);
                token_start = false;
                continue;
            }
            match ch {
                '"' => {
                    in_quote = true;
                    text.push(ch);
                    self.consume(1);
                }
                '^' | '&' if self.dos => {
                    text.push(ch);
                    self.consume(1);
                }
                '^' => {
                    self.consume(1);
                    if let Some(next) = self.peek() {
                        if next != '\n' || self.depth > 0 {
                            if next != '\n' {
                                text.push(next);
                            }
                            self.consume(1);
                        }
                    }
                }
                '&' | '|' | '\n' => break,
                ')' if self.depth > 0 => break,
                '<' | '>' => {
                    redirs.push(self.parse_redir(None)?);
                    self.skip_ws_before_redir();
                    token_start = true;
                    continue;
                }
                // COMMAND.COM has no numbered handles: `echo 1>con` echoes 1 (recorded).
                d if !self.dos && d.is_ascii_digit() && token_start && matches!(self.peek_at(1), Some('<' | '>')) => {
                    self.consume(1);
                    redirs.push(self.parse_redir(Some(d as u8 - b'0'))?);
                    self.skip_ws_before_redir();
                    token_start = true;
                    continue;
                }
                _ => {
                    text.push(ch);
                    self.consume(1);
                }
            }
            token_start = matches!(ch, ' ' | '\t');
        }
        Ok(Node::Simple(Simple { text, redirs, quiet }))
    }

    fn parse_redir(&mut self, fd: Option<u8>) -> Result<Redir, ParseError> {
        let ch = self.peek().unwrap_or('>');
        self.consume(1);
        let output = ch == '>';
        let append = output && self.peek() == Some('>');
        if append {
            self.consume(1);
        }
        let fd = fd.unwrap_or(if output { 1 } else { 0 });
        self.skip_ws();
        if self.peek() == Some('&') {
            if let Some(d) = self.peek_at(1).filter(char::is_ascii_digit) {
                self.consume(2);
                return Ok(Redir { fd, kind: RedirKind::Dup(d as u8 - b'0') });
            }
        }
        let target = self.read_word();
        if target.is_empty() {
            return Err(ParseError::Unexpected(match self.peek() {
                None | Some('\n') => "newline".into(),
                Some(c) => c.to_string(),
            }));
        }
        let kind = if output { RedirKind::Out { target, append } } else { RedirKind::In(target) };
        Ok(Redir { fd, kind })
    }

    /// One token: quotes group, a caret escapes, whitespace and operators end it.
    fn read_word(&mut self) -> String {
        self.skip_ws();
        let mut word = String::new();
        let mut in_quote = false;
        while let Some(ch) = self.peek() {
            if ch == '\n' {
                break;
            }
            if in_quote {
                if ch == '"' {
                    in_quote = false;
                }
                word.push(ch);
                self.consume(1);
                continue;
            }
            match ch {
                '"' => {
                    in_quote = true;
                    word.push(ch);
                }
                '^' => {
                    self.consume(1);
                    if let Some(next) = self.peek().filter(|&n| n != '\n') {
                        word.push(next);
                    } else {
                        continue;
                    }
                }
                ' ' | '\t' | '&' | '|' | '<' | '>' => break,
                ')' if self.depth > 0 => break,
                _ => word.push(ch),
            }
            self.consume(1);
        }
        word
    }

    /// One IF operand; the left one of a comparison also ends at `==`.
    fn read_operand(&mut self, stop_at_eqeq: bool) -> String {
        self.skip_ws();
        let mut word = String::new();
        let mut in_quote = false;
        while let Some(ch) = self.peek() {
            if ch == '\n' {
                break;
            }
            if in_quote {
                if ch == '"' {
                    in_quote = false;
                }
                word.push(ch);
                self.consume(1);
                continue;
            }
            match ch {
                '"' => {
                    in_quote = true;
                    word.push(ch);
                }
                '^' => {
                    self.consume(1);
                    match self.peek().filter(|&n| n != '\n') {
                        Some(next) => word.push(next),
                        None => continue,
                    }
                }
                '=' if stop_at_eqeq && self.peek_at(1) == Some('=') => break,
                ' ' | '\t' | ',' | ';' | '&' | '|' | '<' | '>' => break,
                ')' if self.depth > 0 => break,
                _ => word.push(ch),
            }
            self.consume(1);
        }
        word
    }

    fn parse_if(&mut self) -> Result<Node, ParseError> {
        self.consume(2);
        let mut negate = false;
        let mut ignore_case = false;
        loop {
            self.skip_ws();
            match self.peek_keyword().as_str() {
                "/i" if !self.dos => {
                    ignore_case = true;
                    self.consume(2);
                }
                "not" if !negate => {
                    negate = true;
                    self.consume(3);
                }
                _ => break,
            }
        }
        let keyword = self.peek_keyword();
        let followed_by_space = |p: &Self, n: usize| matches!(p.peek_at(n), Some(' ' | '\t'));
        let dos = self.dos;
        let cond = match keyword.as_str() {
            k @ ("exist" | "errorlevel") | k @ ("defined" | "cmdextversion")
                if followed_by_space(self, k.len()) && (!dos || matches!(k, "exist" | "errorlevel")) =>
            {
                self.consume(k.len());
                let operand = self.read_operand(false);
                if operand.is_empty() {
                    return Err(ParseError::Syntax);
                }
                match k {
                    "exist" => Cond::Exist(operand),
                    "defined" => Cond::Defined(operand),
                    "errorlevel" => Cond::ErrorLevel(operand),
                    _ => Cond::CmdExtVersion(operand),
                }
            }
            _ if dos => {
                let (lhs, rhs) = self.dos_comparison()?;
                Cond::Compare { lhs, op: CmpOp::Eq, rhs }
            }
            _ => {
                let lhs = self.read_operand(true);
                self.skip_ws();
                let op = if self.peek() == Some('=') && self.peek_at(1) == Some('=') {
                    self.consume(2);
                    CmpOp::Eq
                } else if self.dos {
                    return Err(ParseError::Syntax);
                } else {
                    let word = self.peek_keyword();
                    let op = match word.as_str() {
                        "equ" => CmpOp::Equ,
                        "neq" => CmpOp::Neq,
                        "lss" => CmpOp::Lss,
                        "leq" => CmpOp::Leq,
                        "gtr" => CmpOp::Gtr,
                        "geq" => CmpOp::Geq,
                        "" => return Err(ParseError::Syntax),
                        _ => return Err(ParseError::Unexpected(self.peek_word().unwrap_or_default())),
                    };
                    self.consume(3);
                    op
                };
                let rhs = self.read_operand(false);
                if lhs.is_empty() || rhs.is_empty() {
                    return Err(ParseError::Syntax);
                }
                Cond::Compare { lhs, op, rhs }
            }
        };
        let (then, otherwise) = if self.dos { (self.parse_seq(None)?, None) } else { self.parse_body(true)? };
        if self.dos && then == Node::Empty {
            return Err(ParseError::Syntax);
        }
        Ok(Node::If(Box::new(IfNode { negate, ignore_case, cond, then, otherwise })))
    }

    /// COMMAND.COM's `IF string1==string2` (`TBATCH2.ASM`, `IFSTRING`): the first string runs to a
    /// delimiter, everything up to the next `=` is passed over, a second `=` must follow, and the
    /// second string runs from the next non-delimiter to a delimiter. Quotes mean nothing:
    /// `if "a b"=="a b" x` compares `"a` with `"a` and runs `b" x`.
    fn dos_comparison(&mut self) -> Result<(String, String), ParseError> {
        let dos_delim = |c: char| matches!(c, ' ' | '\t' | ',' | ';' | '=');
        let mut lhs = String::new();
        while let Some(c) = self.peek().filter(|&c| c != '\n' && !dos_delim(c)) {
            lhs.push(c);
            self.consume(1);
        }
        while self.peek().is_some_and(|c| c != '=' && c != '\n') {
            self.consume(1);
        }
        if self.peek() != Some('=') || self.peek_at(1) != Some('=') {
            return Err(ParseError::Syntax);
        }
        self.consume(2);
        while self.peek().is_some_and(dos_delim) {
            self.consume(1);
        }
        let mut rhs = String::new();
        while let Some(c) = self.peek().filter(|&c| c != '\n' && !dos_delim(c)) {
            rhs.push(c);
            self.consume(1);
        }
        if rhs.is_empty() || lhs.is_empty() {
            return Err(ParseError::Syntax);
        }
        Ok((lhs, rhs))
    }

    /// The command of an IF or FOR: greedy to the end of the line. After a block, an IF also
    /// looks for ELSE, whose command is greedy in turn.
    fn parse_body(&mut self, allow_else: bool) -> Result<(Node, Option<Node>), ParseError> {
        self.skip_ws();
        if self.at_terminator() {
            return Err(ParseError::Syntax);
        }
        if self.peek() == Some('(') {
            let block = self.parse_block()?;
            self.skip_ws();
            let kw = self.peek_keyword();
            if allow_else && kw == "else" {
                self.consume(4);
                self.skip_ws();
                let otherwise = self.parse_seq(None)?;
                return Ok((block, Some(otherwise)));
            }
            return Ok((self.parse_seq(Some(block))?, None));
        }
        Ok((self.parse_seq(None)?, None))
    }

    fn parse_for(&mut self) -> Result<Node, ParseError> {
        self.consume(3);
        let mut kind = ForKind::Files;
        let mut options = String::new();
        loop {
            self.skip_ws();
            match self.peek_keyword().as_str() {
                w if self.dos && w.starts_with('/') => return Err(ParseError::Syntax),
                "/d" => {
                    kind = ForKind::Dirs;
                    self.consume(2);
                }
                "/l" => {
                    kind = ForKind::Numeric;
                    self.consume(2);
                }
                "/r" => {
                    kind = ForKind::Recursive;
                    self.consume(2);
                    self.skip_ws();
                    if self.peek() != Some('%') {
                        options = self.read_word();
                    }
                }
                "/f" => {
                    kind = ForKind::Lines;
                    self.consume(2);
                    self.skip_ws();
                    if self.peek() == Some('"') {
                        options = self.read_word().trim_matches('"').to_string();
                    }
                }
                _ => break,
            }
        }
        self.skip_ws();
        if self.peek() != Some('%') {
            return Err(ParseError::Unexpected(self.peek_word().unwrap_or_default()));
        }
        self.consume(1);
        if self.peek() == Some('%') {
            self.consume(1);
        }
        let var = self.peek().ok_or(ParseError::Syntax)?;
        self.consume(1);
        self.skip_ws();
        if self.peek_keyword() != "in" {
            return Err(ParseError::Unexpected(self.peek_word().unwrap_or_else(|| "newline".into())));
        }
        self.consume(2);
        self.skip_ws();
        if self.peek() != Some('(') {
            return Err(ParseError::Unexpected(self.peek_word().unwrap_or_default()));
        }
        self.consume(1);
        let mut set = String::new();
        let mut in_quote = false;
        loop {
            match self.peek() {
                None => return Err(ParseError::Incomplete),
                Some('"') => {
                    in_quote = !in_quote;
                    set.push('"');
                }
                Some('^') if !in_quote => {
                    self.consume(1);
                    if let Some(next) = self.peek() {
                        set.push(next);
                    }
                }
                Some(')') if !in_quote => {
                    self.consume(1);
                    break;
                }
                Some('\n') => set.push(' '),
                Some(ch) => set.push(ch),
            }
            self.consume(1);
        }
        self.skip_ws();
        if self.peek_keyword() != "do" {
            return Err(ParseError::Unexpected(self.peek_word().unwrap_or_else(|| "newline".into())));
        }
        self.consume(2);
        if self.dos {
            self.skip_ws();
            if self.peek_keyword() == "for" {
                return Err(ParseError::Message("FOR cannot be nested".into()));
            }
            let body = self.parse_seq(None)?;
            return Ok(Node::For(Box::new(ForNode { kind, var, set, options, body })));
        }
        let (body, _) = self.parse_body(false)?;
        Ok(Node::For(Box::new(ForNode { kind, var, set, options, body })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple(text: &str) -> Node {
        Node::Simple(Simple { text: text.into(), redirs: vec![], quiet: false })
    }

    fn parse(text: &str) -> Node {
        parse_line(text).unwrap().node
    }

    #[test]
    fn operators_bind_pipe_then_and_or_then_ampersand() {
        let n = parse("a | b && c & d");
        let expected = Node::Seq(
            Box::new(Node::And(
                Box::new(Node::Pipe(Box::new(simple("a ")), Box::new(simple("b ")))),
                Box::new(simple("c ")),
            )),
            Box::new(simple("d")),
        );
        assert_eq!(n, expected);
    }

    #[test]
    fn command_com_has_no_numbered_handles() {
        // MS-DOS 6.22 echoes the digit (recorded through the QEMU oracle).
        let Node::Simple(s) = parse_line_as("echo 1>con", true).unwrap().node else { panic!() };
        assert_eq!(s.text, "echo 1");
        assert_eq!(s.redirs, vec![Redir { fd: 1, kind: RedirKind::Out { target: "con".into(), append: false } }]);
    }

    #[test]
    fn carets_escape_and_quotes_protect() {
        assert_eq!(parse("echo ^& \"a&b\" ^^"), simple("echo & \"a&b\" ^"));
    }

    #[test]
    fn redirections_leave_the_command_text() {
        // The blank between the two redirections is dropped (recorded from cmd.exe).
        let Node::Simple(s) = parse("echo hi >out.txt 2>&1") else { panic!() };
        assert_eq!(s.text, "echo hi ");
        assert_eq!(
            s.redirs,
            vec![
                Redir { fd: 1, kind: RedirKind::Out { target: "out.txt".into(), append: false } },
                Redir { fd: 2, kind: RedirKind::Dup(1) },
            ]
        );
    }

    #[test]
    fn a_digit_is_a_handle_only_at_the_start_of_a_token() {
        let Node::Simple(s) = parse("echo test1>o.txt") else { panic!() };
        assert_eq!(s.text, "echo test1");
        assert_eq!(s.redirs[0].fd, 1);
    }

    #[test]
    fn an_open_block_asks_for_more_lines() {
        assert_eq!(parse_line("if 1==1 ("), Err(ParseError::Incomplete));
        let n = parse("(\necho a\necho b\n)");
        assert_eq!(n, Node::Block { body: vec![simple("echo a"), simple("echo b")], redirs: vec![] });
    }

    #[test]
    fn a_closing_parenthesis_is_literal_outside_a_block() {
        assert_eq!(parse("echo (hi)"), simple("echo (hi)"));
        let n = parse("(echo (hi)");
        assert_eq!(n, Node::Block { body: vec![simple("echo (hi")], redirs: vec![] });
    }

    #[test]
    fn rem_swallows_its_operators() {
        assert_eq!(parse("rem a & echo b"), Node::Rem("rem a & echo b".into()));
        assert_eq!(parse_line("(rem x)"), Err(ParseError::Incomplete));
    }

    #[test]
    fn if_body_is_greedy_and_else_follows_a_block() {
        let Node::If(i) = parse("if 1==2 (echo a) & echo b") else { panic!() };
        assert!(matches!(i.then, Node::Seq(..)));
        let Node::If(i) = parse("if 1==1 echo x else echo y") else { panic!() };
        assert_eq!(i.then, simple("echo x else echo y"));
        let Node::If(i) = parse("if /i not \"%a%\"==\"b c\" (echo 1) else echo 2 & echo 3") else { panic!() };
        assert!(i.negate && i.ignore_case);
        assert_eq!(i.cond, Cond::Compare { lhs: "\"%a%\"".into(), op: CmpOp::Eq, rhs: "\"b c\"".into() });
        assert!(matches!(i.otherwise, Some(Node::Seq(..))));
    }

    #[test]
    fn if_conditions() {
        let Node::If(i) = parse("if exist \"a b.txt\" echo y") else { panic!() };
        assert_eq!(i.cond, Cond::Exist("\"a b.txt\"".into()));
        let Node::If(i) = parse("if %n% GEQ 10 echo y") else { panic!() };
        assert_eq!(i.cond, Cond::Compare { lhs: "%n%".into(), op: CmpOp::Geq, rhs: "10".into() });
        assert_eq!(parse_line("if 1 ZZZ 2 echo"), Err(ParseError::Unexpected("ZZZ".into())));
    }

    #[test]
    fn for_forms() {
        let Node::For(f) = parse("for /f \"tokens=1,2 delims=,\" %a in ('dir ^| sort') do echo %a") else { panic!() };
        assert_eq!(f.kind, ForKind::Lines);
        assert_eq!(f.options, "tokens=1,2 delims=,");
        assert_eq!(f.var, 'a');
        assert_eq!(f.set, "'dir | sort'");
        let Node::For(f) = parse("for /r \"C:\\x\" %f in (*.txt) do (echo %f)") else { panic!() };
        assert_eq!((f.kind, f.options.as_str()), (ForKind::Recursive, "\"C:\\x\""));
        let Node::For(f) = parse("for %i in (1 2) do echo %i & echo after") else { panic!() };
        assert!(matches!(f.body, Node::Seq(..)));
    }

    #[test]
    fn labels_and_at_are_quiet() {
        assert!(parse_line(":label").unwrap().quiet);
        assert!(parse_line("@echo off").unwrap().quiet);
        assert!(!parse_line("echo on").unwrap().quiet);
    }

    #[test]
    fn command_name_splitting() {
        let internal = |s: &str| ["echo", "cd", "dir"].contains(&s.to_lowercase().as_str());
        assert_eq!(split_command("echo.hello", internal), ("echo", ".hello"));
        assert_eq!(split_command("cd..", internal), ("cd", ".."));
        assert_eq!(split_command("dir/w", internal), ("dir", "/w"));
        assert_eq!(split_command("  echo hi", internal), ("echo", " hi"));
        assert_eq!(split_command("\"my prog\" a", internal), ("\"my prog\"", " a"));
        assert_eq!(split_command("ls.exe -l", internal), ("ls.exe", " -l"));
    }
}
