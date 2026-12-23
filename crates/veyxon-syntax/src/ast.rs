use veyxon_diag::Span;

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub statements: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeAnnotation {
    pub name: String,
    pub type_args: Vec<TypeAnnotation>,
    pub span: Span,
}

impl TypeAnnotation {
    pub fn display_name(&self) -> String {
        if self.type_args.is_empty() {
            self.name.clone()
        } else {
            let args: Vec<String> = self
                .type_args
                .iter()
                .map(TypeAnnotation::display_name)
                .collect();
            format!("{}<{}>", self.name, args.join(", "))
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Option<TypeAnnotation>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    VarDecl {
        mutable: bool,
        name: String,
        ty: Option<TypeAnnotation>,
        value: Expr,
        span: Span,
    },
    IndexAssign {
        target: String,
        index: Expr,
        value: Expr,
        span: Span,
    },
    Show {
        value: Expr,
        span: Span,
    },
    If {
        condition: Expr,
        then_body: Vec<Stmt>,
        else_ifs: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
        span: Span,
    },
    Repeat {
        count: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    While {
        condition: Expr,
        body: Vec<Stmt>,
        span: Span,
    },
    For {
        var_name: String,
        iter: ForTarget,
        body: Vec<Stmt>,
        span: Span,
    },
    Break {
        span: Span,
    },
    Continue {
        span: Span,
    },
    Function {
        name: String,
        params: Vec<Param>,
        return_ty: Option<TypeAnnotation>,
        body: Vec<Stmt>,
        span: Span,
    },
    Use {
        path: String,
        span: Span,
    },
    UseStd {
        module: String,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Expr {
        expr: Expr,
        span: Span,
    },
    /// v1.2 struct declaration. Eliminated by the desugar pass in
    /// `crate::desugar` before semantic analysis / execution.
    StructDecl {
        name: String,
        fields: Vec<Param>,
        methods: Vec<Stmt>,
        span: Span,
    },
    /// v1.2 namespaced import `import helpers`. Eliminated by desugar
    /// (kept distinct from `use <pkg>` package imports).
    Import {
        module: String,
        span: Span,
    },
    /// v1.2 field assignment `p.x = v`. Eliminated by desugar.
    FieldAssign {
        target: String,
        field: String,
        value: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ForTarget {
    Expr(Expr),
    Range {
        start: Expr,
        end: Expr,
        inclusive: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum StringPart {
    Text(String),
    Expr(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Int {
        value: String,
        span: Span,
    },
    Float {
        value: String,
        span: Span,
    },
    Bool {
        value: bool,
        span: Span,
    },
    List {
        elements: Vec<Expr>,
        span: Span,
    },
    Index {
        target: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    String {
        value: String,
        span: Span,
    },
    InterpolatedString {
        parts: Vec<StringPart>,
        span: Span,
    },
    Ident {
        name: String,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        left: Box<Expr>,
        op: BinOp,
        right: Box<Expr>,
        span: Span,
    },
    Call {
        callee: String,
        args: Vec<Expr>,
        span: Span,
    },
    /// v1.2 field access `p.x` / `r.message` / `r.value`. Eliminated by desugar.
    Field {
        target: Box<Expr>,
        field: String,
        span: Span,
    },
    /// v1.2 error value `error "message"`. Eliminated by desugar.
    ErrorValue {
        message: Box<Expr>,
        span: Span,
    },
    /// v1.2 `expr is error` / `expr is not error`. Eliminated by desugar.
    IsError {
        expr: Box<Expr>,
        negated: bool,
        span: Span,
    },
}
