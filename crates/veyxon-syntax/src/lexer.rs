use veyxon_diag::{Diagnostic, Span};

use crate::token::{Token, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LexMode {
    Normal,
    InterpExpr,
}

pub struct Lexer {
    file: String,
    chars: Vec<char>,
    pos: usize,
    line: usize,
    col: usize,
    mode_stack: Vec<LexMode>,
    tokens: Vec<Token>,
    diagnostics: Vec<Diagnostic>,
}

impl Lexer {
    pub fn new(file: impl Into<String>, source: &str) -> Self {
        // Accept a leading UTF-8 byte-order mark (U+FEFF): several
        // Windows editors/tools (e.g. PowerShell 5.1 `Set-Content
        // -Encoding utf8`) write one, and beginners should not hit a
        // lexer error for it. Stripping here covers every entry point
        // (check/run/vm/build/LSP), since all tokenize through Lexer.
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        Self {
            file: file.into(),
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            col: 1,
            mode_stack: vec![LexMode::Normal],
            tokens: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn tokenize(mut self) -> Result<Vec<Token>, Vec<Diagnostic>> {
        while let Some(ch) = self.peek() {
            match ch {
                ' ' | '\t' => {
                    self.advance();
                }
                '\r' => {
                    let span = self.here(1);
                    self.advance();
                    if self.peek() == Some('\n') {
                        self.advance();
                    }
                    self.line += 1;
                    self.col = 1;
                    self.push_newline(span);
                }
                '\n' => {
                    let span = self.here(1);
                    self.pos += 1;
                    self.line += 1;
                    self.col = 1;
                    self.push_newline(span);
                }
                '#' => {
                    if self.peek_next() == Some('=') {
                        // Block comment: #= ... =# (may span lines, may nest).
                        let start = (self.line, self.col);
                        self.advance(); // '#'
                        self.advance(); // '='
                        let mut depth = 1usize;
                        let mut saw_newline = false;
                        while depth > 0 {
                            match self.peek() {
                                None => {
                                    self.diagnostics.push(Diagnostic::error(
                                        "L007",
                                        self.file.clone(),
                                        Span::new(start.0, start.1, 2),
                                        "Unclosed block comment '#='.",
                                        "Add a closing '=#' to end the comment.",
                                    ));
                                    break;
                                }
                                Some('#') if self.peek_next() == Some('=') => {
                                    self.advance();
                                    self.advance();
                                    depth += 1;
                                }
                                Some('=') if self.peek_next() == Some('#') => {
                                    self.advance();
                                    self.advance();
                                    depth -= 1;
                                }
                                Some('\n') => {
                                    self.pos += 1;
                                    self.line += 1;
                                    self.col = 1;
                                    saw_newline = true;
                                }
                                Some('\r') => {
                                    self.advance();
                                    if self.peek() == Some('\n') {
                                        self.pos += 1;
                                    }
                                    self.line += 1;
                                    self.col = 1;
                                    saw_newline = true;
                                }
                                Some(_) => {
                                    self.advance();
                                }
                            }
                        }
                        if saw_newline {
                            // Keep statement separation across the comment.
                            let span = Span::new(start.0, start.1, 2);
                            self.push_newline(span);
                        }
                    } else {
                        while let Some(c) = self.peek() {
                            if c == '\n' || c == '\r' {
                                break;
                            }
                            self.advance();
                        }
                    }
                }
                '"' => self.lex_string(),
                '}' if self.current_mode() == LexMode::InterpExpr => {
                    let span = self.here(1);
                    self.advance();
                    self.mode_stack.pop();
                    self.tokens.push(Token::new(TokenKind::InterpEnd, span));
                    self.continue_interpolated_string();
                }
                '+' => self.single(TokenKind::Plus),
                '-' => {
                    let start = (self.line, self.col);
                    self.advance();
                    if self.peek() == Some('>') {
                        self.advance();
                        self.tokens
                            .push(Token::new(TokenKind::Arrow, Span::new(start.0, start.1, 2)));
                    } else {
                        self.tokens
                            .push(Token::new(TokenKind::Minus, Span::new(start.0, start.1, 1)));
                    }
                }
                '*' => self.single(TokenKind::Star),
                '/' => self.single(TokenKind::Slash),
                '%' => self.single(TokenKind::Percent),
                '(' => self.single(TokenKind::LParen),
                ')' => self.single(TokenKind::RParen),
                '[' => self.single(TokenKind::LBracket),
                ']' => self.single(TokenKind::RBracket),
                ',' => self.single(TokenKind::Comma),
                ':' => self.single(TokenKind::Colon),
                '.' => {
                    let start = (self.line, self.col);
                    self.advance();
                    if self.peek() == Some('.') {
                        self.advance();
                        if self.peek() == Some('=') {
                            self.advance();
                            self.tokens.push(Token::new(
                                TokenKind::DotDotEq,
                                Span::new(start.0, start.1, 3),
                            ));
                        } else {
                            self.tokens.push(Token::new(
                                TokenKind::DotDot,
                                Span::new(start.0, start.1, 2),
                            ));
                        }
                    } else {
                        self.tokens
                            .push(Token::new(TokenKind::Dot, Span::new(start.0, start.1, 1)));
                    }
                }
                '=' => {
                    let start = (self.line, self.col);
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.tokens
                            .push(Token::new(TokenKind::EqEq, Span::new(start.0, start.1, 2)));
                    } else {
                        self.tokens
                            .push(Token::new(TokenKind::Eq, Span::new(start.0, start.1, 1)));
                    }
                }
                '!' => {
                    let start = (self.line, self.col);
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.tokens
                            .push(Token::new(TokenKind::NotEq, Span::new(start.0, start.1, 2)));
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            "L001",
                            self.file.clone(),
                            Span::new(start.0, start.1, 1),
                            "Unexpected character '!'.",
                            "Use '!=' to compare inequality.",
                        ));
                    }
                }
                '<' => {
                    let start = (self.line, self.col);
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.tokens
                            .push(Token::new(TokenKind::LtEq, Span::new(start.0, start.1, 2)));
                    } else {
                        self.tokens
                            .push(Token::new(TokenKind::Lt, Span::new(start.0, start.1, 1)));
                    }
                }
                '>' => {
                    let start = (self.line, self.col);
                    self.advance();
                    if self.peek() == Some('=') {
                        self.advance();
                        self.tokens
                            .push(Token::new(TokenKind::GtEq, Span::new(start.0, start.1, 2)));
                    } else {
                        self.tokens
                            .push(Token::new(TokenKind::Gt, Span::new(start.0, start.1, 1)));
                    }
                }
                c if c.is_ascii_digit() => self.lex_number(),
                c if is_ident_start(c) => self.lex_ident_or_keyword(),
                other => {
                    let span = self.here(1);
                    self.advance();
                    self.diagnostics.push(Diagnostic::error(
                        "L002",
                        self.file.clone(),
                        span,
                        format!("Unexpected character '{}'.", other),
                        "Remove this character or check for a typo.",
                    ));
                }
            }
        }

        if self.current_mode() == LexMode::InterpExpr {
            let span = self.here(1);
            self.diagnostics.push(Diagnostic::error(
                "L005",
                self.file.clone(),
                span,
                "Unclosed string interpolation '{'.",
                "Add a closing '}' inside the string, for example: \"Hello, {name}\".",
            ));
        }

        self.tokens.push(Token::new(
            TokenKind::Eof,
            Span::new(self.line, self.col, 1),
        ));

        if self.diagnostics.is_empty() {
            Ok(self.tokens)
        } else {
            Err(self.diagnostics)
        }
    }

    fn current_mode(&self) -> LexMode {
        *self.mode_stack.last().unwrap_or(&LexMode::Normal)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        self.col += 1;
        Some(ch)
    }

    fn here(&self, len: usize) -> Span {
        Span::new(self.line, self.col, len)
    }

    fn single(&mut self, kind: TokenKind) {
        let span = self.here(1);
        self.advance();
        self.tokens.push(Token::new(kind, span));
    }

    fn push_newline(&mut self, span: Span) {
        if !matches!(
            self.tokens.last().map(|t| &t.kind),
            Some(TokenKind::Newline)
        ) {
            self.tokens.push(Token::new(TokenKind::Newline, span));
        }
    }

    fn lex_ident_or_keyword(&mut self) {
        let start = (self.line, self.col);
        let mut word = String::new();
        while let Some(c) = self.peek() {
            if is_ident_continue(c) {
                word.push(c);
                self.advance();
            } else {
                break;
            }
        }
        let span = Span::new(start.0, start.1, word.chars().count());
        let kind = TokenKind::from_keyword(&word).unwrap_or(TokenKind::Ident(word));
        self.tokens.push(Token::new(kind, span));
    }

    fn lex_number(&mut self) {
        let start = (self.line, self.col);
        let mut lexeme = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                lexeme.push(c);
                self.advance();
            } else {
                break;
            }
        }

        let mut is_float = false;
        if self.peek() == Some('.') && self.peek_next().is_some_and(|c| c.is_ascii_digit()) {
            is_float = true;
            lexeme.push('.');
            self.advance();
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() {
                    lexeme.push(c);
                    self.advance();
                } else {
                    break;
                }
            }
        } else if self.peek() == Some('.') && self.peek_next() != Some('.') {
            let dot_span = self.here(1);
            self.advance();
            self.diagnostics.push(Diagnostic::error(
                "L003",
                self.file.clone(),
                dot_span,
                "Decimal number is missing digits after '.'.",
                "Add digits after the decimal point (e.g., 3.14) or remove the '.' for an integer.",
            ));
        }

        let span = Span::new(start.0, start.1, lexeme.chars().count());
        let kind = if is_float {
            TokenKind::FloatLit(lexeme)
        } else {
            TokenKind::IntLit(lexeme)
        };
        self.tokens.push(Token::new(kind, span));
    }

    fn lex_string(&mut self) {
        let start = (self.line, self.col);
        self.advance(); // opening '"'
        let mut text = String::new();
        let text_start = (self.line, self.col);

        while let Some(ch) = self.peek() {
            match ch {
                '"' => {
                    let end_span = Span::new(start.0, start.1, text.chars().count() + 2);
                    self.advance();
                    self.tokens
                        .push(Token::new(TokenKind::StringLit(text), end_span));
                    return;
                }
                '{' => {
                    let open_span = Span::new(start.0, start.1, 1);
                    self.tokens
                        .push(Token::new(TokenKind::StringStart, open_span));
                    if !text.is_empty() {
                        let t_span = Span::new(text_start.0, text_start.1, text.chars().count());
                        self.tokens
                            .push(Token::new(TokenKind::StringText(text), t_span));
                    }
                    let interp_span = self.here(1);
                    self.advance();
                    self.mode_stack.push(LexMode::InterpExpr);
                    self.tokens
                        .push(Token::new(TokenKind::InterpStart, interp_span));
                    return;
                }
                '\\' => {
                    if let Some(escaped) = self.lex_escape() {
                        text.push(escaped);
                    }
                }
                '\n' | '\r' => {
                    self.diagnostics.push(Diagnostic::error(
                        "L004",
                        self.file.clone(),
                        Span::new(start.0, start.1, 1),
                        "String literal was not closed before the end of the line.",
                        "Add a closing '\"' at the end of the string.",
                    ));
                    return;
                }
                c => {
                    text.push(c);
                    self.advance();
                }
            }
        }

        self.diagnostics.push(Diagnostic::error(
            "L004",
            self.file.clone(),
            Span::new(start.0, start.1, 1),
            "String literal was not closed before the end of the file.",
            "Add a closing '\"' to finish the string.",
        ));
    }

    fn continue_interpolated_string(&mut self) {
        let start = (self.line, self.col);
        let mut text = String::new();

        while let Some(ch) = self.peek() {
            match ch {
                '"' => {
                    if !text.is_empty() {
                        let t_span = Span::new(start.0, start.1, text.chars().count());
                        self.tokens
                            .push(Token::new(TokenKind::StringText(text), t_span));
                    }
                    let end_span = self.here(1);
                    self.advance();
                    self.tokens.push(Token::new(TokenKind::StringEnd, end_span));
                    return;
                }
                '{' => {
                    if !text.is_empty() {
                        let t_span = Span::new(start.0, start.1, text.chars().count());
                        self.tokens
                            .push(Token::new(TokenKind::StringText(text), t_span));
                    }
                    let interp_span = self.here(1);
                    self.advance();
                    self.mode_stack.push(LexMode::InterpExpr);
                    self.tokens
                        .push(Token::new(TokenKind::InterpStart, interp_span));
                    return;
                }
                '\\' => {
                    if let Some(escaped) = self.lex_escape() {
                        text.push(escaped);
                    }
                }
                '\n' | '\r' => {
                    self.diagnostics.push(Diagnostic::error(
                        "L004",
                        self.file.clone(),
                        Span::new(start.0, start.1, 1),
                        "Interpolated string was not closed before the end of the line.",
                        "Add a closing '\"' after the interpolation.",
                    ));
                    return;
                }
                c => {
                    text.push(c);
                    self.advance();
                }
            }
        }

        self.diagnostics.push(Diagnostic::error(
            "L004",
            self.file.clone(),
            Span::new(start.0, start.1, 1),
            "Interpolated string was not closed before the end of the file.",
            "Add a closing '\"' to finish the string.",
        ));
    }

    fn lex_escape(&mut self) -> Option<char> {
        let esc_span = self.here(1);
        self.advance(); // '\'
        match self.advance() {
            Some('"') => Some('"'),
            Some('\\') => Some('\\'),
            Some('n') => Some('\n'),
            Some('t') => Some('\t'),
            Some('r') => Some('\r'),
            Some('{') => Some('{'),
            Some('}') => Some('}'),
            Some(other) => {
                self.diagnostics.push(Diagnostic::error(
                    "L006",
                    self.file.clone(),
                    Span::new(esc_span.line, esc_span.column, 2),
                    format!("Unknown escape sequence '\\{}'.", other),
                    "Use one of: \\n, \\t, \\r, \\\", \\\\, \\{, or \\}.",
                ));
                None
            }
            None => {
                self.diagnostics.push(Diagnostic::error(
                    "L006",
                    self.file.clone(),
                    esc_span,
                    "Trailing backslash at end of file inside string.",
                    "Remove the trailing '\\' or complete the escape sequence.",
                ));
                None
            }
        }
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
