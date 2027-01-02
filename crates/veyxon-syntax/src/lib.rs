pub mod ast;
pub mod desugar;
pub mod fmt;
pub mod lexer;
pub mod loader;
pub mod parser;
pub mod token;

use veyxon_diag::Diagnostic;

pub use ast::{BinOp, Expr, ForTarget, Param, Program, Stmt, StringPart, TypeAnnotation, UnaryOp};
pub use lexer::Lexer;
pub use loader::{load_project, LoadedProject};
pub use parser::Parser;
pub use token::{Token, TokenKind};

/// Tokenize a `.ve` source string.
pub fn tokenize(file: &str, source: &str) -> Result<Vec<Token>, Vec<Diagnostic>> {
    Lexer::new(file, source).tokenize()
}

/// Tokenize and parse a `.ve` source string into an AST.
pub fn parse(file: &str, source: &str) -> Result<Program, Vec<Diagnostic>> {
    let tokens = tokenize(file, source)?;
    Parser::new(file, tokens).parse()
}

/// Format `.ve` source (v1.3 formatter).
pub fn format_source(file: &str, source: &str) -> Result<String, Vec<Diagnostic>> {
    fmt::format_source(file, source)
}

/// Compact canonical form (v1.4, token-efficient for AI).
pub fn format_source_compact(file: &str, source: &str) -> Result<String, Vec<Diagnostic>> {
    fmt::format_source_compact(file, source)
}
