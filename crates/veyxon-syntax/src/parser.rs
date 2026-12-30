use veyxon_diag::{Diagnostic, Span};

use crate::ast::{
    BinOp, Expr, ForTarget, Param, Program, Stmt, StringPart, TypeAnnotation, UnaryOp,
};
use crate::token::{Token, TokenKind};

pub struct Parser {
    file: String,
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
}

impl Parser {
    pub fn new(file: impl Into<String>, tokens: Vec<Token>) -> Self {
        Self {
            file: file.into(),
            tokens,
            pos: 0,
            diagnostics: Vec::new(),
        }
    }

    pub fn parse(self) -> Result<Program, Vec<Diagnostic>> {
        let file = self.file.clone();
        let program = self.parse_raw()?;
        crate::desugar::desugar(&file, program)
    }

    /// Parse without the desugar pass (formatter needs the surface AST).
    pub fn parse_raw(mut self) -> Result<Program, Vec<Diagnostic>> {
        let mut statements = Vec::new();
        self.skip_newlines();

        while !self.is_eof() {
            if let Some(stmt) = self.parse_statement() {
                statements.push(stmt);
            } else {
                self.synchronize();
            }
            self.skip_newlines();
        }

        if self.diagnostics.is_empty() {
            Ok(Program { statements })
        } else {
            Err(self.diagnostics)
        }
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("token stream always has Eof"))
    }

    fn peek_at(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().expect("token stream always has Eof"))
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if !matches!(tok.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        tok
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek().kind, TokenKind::Newline) {
            self.advance();
        }
    }

    fn error(
        &mut self,
        code: &'static str,
        span: Span,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) {
        self.diagnostics.push(Diagnostic::error(
            code,
            self.file.clone(),
            span,
            message,
            hint,
        ));
    }

    fn expect_stmt_end(&mut self, context: &str) {
        match self.peek().kind {
            TokenKind::Newline => {
                self.advance();
            }
            TokenKind::Eof | TokenKind::End | TokenKind::Else => {}
            _ => {
                let tok = self.peek().clone();
                self.error(
                    "P002",
                    tok.span,
                    format!("Unexpected {} after {}.", tok.kind.describe(), context),
                    "Put each statement on its own line.",
                );
                self.synchronize();
            }
        }
    }

    fn synchronize(&mut self) {
        while !self.is_eof() {
            if matches!(self.peek().kind, TokenKind::Newline) {
                self.advance();
                return;
            }
            if matches!(
                self.peek().kind,
                TokenKind::End
                    | TokenKind::Else
                    | TokenKind::Show
                    | TokenKind::If
                    | TokenKind::Repeat
                    | TokenKind::While
                    | TokenKind::For
                    | TokenKind::Break
                    | TokenKind::Continue
                    | TokenKind::Function
                    | TokenKind::Return
                    | TokenKind::Var
                    | TokenKind::Use
            ) {
                return;
            }
            self.advance();
        }
    }

    fn parse_statement(&mut self) -> Option<Stmt> {
        match self.peek().kind.clone() {
            TokenKind::Var => self.parse_var_decl(true),
            TokenKind::Use => self.parse_use(),
            TokenKind::Show => self.parse_show(),
            TokenKind::If => self.parse_if(),
            TokenKind::Repeat => self.parse_repeat(),
            TokenKind::While => self.parse_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Break => {
                let span = self.advance().span;
                self.expect_stmt_end("'break'");
                Some(Stmt::Break { span })
            }
            TokenKind::Continue => {
                let span = self.advance().span;
                self.expect_stmt_end("'continue'");
                Some(Stmt::Continue { span })
            }
            TokenKind::Function => self.parse_function(),
            TokenKind::Return => self.parse_return(),
            TokenKind::Ident(ref name)
                if name == "struct" && matches!(self.peek_at(1).kind, TokenKind::Ident(_)) =>
            {
                self.parse_struct()
            }
            TokenKind::Ident(ref name) if name == "import" => self.parse_import(),
            TokenKind::Ident(_) => {
                if matches!(self.peek_at(1).kind, TokenKind::Dot)
                    && matches!(self.peek_at(2).kind, TokenKind::Ident(_))
                    && matches!(self.peek_at(3).kind, TokenKind::Eq)
                {
                    let span = self.peek().span;
                    let target = match self.advance().kind {
                        TokenKind::Ident(n) => n,
                        _ => unreachable!(),
                    };
                    self.advance(); // '.'
                    let field = match self.advance().kind {
                        TokenKind::Ident(n) => n,
                        _ => unreachable!(),
                    };
                    self.advance(); // '='
                    let value = self.parse_expr()?;
                    self.expect_stmt_end("field assignment");
                    Some(Stmt::FieldAssign {
                        target,
                        field,
                        value,
                        span,
                    })
                } else if matches!(self.peek_at(1).kind, TokenKind::Eq | TokenKind::Colon) {
                    self.parse_var_decl(false)
                } else {
                    let span = self.peek().span;
                    let expr = self.parse_expr()?;
                    if matches!(self.peek().kind, TokenKind::Eq) {
                        let eq_span = self.advance().span;
                        let Expr::Index { target, index, .. } = expr else {
                            self.error(
                                "P023",
                                eq_span,
                                "Invalid assignment target.",
                                "Assign to a variable (x = ...) or list element (items[0] = ...).",
                            );
                            return None;
                        };
                        let Expr::Ident { name, .. } = *target else {
                            self.error(
                                "P023",
                                eq_span,
                                "Index assignment requires a list variable name on the left.",
                                "Assign to a list variable element like: numbers[0] = 25",
                            );
                            return None;
                        };
                        let value = self.parse_expr()?;
                        self.expect_stmt_end("index assignment");
                        return Some(Stmt::IndexAssign {
                            target: name,
                            index: *index,
                            value,
                            span,
                        });
                    }
                    self.expect_stmt_end("expression");
                    Some(Stmt::Expr { expr, span })
                }
            }
            TokenKind::End => {
                let tok = self.advance();
                self.error(
                    "P003",
                    tok.span,
                    "Unexpected 'end' without a matching 'if', 'repeat', or 'function'.",
                    "Remove this extra 'end' or check that the opening block keyword is present.",
                );
                None
            }
            TokenKind::Else => {
                let tok = self.advance();
                self.error(
                    "P004",
                    tok.span,
                    "Unexpected 'else' without a matching 'if'.",
                    "Use 'else' only inside an 'if ... end' block.",
                );
                None
            }
            _ => {
                let tok = self.peek().clone();
                self.error(
                    "P001",
                    tok.span,
                    format!("Unexpected {} at the start of a statement.", tok.kind.describe()),
                    "Start a statement with a variable name, 'var', 'show', 'if', 'repeat', 'function', or 'return'.",
                );
                self.advance();
                None
            }
        }
    }

    fn parse_var_decl(&mut self, mutable: bool) -> Option<Stmt> {
        let start_span = if mutable {
            self.advance().span // 'var'
        } else {
            self.peek().span
        };

        let name_tok = self.advance();
        let name = match name_tok.kind {
            TokenKind::Ident(n) => n,
            other => {
                self.error(
                    "P005",
                    name_tok.span,
                    format!(
                        "Expected a variable name after 'var', found {}.",
                        other.describe()
                    ),
                    "Write a name like: var age = 22",
                );
                return None;
            }
        };

        let ty = if matches!(self.peek().kind, TokenKind::Colon) {
            self.advance(); // ':'
            Some(self.parse_type_annotation("age: i32 = 22", "name: String = \"Piyush\"")?)
        } else {
            None
        };

        if !matches!(self.peek().kind, TokenKind::Eq) {
            let tok = self.peek().clone();
            self.error(
                "P007",
                tok.span,
                format!(
                    "Expected '=' to assign a value to '{}', found {}.",
                    name,
                    tok.kind.describe()
                ),
                format!("Assign a value with: {} = <value>", name),
            );
            return None;
        }
        self.advance(); // '='

        let value = self.parse_expr()?;
        self.expect_stmt_end("variable declaration");
        Some(Stmt::VarDecl {
            mutable,
            name,
            ty,
            value,
            span: start_span,
        })
    }

    /// v1.2 `import math` / `import helpers` / `import "helpers.ve"`.
    /// Namespaced module import; desugar rewrites `helpers.add()` calls.
    fn parse_import(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'import'
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::StringLit(p) => {
                self.advance();
                self.expect_stmt_end("'import' statement");
                Some(Stmt::Use { path: p, span })
            }
            TokenKind::Ident(module) => {
                self.advance();
                self.expect_stmt_end("'import' statement");
                Some(Stmt::Import { module, span })
            }
            other => {
                self.advance();
                self.error(
                    "P020",
                    tok.span,
                    format!(
                        "Expected a module name or path string after 'import', found {}.",
                        other.describe()
                    ),
                    "Write an import like 'import math' or 'import \"helpers.ve\"'.",
                );
                None
            }
        }
    }

    /// v1.2 struct:
    ///   struct Point
    ///       x: i32
    ///       y: i32
    ///       function sum(self)
    ///           return self.x + self.y
    ///       end
    ///   end
    fn parse_struct(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'struct'
        let name = match self.advance().kind {
            TokenKind::Ident(n) => n,
            _ => return None,
        };
        self.expect_stmt_end("'struct' declaration");
        self.skip_newlines();
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while !self.is_eof() && !matches!(self.peek().kind, TokenKind::End) {
            if matches!(self.peek().kind, TokenKind::Function) {
                if let Some(m) = self.parse_function() {
                    methods.push(m);
                } else {
                    self.synchronize();
                }
            } else if matches!(self.peek().kind, TokenKind::Ident(_))
                && matches!(self.peek_at(1).kind, TokenKind::Colon)
            {
                let f_tok = self.advance();
                let f_name = match f_tok.kind {
                    TokenKind::Ident(n) => n,
                    _ => unreachable!(),
                };
                self.advance(); // ':'
                let ty = self.parse_type_annotation("x: i32", "name: String")?;
                fields.push(Param {
                    name: f_name,
                    ty: Some(ty),
                    span: f_tok.span,
                });
                self.expect_stmt_end("struct field");
            } else {
                let tok = self.peek().clone();
                self.error(
                    "P027",
                    tok.span,
                    format!(
                        "Expected a field (name: type) or method (function ...) inside 'struct {}', found {}.",
                        name,
                        tok.kind.describe()
                    ),
                    "Write fields like 'x: i32' and methods like 'function sum(self) ... end'.",
                );
                self.synchronize();
            }
            self.skip_newlines();
        }
        if !self.consume_end(span, "'struct' block") {
            return None;
        }
        Some(Stmt::StructDecl {
            name,
            fields,
            methods,
            span,
        })
    }

    fn parse_use(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'use'
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::StringLit(p) => {
                self.advance();
                self.expect_stmt_end("'use' statement");
                Some(Stmt::Use { path: p, span })
            }
            TokenKind::Ident(module) => {
                self.advance();
                self.expect_stmt_end("'use' statement");
                Some(Stmt::UseStd { module, span })
            }
            TokenKind::StringStart => {
                self.advance();
                self.error(
                    "P020",
                    tok.span,
                    "Import path in 'use' cannot contain string interpolation.",
                    "Use a plain string literal (use \"math_utils.ve\") or module name (use math).",
                );
                None
            }
            other => {
                self.advance();
                self.error(
                    "P020",
                    tok.span,
                    format!(
                        "Expected a module name or path string after 'use', found {}.",
                        other.describe()
                    ),
                    "Write an import like 'use math' or 'use \"math_utils.ve\"'.",
                );
                None
            }
        }
    }

    fn parse_show(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'show'
        if matches!(self.peek().kind, TokenKind::Newline | TokenKind::Eof) {
            self.error(
                "P008",
                span,
                "'show' needs a value to display.",
                "Try: show \"Hello World\"",
            );
            return None;
        }
        let value = self.parse_expr()?;
        self.expect_stmt_end("'show' statement");
        Some(Stmt::Show { value, span })
    }

    fn parse_if(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'if'
        let condition = self.parse_expr()?;
        self.expect_stmt_end("'if' condition");
        self.skip_newlines();

        let mut then_body = Vec::new();
        let mut else_ifs = Vec::new();
        let mut else_body = None;

        while !self.is_eof() && !matches!(self.peek().kind, TokenKind::Else | TokenKind::End) {
            if let Some(stmt) = self.parse_statement() {
                then_body.push(stmt);
            } else {
                self.synchronize();
            }
            self.skip_newlines();
        }

        while matches!(self.peek().kind, TokenKind::Else) {
            self.advance(); // 'else'
            if matches!(self.peek().kind, TokenKind::If) {
                self.advance(); // 'if'
                let elif_cond = self.parse_expr()?;
                self.expect_stmt_end("'else if' condition");
                self.skip_newlines();

                let mut body = Vec::new();
                while !self.is_eof()
                    && !matches!(self.peek().kind, TokenKind::Else | TokenKind::End)
                {
                    if let Some(stmt) = self.parse_statement() {
                        body.push(stmt);
                    } else {
                        self.synchronize();
                    }
                    self.skip_newlines();
                }
                else_ifs.push((elif_cond, body));
            } else {
                self.expect_stmt_end("'else'");
                self.skip_newlines();

                let mut body = Vec::new();
                while !self.is_eof() && !matches!(self.peek().kind, TokenKind::End) {
                    if let Some(stmt) = self.parse_statement() {
                        body.push(stmt);
                    } else {
                        self.synchronize();
                    }
                    self.skip_newlines();
                }
                else_body = Some(body);
                break;
            }
        }

        if !self.consume_end(span, "'if' block") {
            return None;
        }

        Some(Stmt::If {
            condition,
            then_body,
            else_ifs,
            else_body,
            span,
        })
    }

    fn parse_repeat(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'repeat'
        let count = self.parse_expr()?;

        if !matches!(self.peek().kind, TokenKind::Times) {
            let tok = self.peek().clone();
            self.error(
                "P010",
                tok.span,
                format!(
                    "Expected 'times' after repeat count, found {}.",
                    tok.kind.describe()
                ),
                "Write a repeat loop as: repeat 5 times ... end",
            );
            return None;
        }
        self.advance(); // 'times'
        self.expect_stmt_end("'repeat ... times'");
        self.skip_newlines();

        let mut body = Vec::new();
        while !self.is_eof() && !matches!(self.peek().kind, TokenKind::End) {
            if let Some(stmt) = self.parse_statement() {
                body.push(stmt);
            } else {
                self.synchronize();
            }
            self.skip_newlines();
        }

        if !self.consume_end(span, "'repeat' block") {
            return None;
        }

        Some(Stmt::Repeat { count, body, span })
    }

    fn parse_while(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'while'
        let condition = self.parse_expr()?;
        self.expect_stmt_end("'while' condition");
        self.skip_newlines();

        let mut body = Vec::new();
        while !self.is_eof() && !matches!(self.peek().kind, TokenKind::End) {
            if let Some(stmt) = self.parse_statement() {
                body.push(stmt);
            } else {
                self.synchronize();
            }
            self.skip_newlines();
        }

        if !self.consume_end(span, "'while' loop") {
            return None;
        }

        Some(Stmt::While {
            condition,
            body,
            span,
        })
    }

    fn parse_for(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'for'
        let var_tok = self.advance();
        let var_name = match var_tok.kind {
            TokenKind::Ident(n) => n,
            other => {
                self.error(
                    "P027",
                    var_tok.span,
                    format!(
                        "Expected a loop variable name after 'for', found {}.",
                        other.describe()
                    ),
                    "Write a loop like: for item in items ... end",
                );
                return None;
            }
        };

        if !matches!(self.peek().kind, TokenKind::In) {
            let next = self.peek().clone();
            self.error(
                "P028",
                next.span,
                format!(
                    "Expected 'in' after loop variable '{}', found {}.",
                    var_name,
                    next.kind.describe()
                ),
                format!("Write: for {} in <list-or-range> ... end", var_name),
            );
            return None;
        }
        self.advance(); // 'in'

        let start = self.parse_expr()?;
        let iter = if matches!(self.peek().kind, TokenKind::DotDot | TokenKind::DotDotEq) {
            let inclusive = matches!(self.peek().kind, TokenKind::DotDotEq);
            self.advance();
            let end = self.parse_expr()?;
            ForTarget::Range {
                start,
                end,
                inclusive,
            }
        } else {
            ForTarget::Expr(start)
        };

        self.expect_stmt_end("'for' header");
        self.skip_newlines();

        let mut body = Vec::new();
        while !self.is_eof() && !matches!(self.peek().kind, TokenKind::End) {
            if let Some(stmt) = self.parse_statement() {
                body.push(stmt);
            } else {
                self.synchronize();
            }
            self.skip_newlines();
        }

        if !self.consume_end(span, "'for' loop") {
            return None;
        }

        Some(Stmt::For {
            var_name,
            iter,
            body,
            span,
        })
    }

    fn parse_function(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'function'
        let name_tok = self.advance();
        let name = match name_tok.kind {
            TokenKind::Ident(n) => n,
            other => {
                self.error(
                    "P011",
                    name_tok.span,
                    format!(
                        "Expected a function name after 'function', found {}.",
                        other.describe()
                    ),
                    "Write a function like: function add(a, b) ... end",
                );
                return None;
            }
        };

        if !matches!(self.peek().kind, TokenKind::LParen) {
            let tok = self.peek().clone();
            self.error(
                "P012",
                tok.span,
                format!(
                    "Expected '(' after function name '{}', found {}.",
                    name,
                    tok.kind.describe()
                ),
                format!(
                    "Add parentheses after the function name: function {}()",
                    name
                ),
            );
            return None;
        }
        self.advance(); // '('

        let mut params = Vec::new();
        if !matches!(self.peek().kind, TokenKind::RParen) {
            loop {
                let p_tok = self.advance();
                let p_name = match p_tok.kind {
                    TokenKind::Ident(n) => n,
                    other => {
                        self.error(
                            "P013",
                            p_tok.span,
                            format!("Expected a parameter name, found {}.", other.describe()),
                            "List parameter names separated by commas, e.g., (a, b).",
                        );
                        return None;
                    }
                };
                let ty = if matches!(self.peek().kind, TokenKind::Colon) {
                    self.advance();
                    Some(self.parse_type_annotation("a: i32", "items: List<i32>")?)
                } else {
                    None
                };
                params.push(Param {
                    name: p_name,
                    ty,
                    span: p_tok.span,
                });

                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
        }

        if !matches!(self.peek().kind, TokenKind::RParen) {
            let tok = self.peek().clone();
            self.error(
                "P014",
                tok.span,
                format!(
                    "Expected ')' after parameter list, found {}.",
                    tok.kind.describe()
                ),
                "Close the parameter list with ')'.",
            );
            return None;
        }
        self.advance(); // ')'
        let return_ty = if matches!(self.peek().kind, TokenKind::Arrow) {
            self.advance(); // '->'
            Some(self.parse_type_annotation(
                "function add(a, b) -> i32",
                "function names() -> List<String>",
            )?)
        } else {
            None
        };
        self.expect_stmt_end("function signature");
        self.skip_newlines();

        let mut body = Vec::new();
        while !self.is_eof() && !matches!(self.peek().kind, TokenKind::End) {
            if let Some(stmt) = self.parse_statement() {
                body.push(stmt);
            } else {
                self.synchronize();
            }
            self.skip_newlines();
        }

        if !self.consume_end(span, "'function' block") {
            return None;
        }

        Some(Stmt::Function {
            name,
            params,
            return_ty,
            body,
            span,
        })
    }

    fn parse_return(&mut self) -> Option<Stmt> {
        let span = self.advance().span; // 'return'
        if matches!(
            self.peek().kind,
            TokenKind::Newline | TokenKind::Eof | TokenKind::End | TokenKind::Else
        ) {
            self.expect_stmt_end("'return'");
            return Some(Stmt::Return { value: None, span });
        }
        let value = self.parse_expr()?;
        self.expect_stmt_end("'return' statement");
        Some(Stmt::Return {
            value: Some(value),
            span,
        })
    }

    fn consume_end(&mut self, open_span: Span, block_name: &str) -> bool {
        if matches!(self.peek().kind, TokenKind::End) {
            self.advance();
            self.expect_stmt_end("'end'");
            true
        } else {
            let tok = self.peek().clone();
            self.error(
                "P009",
                tok.span,
                format!(
                    "Missing 'end' to close {} started at line {}.",
                    block_name, open_span.line
                ),
                format!("Add 'end' to close the {}.", block_name),
            );
            false
        }
    }

    // Expression precedence (lowest -> highest):
    //   or:         or (left-assoc)
    //   and:        and (left-assoc)
    //   comparison: == != < <= > >= (left-assoc)
    //   term:       + - (left-assoc)
    //   factor:     * / % (left-assoc)
    //   unary:      - not (right-assoc)
    //   primary:    literal | interpolated string | ident | call | (expr)
    fn parse_expr(&mut self) -> Option<Expr> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Option<Expr> {
        let mut left = self.parse_and()?;
        while matches!(self.peek().kind, TokenKind::Or) {
            let op_span = self.advance().span;
            let right = self.parse_and()?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinOp::Or,
                right: Box::new(right),
                span: op_span,
            };
        }
        Some(left)
    }

    fn parse_and(&mut self) -> Option<Expr> {
        let mut left = self.parse_comparison()?;
        while matches!(self.peek().kind, TokenKind::And) {
            let op_span = self.advance().span;
            let right = self.parse_comparison()?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinOp::And,
                right: Box::new(right),
                span: op_span,
            };
        }
        Some(left)
    }

    fn parse_comparison(&mut self) -> Option<Expr> {
        let mut left = self.parse_term()?;
        // v1.2: `expr is error` / `expr is not error`
        if matches!(&self.peek().kind, TokenKind::Ident(n) if n == "is") {
            let span = self.advance().span; // 'is'
            let negated = if matches!(self.peek().kind, TokenKind::Not) {
                self.advance();
                true
            } else {
                false
            };
            if matches!(&self.peek().kind, TokenKind::Ident(n) if n == "error") {
                self.advance();
                return Some(Expr::IsError {
                    expr: Box::new(left),
                    negated,
                    span,
                });
            }
            self.error(
                "P028",
                span,
                "Expected 'error' after 'is'.",
                "Check an error result like: if result is error",
            );
            return None;
        }
        loop {
            let op = match self.peek().kind {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::NotEq => BinOp::NotEq,
                TokenKind::Lt => BinOp::Lt,
                TokenKind::LtEq => BinOp::LtEq,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::GtEq => BinOp::GtEq,
                _ => break,
            };
            let op_span = self.advance().span;
            let right = self.parse_term()?;
            left = Expr::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
                span: op_span,
            };
        }
        Some(left)
    }

    fn parse_term(&mut self) -> Option<Expr> {
        let mut left = self.parse_factor()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            let op_span = self.advance().span;
            let right = self.parse_factor()?;
            left = Expr::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
                span: op_span,
            };
        }
        Some(left)
    }

    fn parse_factor(&mut self) -> Option<Expr> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Mod,
                _ => break,
            };
            let op_span = self.advance().span;
            let right = self.parse_unary()?;
            left = Expr::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
                span: op_span,
            };
        }
        Some(left)
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        if matches!(self.peek().kind, TokenKind::Minus) {
            let span = self.advance().span;
            let expr = self.parse_unary()?;
            // Fold the sign into integer literals so the i64 minimum
            // (-9223372036854775808) is representable: its magnitude alone
            // is out of i64 range.
            if let Expr::Int {
                value,
                span: lit_span,
            } = &expr
            {
                if !value.starts_with('-') {
                    return Some(Expr::Int {
                        value: format!("-{}", value),
                        span: *lit_span,
                    });
                }
            }
            return Some(Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(expr),
                span,
            });
        }
        if matches!(self.peek().kind, TokenKind::Not) {
            let span = self.advance().span;
            let expr = self.parse_unary()?;
            return Some(Expr::Unary {
                op: UnaryOp::Not,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_primary()
    }

    fn parse_type_annotation(&mut self, ex1: &str, ex2: &str) -> Option<TypeAnnotation> {
        let ty_tok = self.advance();
        let name = match ty_tok.kind {
            TokenKind::Ident(n) => n,
            other => {
                self.error(
                    "P006",
                    ty_tok.span,
                    format!(
                        "Expected a type name after ':', found {}.",
                        other.describe()
                    ),
                    format!("Write a type annotation such as '{}' or '{}'.", ex1, ex2),
                );
                return None;
            }
        };
        let mut type_args = Vec::new();
        if matches!(self.peek().kind, TokenKind::Lt) {
            self.advance(); // '<'
            loop {
                let inner = self.parse_type_annotation("List<i32>", "Map<String, i32>")?;
                type_args.push(inner);
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
            if !matches!(self.peek().kind, TokenKind::Gt) {
                let next = self.peek().clone();
                self.error(
                    "P024",
                    next.span,
                    format!(
                        "Expected '>' to close type argument, found {}.",
                        next.kind.describe()
                    ),
                    "Close generic type arguments with '>', e.g., List<i32> or Map<String, i32>.",
                );
                return None;
            }
            self.advance(); // '>'
        }
        Some(TypeAnnotation {
            name,
            type_args,
            span: ty_tok.span,
        })
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let mut expr = self.parse_atom()?;
        while matches!(self.peek().kind, TokenKind::LBracket) {
            let bracket_span = self.advance().span; // '['
            let index = self.parse_expr()?;
            if !matches!(self.peek().kind, TokenKind::RBracket) {
                let next = self.peek().clone();
                self.error(
                    "P025",
                    next.span,
                    format!(
                        "Expected ']' to close index expression, found {}.",
                        next.kind.describe()
                    ),
                    "Close the index with ']', e.g., numbers[0].",
                );
                return None;
            }
            self.advance(); // ']'
            expr = Expr::Index {
                target: Box::new(expr),
                index: Box::new(index),
                span: bracket_span,
            };
        }
        Some(expr)
    }

    fn parse_atom(&mut self) -> Option<Expr> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::LBracket => {
                self.advance(); // '['
                let mut elements = Vec::new();
                if !matches!(self.peek().kind, TokenKind::RBracket) {
                    loop {
                        elements.push(self.parse_expr()?);
                        if matches!(self.peek().kind, TokenKind::Comma) {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                }
                if !matches!(self.peek().kind, TokenKind::RBracket) {
                    let next = self.peek().clone();
                    self.error(
                        "P026",
                        next.span,
                        format!(
                            "Expected ']' to close list literal, found {}.",
                            next.kind.describe()
                        ),
                        "Separate elements with ',' and end the list with ']'.",
                    );
                    return None;
                }
                self.advance(); // ']'
                Some(Expr::List {
                    elements,
                    span: tok.span,
                })
            }
            TokenKind::True => {
                self.advance();
                Some(Expr::Bool {
                    value: true,
                    span: tok.span,
                })
            }
            TokenKind::False => {
                self.advance();
                Some(Expr::Bool {
                    value: false,
                    span: tok.span,
                })
            }
            TokenKind::IntLit(value) => {
                self.advance();
                Some(Expr::Int {
                    value,
                    span: tok.span,
                })
            }
            TokenKind::FloatLit(value) => {
                self.advance();
                Some(Expr::Float {
                    value,
                    span: tok.span,
                })
            }
            TokenKind::StringLit(value) => {
                self.advance();
                Some(Expr::String {
                    value,
                    span: tok.span,
                })
            }
            TokenKind::StringStart => self.parse_interpolated_string(),
            TokenKind::Ident(name)
                if name == "error"
                    && matches!(
                        self.peek_at(1).kind,
                        TokenKind::StringLit(_)
                            | TokenKind::StringStart
                            | TokenKind::Ident(_)
                            | TokenKind::LParen
                    ) =>
            {
                self.advance(); // 'error'
                let message = self.parse_unary()?;
                Some(Expr::ErrorValue {
                    message: Box::new(message),
                    span: tok.span,
                })
            }
            TokenKind::Ident(name) => {
                self.advance();
                // v1.2 field access: p.x (not a call)
                if matches!(self.peek().kind, TokenKind::Dot)
                    && matches!(self.peek_at(1).kind, TokenKind::Ident(_))
                    && !matches!(self.peek_at(2).kind, TokenKind::LParen)
                {
                    self.advance(); // '.'
                    let field = match self.advance().kind {
                        TokenKind::Ident(m) => m,
                        _ => unreachable!(),
                    };
                    return Some(Expr::Field {
                        target: Box::new(Expr::Ident {
                            name,
                            span: tok.span,
                        }),
                        field,
                        span: tok.span,
                    });
                }
                let callee = if matches!(self.peek().kind, TokenKind::Dot) {
                    self.advance(); // '.'
                    let member_tok = self.advance();
                    let member = match member_tok.kind {
                        TokenKind::Ident(m) => m,
                        other => {
                            self.error(
                                "P021",
                                member_tok.span,
                                format!(
                                    "Expected a function name after '{}.', found {}.",
                                    name,
                                    other.describe()
                                ),
                                format!("Write a module call like '{}.func()'.", name),
                            );
                            return None;
                        }
                    };
                    if !matches!(self.peek().kind, TokenKind::LParen) {
                        let next = self.peek().clone();
                        self.error(
                            "P022",
                            next.span,
                            format!(
                                "Expected '(' after '{}.{}', found {}.",
                                name,
                                member,
                                next.kind.describe()
                            ),
                            format!("Call the module function as '{}.{}(...)'.", name, member),
                        );
                        return None;
                    }
                    format!("{}.{}", name, member)
                } else {
                    name
                };

                if matches!(self.peek().kind, TokenKind::LParen) {
                    self.advance(); // '('
                    let mut args = Vec::new();
                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        loop {
                            args.push(self.parse_expr()?);
                            if matches!(self.peek().kind, TokenKind::Comma) {
                                self.advance();
                            } else {
                                break;
                            }
                        }
                    }
                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        let next = self.peek().clone();
                        self.error(
                            "P015",
                            next.span,
                            format!(
                                "Expected ')' to close call to '{}', found {}.",
                                callee,
                                next.kind.describe()
                            ),
                            format!("Add ')' after the arguments to '{}(...)'", callee),
                        );
                        return None;
                    }
                    self.advance(); // ')'
                    Some(Expr::Call {
                        callee,
                        args,
                        span: tok.span,
                    })
                } else {
                    Some(Expr::Ident {
                        name: callee,
                        span: tok.span,
                    })
                }
            }
            TokenKind::LParen => {
                self.advance(); // '('
                let expr = self.parse_expr()?;
                if !matches!(self.peek().kind, TokenKind::RParen) {
                    let next = self.peek().clone();
                    self.error(
                        "P016",
                        next.span,
                        format!(
                            "Expected ')' to close grouped expression, found {}.",
                            next.kind.describe()
                        ),
                        "Add a matching ')' after the expression.",
                    );
                    return None;
                }
                self.advance(); // ')'
                Some(expr)
            }
            _ => {
                self.error(
                    "P017",
                    tok.span,
                    format!("Expected an expression, found {}.", tok.kind.describe()),
                    "Provide a number, string, variable name, function call, or parenthesized expression.",
                );
                None
            }
        }
    }

    fn parse_interpolated_string(&mut self) -> Option<Expr> {
        let start_span = self.advance().span; // StringStart
        let mut parts = Vec::new();

        while !self.is_eof() {
            match self.peek().kind.clone() {
                TokenKind::StringText(text) => {
                    self.advance();
                    parts.push(StringPart::Text(text));
                }
                TokenKind::InterpStart => {
                    self.advance();
                    let expr = self.parse_expr()?;
                    if !matches!(self.peek().kind, TokenKind::InterpEnd) {
                        let next = self.peek().clone();
                        self.error(
                            "P018",
                            next.span,
                            format!(
                                "Expected '}}' to close string interpolation, found {}.",
                                next.kind.describe()
                            ),
                            "Close the interpolation with '}', e.g. \"Hello, {name}\".",
                        );
                        return None;
                    }
                    self.advance();
                    parts.push(StringPart::Expr(expr));
                }
                TokenKind::StringEnd => {
                    self.advance();
                    return Some(Expr::InterpolatedString {
                        parts,
                        span: start_span,
                    });
                }
                _ => {
                    let next = self.peek().clone();
                    self.error(
                        "P019",
                        next.span,
                        format!(
                            "Unexpected {} inside interpolated string.",
                            next.kind.describe()
                        ),
                        "Check that the string ends with '\"' and each '{...}' is closed.",
                    );
                    return None;
                }
            }
        }

        self.error(
            "P019",
            start_span,
            "Interpolated string was not closed.",
            "Add a closing '\"' at the end of the string.",
        );
        None
    }
}
