use veyxon_syntax::{parse, tokenize, BinOp, Expr, Stmt, StringPart, TokenKind};

#[test]
fn lex_keywords_and_identifiers() {
    let src = "show if else end repeat times function return var my_var age2";
    let tokens = tokenize("test.ve", src).expect("should tokenize");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Show,
            TokenKind::If,
            TokenKind::Else,
            TokenKind::End,
            TokenKind::Repeat,
            TokenKind::Times,
            TokenKind::Function,
            TokenKind::Return,
            TokenKind::Var,
            TokenKind::Ident("my_var".into()),
            TokenKind::Ident("age2".into()),
            TokenKind::Eof,
        ]
    );
}

#[test]
fn lex_numbers_operators_and_punctuation() {
    let src = "a: i32 = 10 + 2.5 - (3 * 4) / 2 % 5 == != < <= > >= ,";
    let tokens = tokenize("test.ve", src).expect("should tokenize");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Ident("a".into()),
            TokenKind::Colon,
            TokenKind::Ident("i32".into()),
            TokenKind::Eq,
            TokenKind::IntLit("10".into()),
            TokenKind::Plus,
            TokenKind::FloatLit("2.5".into()),
            TokenKind::Minus,
            TokenKind::LParen,
            TokenKind::IntLit("3".into()),
            TokenKind::Star,
            TokenKind::IntLit("4".into()),
            TokenKind::RParen,
            TokenKind::Slash,
            TokenKind::IntLit("2".into()),
            TokenKind::Percent,
            TokenKind::IntLit("5".into()),
            TokenKind::EqEq,
            TokenKind::NotEq,
            TokenKind::Lt,
            TokenKind::LtEq,
            TokenKind::Gt,
            TokenKind::GtEq,
            TokenKind::Comma,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn lex_strings_and_interpolation() {
    let src = "show \"Hello\"\nshow \"Hello, {name}!\"";
    let tokens = tokenize("test.ve", src).expect("should tokenize");
    let kinds: Vec<TokenKind> = tokens.into_iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        vec![
            TokenKind::Show,
            TokenKind::StringLit("Hello".into()),
            TokenKind::Newline,
            TokenKind::Show,
            TokenKind::StringStart,
            TokenKind::StringText("Hello, ".into()),
            TokenKind::InterpStart,
            TokenKind::Ident("name".into()),
            TokenKind::InterpEnd,
            TokenKind::StringText("!".into()),
            TokenKind::StringEnd,
            TokenKind::Eof,
        ]
    );
}

#[test]
fn lex_comments_and_locations() {
    let src = "# comment line\nname = \"Piyush\" # trailing comment\n";
    let tokens = tokenize("test.ve", src).expect("should tokenize");
    let name_tok = tokens
        .iter()
        .find(|t| matches!(&t.kind, TokenKind::Ident(n) if n == "name"))
        .expect("should find 'name' token");
    assert_eq!(name_tok.span.line, 2);
    assert_eq!(name_tok.span.column, 1);
}

#[test]
fn parse_reference_example_program() {
    let src = include_str!("../../../examples/hello.ve");
    let program = parse("hello.ve", src).expect("reference program should parse");
    assert_eq!(program.statements.len(), 8);

    // 1. name = "Piyush"
    assert!(matches!(
        &program.statements[0],
        Stmt::VarDecl { mutable: false, name, ty: None, value: Expr::String { value, .. }, .. }
        if name == "name" && value == "Piyush"
    ));

    // 2. age: i32 = 22
    assert!(matches!(
        &program.statements[1],
        Stmt::VarDecl { mutable: false, name, ty: Some(t), value: Expr::Int { value, .. }, .. }
        if name == "age" && t.name == "i32" && value == "22"
    ));

    // 3. var score = 100
    assert!(matches!(
        &program.statements[2],
        Stmt::VarDecl { mutable: true, name, ty: None, value: Expr::Int { value, .. }, .. }
        if name == "score" && value == "100"
    ));

    // 4. show "Hello, {name}"
    match &program.statements[3] {
        Stmt::Show {
            value: Expr::InterpolatedString { parts, .. },
            ..
        } => {
            assert_eq!(parts.len(), 2);
            assert!(matches!(&parts[0], StringPart::Text(t) if t == "Hello, "));
            assert!(
                matches!(&parts[1], StringPart::Expr(Expr::Ident { name, .. }) if name == "name")
            );
        }
        other => panic!("expected interpolated show statement, got {:?}", other),
    }

    // 5. if age >= 18 ... else ... end
    assert!(matches!(
        &program.statements[4],
        Stmt::If {
            else_body: Some(_),
            ..
        }
    ));

    // 6. repeat 5 times ... end
    assert!(matches!(
        &program.statements[5],
        Stmt::Repeat { count: Expr::Int { value, .. }, .. }
        if value == "5"
    ));

    // 7. function add(a, b) return a + b end
    assert!(matches!(
        &program.statements[6],
        Stmt::Function { name, params, body, .. }
        if name == "add" && params.len() == 2 && matches!(body.first(), Some(Stmt::Return { value: Some(_), .. }))
    ));

    // 8. show add(10, 20)
    assert!(matches!(
        &program.statements[7],
        Stmt::Show { value: Expr::Call { callee, args, .. }, .. }
        if callee == "add" && args.len() == 2
    ));
}

#[test]
fn parse_expression_precedence() {
    let src = "x = 1 + 2 * 3\ny = (1 + 2) * 3";
    let program = parse("prec.ve", src).expect("should parse precedence");

    match &program.statements[0] {
        Stmt::VarDecl {
            value:
                Expr::Binary {
                    op: BinOp::Add,
                    right,
                    ..
                },
            ..
        } => {
            assert!(matches!(
                right.as_ref(),
                Expr::Binary { op: BinOp::Mul, .. }
            ));
        }
        other => panic!("expected 1 + (2 * 3), got {:?}", other),
    }

    match &program.statements[1] {
        Stmt::VarDecl {
            value:
                Expr::Binary {
                    op: BinOp::Mul,
                    left,
                    ..
                },
            ..
        } => {
            assert!(matches!(left.as_ref(), Expr::Binary { op: BinOp::Add, .. }));
        }
        other => panic!("expected (1 + 2) * 3, got {:?}", other),
    }
}

#[test]
fn parse_error_missing_end() {
    let src = include_str!("../../../examples/invalid_missing_end.ve");
    let errs = parse("invalid_missing_end.ve", src).expect_err("should fail on missing end");
    assert_eq!(errs[0].code, "P009");
    assert!(errs[0].message.contains("Missing 'end'"));
    assert!(!errs[0].suggestion.is_empty());
    let rendered = errs[0].format_with_source(src);
    assert!(rendered.contains("invalid_missing_end.ve:"));
    assert!(rendered.contains("help:"));
}

#[test]
fn lex_error_invalid_char_and_lone_bang() {
    let errs = tokenize("bad.ve", "x = !1").expect_err("should fail on lone '!'");
    assert_eq!(errs[0].code, "L001");
    assert_eq!(errs[0].span.line, 1);
    assert_eq!(errs[0].span.column, 5);
}

#[test]
fn parse_error_unexpected_token_and_stray_end() {
    let errs = parse("bad.ve", "end").expect_err("should fail on stray end");
    assert_eq!(errs[0].code, "P003");
    assert!(errs[0].message.contains("Unexpected 'end'"));
}

#[test]
fn lex_and_parse_bool_logic_and_elseif() {
    let src = include_str!("../../../examples/logic_and_elseif.ve");
    let program = parse("logic_and_elseif.ve", src).expect("should parse M4.3 example");
    assert!(program.statements.len() >= 10);

    // Check precedence: `a or b and not c` -> `a or (b and (not c))`
    let p = parse("prec_logic.ve", "x = a or b and not c").expect("should parse logic prec");
    match &p.statements[0] {
        Stmt::VarDecl {
            value:
                Expr::Binary {
                    op: BinOp::Or,
                    right,
                    ..
                },
            ..
        } => {
            assert!(matches!(
                right.as_ref(),
                Expr::Binary { op: BinOp::And, .. }
            ));
        }
        other => panic!("expected 'or' at top of precedence tree, got {:?}", other),
    }

    // Missing end on else-if chain
    let errs = parse("bad_elif.ve", "if true\nshow 1\nelse if false\nshow 2")
        .expect_err("should fail on missing end");
    assert_eq!(errs[0].code, "P009");
}

#[test]
fn utf8_bom_prefix_is_accepted() {
    // Regression: a .ve file saved with a UTF-8 BOM (common from
    // Windows editors / PowerShell 5.1) used to fail with lexer
    // error L002. It must tokenize and parse exactly like no-BOM.
    let plain = "show \"hi\"\nvar x = 42\nshow x";
    let bom = format!("\u{feff}{plain}");
    let plain_kinds: Vec<TokenKind> = tokenize("test.ve", plain)
        .expect("plain source should tokenize")
        .into_iter()
        .map(|t| t.kind)
        .collect();
    let bom_kinds: Vec<TokenKind> = tokenize("test.ve", &bom)
        .expect("BOM source should tokenize")
        .into_iter()
        .map(|t| t.kind)
        .collect();
    assert_eq!(bom_kinds, plain_kinds);
    parse("test.ve", &bom).expect("BOM source should parse");
    // BOM alone is an empty program, not an error.
    parse("test.ve", "\u{feff}").expect("BOM-only source should parse");
}
