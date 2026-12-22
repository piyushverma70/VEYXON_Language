use veyxon_diag::Span;

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Identifiers and keywords
    Ident(String),
    Show,
    If,
    Else,
    End,
    Repeat,
    Times,
    While,
    For,
    In,
    Break,
    Continue,
    Function,
    Return,
    Var,
    Use,
    True,
    False,
    And,
    Or,
    Not,

    // Literals
    IntLit(String),
    FloatLit(String),
    StringLit(String),

    // String interpolation markers
    StringStart,
    StringText(String),
    InterpStart,
    InterpEnd,
    StringEnd,

    // Arithmetic operators
    Plus,
    Minus,
    Star,
    Slash,
    Percent,

    // Comparison & assignment operators
    Eq,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,

    // Punctuation
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Colon,
    Dot,
    DotDot,
    DotDotEq,
    Arrow,

    // Structure
    Newline,
    Eof,
}

impl TokenKind {
    pub fn from_keyword(word: &str) -> Option<Self> {
        match word {
            "show" => Some(Self::Show),
            "if" => Some(Self::If),
            "else" => Some(Self::Else),
            "end" => Some(Self::End),
            "repeat" => Some(Self::Repeat),
            "times" => Some(Self::Times),
            "while" => Some(Self::While),
            "for" => Some(Self::For),
            "in" => Some(Self::In),
            "break" => Some(Self::Break),
            "continue" => Some(Self::Continue),
            "function" => Some(Self::Function),
            "return" => Some(Self::Return),
            "var" => Some(Self::Var),
            "use" => Some(Self::Use),
            "true" => Some(Self::True),
            "false" => Some(Self::False),
            "and" => Some(Self::And),
            "or" => Some(Self::Or),
            "not" => Some(Self::Not),
            _ => None,
        }
    }

    pub fn describe(&self) -> &'static str {
        match self {
            Self::Ident(_) => "an identifier",
            Self::Show => "'show'",
            Self::If => "'if'",
            Self::Else => "'else'",
            Self::End => "'end'",
            Self::Repeat => "'repeat'",
            Self::Times => "'times'",
            Self::While => "'while'",
            Self::For => "'for'",
            Self::In => "'in'",
            Self::Break => "'break'",
            Self::Continue => "'continue'",
            Self::Function => "'function'",
            Self::Return => "'return'",
            Self::Var => "'var'",
            Self::Use => "'use'",
            Self::True => "'true'",
            Self::False => "'false'",
            Self::And => "'and'",
            Self::Or => "'or'",
            Self::Not => "'not'",
            Self::IntLit(_) => "an integer",
            Self::FloatLit(_) => "a decimal number",
            Self::StringLit(_) => "a string",
            Self::StringStart => "the start of a string",
            Self::StringText(_) => "string text",
            Self::InterpStart => "'{'",
            Self::InterpEnd => "'}'",
            Self::StringEnd => "the end of a string",
            Self::Plus => "'+'",
            Self::Minus => "'-'",
            Self::Star => "'*'",
            Self::Slash => "'/'",
            Self::Percent => "'%'",
            Self::Eq => "'='",
            Self::EqEq => "'=='",
            Self::NotEq => "'!='",
            Self::Lt => "'<'",
            Self::LtEq => "'<='",
            Self::Gt => "'>'",
            Self::GtEq => "'>='",
            Self::LParen => "'('",
            Self::RParen => "')'",
            Self::LBracket => "'['",
            Self::RBracket => "']'",
            Self::Comma => "','",
            Self::Colon => "':'",
            Self::Dot => "'.'",
            Self::DotDot => "'..'",
            Self::DotDotEq => "'..='",
            Self::Arrow => "'->'",
            Self::Newline => "a new line",
            Self::Eof => "the end of the file",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }
}
