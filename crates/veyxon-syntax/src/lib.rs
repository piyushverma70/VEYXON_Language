pub mod ast;
pub mod desugar;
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

/// Tokenize a `.vy` source string.
pub fn tokenize(file: &str, source: &str) -> Result<Vec<Token>, Vec<Diagnostic>> {
    Lexer::new(file, source).tokenize()
}

/// Tokenize and parse a `.vy` source string into an AST.
pub fn parse(file: &str, source: &str) -> Result<Program, Vec<Diagnostic>> {
    let tokens = tokenize(file, source)?;
    Parser::new(file, tokens).parse()
}
