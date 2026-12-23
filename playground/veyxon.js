// VEYXON Playground interpreter — a small, dependency-free subset of VEYXON
// that runs entirely in the browser (or Node, for tests). No server, no login.
//
// Supported: show, var / immutable declarations, arithmetic, comparison,
// and / or / not, if / else if / else, repeat N times, while, for x in a..b
// and a..=b (and over lists), break / continue, function / return, lists with
// indexing and length, string interpolation "{x}", # comments, use/import math
// (abs, min, max, sqrt, pow), use/import list (length, push, pop, remove,
// reverse, contains), use/import string (trim, reverse, starts_with,
// ends_with, replace),
// structs with fields and methods, and error values
// (return error "msg", if r is error, r.message).
//
// Usage:  Veyxon.run(source) -> { output: string[], error: string|null }
// UMD: works as a browser global (window.Veyxon) and via require() in Node.
(function (global, factory) {
  if (typeof module === "object" && module.exports) module.exports = factory();
  else global.Veyxon = factory();
})(typeof self !== "undefined" ? self : this, function () {
  "use strict";

  var KEYWORDS = {
    show: 1, if: 1, else: 1, end: 1, repeat: 1, times: 1, while: 1, for: 1,
    in: 1, break: 1, continue: 1, function: 1, return: 1, var: 1,
    immutable: 1, use: 1, import: 1, true: 1, false: 1, and: 1, or: 1,
    not: 1, struct: 1, is: 1, error: 1
  };

  function VeyxonError(message, line) {
    this.message = message;
    this.line = line || 0;
  }
  VeyxonError.prototype.toString = function () {
    return (this.line ? "Line " + this.line + ": " : "") + this.message;
  };
  function fail(message, line) { throw new VeyxonError(message, line); }

  // ---------------- Lexer ----------------
  function tokenize(src) {
    var tokens = [], i = 0, line = 1, n = src.length;
    function push(type, value, tokLine) {
      tokens.push({ type: type, value: value, line: tokLine || line });
    }
    while (i < n) {
      var c = src[i];
      if (c === " " || c === "\t" || c === "\r") { i++; continue; }
      if (c === "\n") { push("nl", "\n"); line++; i++; continue; }
      if (c === "#") {
        if (src[i + 1] === "=") { // block comment #= ... =# (may nest)
          var startLine = line, depth = 1; i += 2;
          while (i < n && depth > 0) {
            if (src[i] === "#" && src[i + 1] === "=") { depth++; i += 2; }
            else if (src[i] === "=" && src[i + 1] === "#") { depth--; i += 2; }
            else { if (src[i] === "\n") line++; i++; }
          }
          if (depth > 0) fail("Unclosed block comment. Close it with =#", startLine);
          continue;
        }
        while (i < n && src[i] !== "\n") i++;
        continue;
      }
      if (/[0-9]/.test(c)) {
        var start = i;
        while (i < n && /[0-9]/.test(src[i])) i++;
        // Fraction only when a digit follows the dot, so 1..5 stays a range.
        if (src[i] === "." && /[0-9]/.test(src[i + 1] || "")) {
          i++;
          while (i < n && /[0-9]/.test(src[i])) i++;
        }
        push("num", parseFloat(src.slice(start, i)));
        continue;
      }
      if (c === '"') {
        var sLine = line, parts = [], buf = "";
        i++;
        var closed = false;
        while (i < n) {
          var ch = src[i];
          if (ch === '"') { i++; closed = true; break; }
          if (ch === "\n") break;
          if (ch === "\\" && i + 1 < n) {
            var esc = src[i + 1];
            buf += { n: "\n", t: "\t", r: "\r", '"': '"', "\\": "\\", "{": "{", "}": "}" }[esc] || esc;
            i += 2; continue;
          }
          if (ch === "{") { // interpolation {expr}
            var depth = 1, j = i + 1, exprSrc = "";
            while (j < n && depth > 0) {
              var cj = src[j];
              if (cj === '"') { // skip a nested string whole
                exprSrc += cj; j++;
                while (j < n && src[j] !== '"') { exprSrc += src[j]; j++; }
                if (j < n) { exprSrc += src[j]; j++; }
                continue;
              }
              if (cj === "{") depth++;
              if (cj === "}") { depth--; if (depth === 0) break; }
              exprSrc += cj; j++;
            }
            if (depth !== 0) fail("Unclosed { } in string. Add a closing }", sLine);
            if (buf) { parts.push({ lit: buf }); buf = ""; }
            parts.push({ expr: exprSrc, line: sLine });
            i = j + 1; continue;
          }
          buf += ch; i++;
        }
        if (!closed) fail('Unclosed string. Add a closing " ', sLine);
        if (buf || parts.length === 0) parts.push({ lit: buf });
        push("str", parts, sLine);
        continue;
      }
      if (/[A-Za-z_]/.test(c)) {
        var s2 = i;
        while (i < n && /[A-Za-z0-9_]/.test(src[i])) i++;
        var word = src.slice(s2, i);
        push(KEYWORDS[word] ? "kw" : "ident", word);
        continue;
      }
      var three = src.slice(i, i + 3), two = src.slice(i, i + 2);
      if (three === "..=") { push("op", "..="); i += 3; continue; }
      if (two === ".." || two === "==" || two === "!=" || two === "<=" ||
          two === ">=" || two === "->") { push("op", two); i += 2; continue; }
      if ("+-*/%<>=(),[].:".indexOf(c) !== -1) { push("op", c); i++; continue; }
      fail("Unexpected character '" + c + "'", line);
    }
    push("eof", "");
    return tokens;
  }

  // ---------------- Parser ----------------
  function Parser(tokens) { this.toks = tokens; this.pos = 0; }
  Parser.prototype.peek = function (ahead) {
    return this.toks[Math.min(this.pos + (ahead || 0), this.toks.length - 1)];
  };
  Parser.prototype.next = function () { return this.toks[this.pos++]; };
  Parser.prototype.atKw = function (kw) {
    var t = this.peek(); return t.type === "kw" && t.value === kw;
  };
  Parser.prototype.atOp = function (op) {
    var t = this.peek(); return t.type === "op" && t.value === op;
  };
  Parser.prototype.expectOp = function (op) {
    var t = this.next();
    if (t.type !== "op" || t.value !== op)
      fail("Expected '" + op + "' but found " + describe(t), t.line);
    return t;
  };
  Parser.prototype.expectKw = function (kw) {
    var t = this.next();
    if (t.type !== "kw" || t.value !== kw)
      fail("Expected '" + kw + "' but found " + describe(t), t.line);
    return t;
  };
  Parser.prototype.expectIdent = function (what) {
    var t = this.next();
    if (t.type !== "ident")
      fail("Expected " + (what || "a name") + " but found " + describe(t), t.line);
    return t;
  };
  Parser.prototype.skipNewlines = function () {
    while (this.peek().type === "nl") this.pos++;
  };
  // A statement must end the line (or the block / file).
  Parser.prototype.endOfStatement = function () {
    var t = this.peek();
    if (t.type === "nl" || t.type === "eof" || this.atKw("end") || this.atKw("else")) return;
    fail("Unexpected " + describe(t) + ". Put each statement on its own line.", t.line);
  };
  function describe(t) {
    if (t.type === "eof") return "the end of the program";
    if (t.type === "nl") return "the end of the line";
    if (t.type === "str") return "a string";
    return "'" + t.value + "'";
  }

  // Type annotations (i32, Bool, List<String>, Point, ...) are read and
  // ignored: the playground checks values while the program runs.
  Parser.prototype.parseType = function () {
    var t = this.next();
    if (t.type !== "ident") fail("Expected a type name but found " + describe(t), t.line);
    if (this.atOp("<")) {
      var depth = 0;
      do {
        var tk = this.next();
        if (tk.type === "eof" || tk.type === "nl") fail("Unclosed < > in type", t.line);
        if (tk.type === "op" && tk.value === "<") depth++;
        if (tk.type === "op" && tk.value === ">") depth--;
      } while (depth > 0);
    }
  };
  Parser.prototype.maybeTypeAnnotation = function () {
    if (this.atOp(":")) { this.next(); this.parseType(); }
  };

  Parser.prototype.parseProgram = function () {
    var body = this.parseBlock([]);
    var t = this.peek();
    if (t.type !== "eof")
      fail("Unexpected " + describe(t) + " here. Check that every block ends with 'end'.", t.line);
    return body;
  };

  // Statements until EOF or one of stopKws ('end' / 'else'), not consumed.
  Parser.prototype.parseBlock = function (stopKws) {
    var stmts = [];
    for (;;) {
      this.skipNewlines();
      var t = this.peek();
      if (t.type === "eof") break;
      if (t.type === "kw" && stopKws.indexOf(t.value) !== -1) break;
      stmts.push(this.parseStatement());
      this.endOfStatement();
    }
    return stmts;
  };

  // Block after a header line: header, newline, body, then expect 'end'.
  Parser.prototype.parseBodyUntilEnd = function (what, headerLine) {
    if (this.peek().type === "nl") this.next();
    var body = this.parseBlock(["end", "else"]);
    if (this.atKw("else"))
      fail("'else' without a matching 'if'", this.peek().line);
    if (!this.atKw("end"))
      fail("This " + what + " is missing its closing 'end'", headerLine);
    this.next(); // consume end
    return body;
  };

  Parser.prototype.parseParams = function () {
    this.expectOp("(");
    var params = [];
    if (!this.atOp(")")) {
      for (;;) {
        params.push(this.expectIdent("a parameter name").value);
        this.maybeTypeAnnotation();
        if (this.atOp(",")) { this.next(); continue; }
        break;
      }
    }
    this.expectOp(")");
    return params;
  };

  Parser.prototype.parseFunction = function () {
    var kw = this.expectKw("function");
    var name = this.expectIdent("a function name").value;
    var params = this.parseParams();
    if (this.atOp("->")) { this.next(); this.parseType(); }
    var body = this.parseBodyUntilEnd("function '" + name + "'", kw.line);
    return { kind: "function", name: name, params: params, body: body, line: kw.line };
  };

  Parser.prototype.parseStatement = function () {
    var t = this.peek();
    if (t.type === "kw") {
      switch (t.value) {
        case "show":
          this.next();
          return { kind: "show", expr: this.parseExpr(), line: t.line };
        case "var": case "immutable": {
          this.next();
          var nameTok = this.expectIdent("a variable name");
          this.maybeTypeAnnotation();
          this.expectOp("=");
          return { kind: "declare", name: nameTok.value, mutable: t.value === "var",
                   expr: this.parseExpr(), line: t.line };
        }
        case "if": return this.parseIf();
        case "repeat": {
          this.next();
          var count = this.parseExpr();
          this.expectKw("times");
          var rBody = this.parseBodyUntilEnd("'repeat' loop", t.line);
          return { kind: "repeat", count: count, body: rBody, line: t.line };
        }
        case "while": {
          this.next();
          var cond = this.parseExpr();
          var wBody = this.parseBodyUntilEnd("'while' loop", t.line);
          return { kind: "while", cond: cond, body: wBody, line: t.line };
        }
        case "for": {
          this.next();
          var varTok = this.expectIdent("a loop variable name");
          this.expectKw("in");
          var first = this.parseExpr();
          var range = null;
          if (this.atOp("..") || this.atOp("..=")) {
            var inclusive = this.next().value === "..=";
            range = { from: first, to: this.parseExpr(), inclusive: inclusive };
          }
          var fBody = this.parseBodyUntilEnd("'for' loop", t.line);
          return { kind: "for", name: varTok.value, range: range,
                   list: range ? null : first, body: fBody, line: t.line };
        }
        case "function": return this.parseFunction();
        case "struct": return this.parseStruct();
        case "return": {
          this.next();
          var nt = this.peek();
          if (nt.type === "nl" || nt.type === "eof" || this.atKw("end") || this.atKw("else"))
            return { kind: "return", expr: null, line: t.line };
          return { kind: "return", expr: this.parseExpr(), line: t.line };
        }
        case "break": this.next(); return { kind: "break", line: t.line };
        case "continue": this.next(); return { kind: "continue", line: t.line };
        case "use": case "import": {
          this.next();
          var m = this.next();
          if (m.type === "str")
            fail("Importing other files is not available in the playground. " +
                 "Try 'use math', 'use list' or 'use string'.", t.line);
          if (m.type !== "ident")
            fail("Expected a module name after '" + t.value + "', like: use math", t.line);
          return { kind: "use", module: m.value, line: t.line };
        }
        case "end": case "else":
          fail("'" + t.value + "' without a matching block opener " +
               "(if / repeat / while / for / function / struct)", t.line);
          break;
      }
    }
    // Declaration / assignment: name (: Type)? = expr
    if (t.type === "ident") {
      var save = this.pos;
      this.next();
      this.maybeTypeAnnotation();
      if (this.atOp("=")) {
        this.next();
        return { kind: "assign", name: t.value, expr: this.parseExpr(), line: t.line };
      }
      this.pos = save;
    }
    // Expression statement, possibly index/member assignment: xs[0] = v, p.x = v
    var expr = this.parseExpr();
    if (this.atOp("=") && (expr.kind === "index" || expr.kind === "member")) {
      this.next();
      return { kind: "set", target: expr, expr: this.parseExpr(), line: t.line };
    }
    return { kind: "expr", expr: expr, line: t.line };
  };

  Parser.prototype.parseIf = function () {
    var kw = this.expectKw("if");
    var branches = [];
    var cond = this.parseExpr();
    if (this.peek().type === "nl") this.next();
    branches.push({ cond: cond, body: this.parseBlock(["end", "else"]) });
    var elseBody = null;
    while (this.atKw("else")) {
      this.next();
      if (this.atKw("if")) {
        this.next();
        var c2 = this.parseExpr();
        if (this.peek().type === "nl") this.next();
        branches.push({ cond: c2, body: this.parseBlock(["end", "else"]) });
      } else {
        if (this.peek().type === "nl") this.next();
        elseBody = this.parseBlock(["end", "else"]);
        break;
      }
    }
    if (!this.atKw("end"))
      fail("This 'if' is missing its closing 'end'", kw.line);
    this.next();
    return { kind: "if", branches: branches, elseBody: elseBody, line: kw.line };
  };

  Parser.prototype.parseStruct = function () {
    var kw = this.expectKw("struct");
    var name = this.expectIdent("a struct name").value;
    if (this.peek().type === "nl") this.next();
    var fields = [], methods = [];
    for (;;) {
      this.skipNewlines();
      if (this.atKw("end")) { this.next(); break; }
      if (this.peek().type === "eof")
        fail("Struct '" + name + "' is missing its closing 'end'", kw.line);
      if (this.atKw("function")) { methods.push(this.parseFunction()); continue; }
      var f = this.expectIdent("a field name or a method");
      this.expectOp(":");
      this.parseType();
      fields.push(f.value);
      this.endOfStatement();
    }
    if (fields.length === 0)
      fail("Struct '" + name + "' needs at least one field, like: x: i32", kw.line);
    return { kind: "struct", name: name, fields: fields, methods: methods, line: kw.line };
  };

  // Expressions, lowest to highest precedence.
  Parser.prototype.parseExpr = function () { return this.parseOr(); };
  Parser.prototype.parseOr = function () {
    var left = this.parseAnd();
    while (this.atKw("or")) {
      var op = this.next();
      left = { kind: "or", left: left, right: this.parseAnd(), line: op.line };
    }
    return left;
  };
  Parser.prototype.parseAnd = function () {
    var left = this.parseComparison();
    while (this.atKw("and")) {
      var op = this.next();
      left = { kind: "and", left: left, right: this.parseComparison(), line: op.line };
    }
    return left;
  };
  Parser.prototype.parseComparison = function () {
    var left = this.parseAdditive();
    var t = this.peek();
    if (t.type === "kw" && t.value === "is") {
      this.next();
      var negated = false;
      if (this.atKw("not")) { this.next(); negated = true; }
      this.expectKw("error");
      return { kind: "isError", expr: left, negated: negated, line: t.line };
    }
    if (t.type === "op" && ["==", "!=", "<", "<=", ">", ">="].indexOf(t.value) !== -1) {
      this.next();
      return { kind: "binary", op: t.value, left: left,
               right: this.parseAdditive(), line: t.line };
    }
    return left;
  };
  Parser.prototype.parseAdditive = function () {
    var left = this.parseMultiplicative();
    while (this.atOp("+") || this.atOp("-")) {
      var op = this.next();
      left = { kind: "binary", op: op.value, left: left,
               right: this.parseMultiplicative(), line: op.line };
    }
    return left;
  };
  Parser.prototype.parseMultiplicative = function () {
    var left = this.parseUnary();
    while (this.atOp("*") || this.atOp("/") || this.atOp("%")) {
      var op = this.next();
      left = { kind: "binary", op: op.value, left: left,
               right: this.parseUnary(), line: op.line };
    }
    return left;
  };
  Parser.prototype.parseUnary = function () {
    var t = this.peek();
    if (t.type === "op" && t.value === "-") {
      this.next();
      return { kind: "neg", expr: this.parseUnary(), line: t.line };
    }
    if (t.type === "kw" && t.value === "not") {
      this.next();
      return { kind: "not", expr: this.parseUnary(), line: t.line };
    }
    if (t.type === "kw" && t.value === "error") {
      this.next();
      return { kind: "errorValue", expr: this.parseUnary(), line: t.line };
    }
    return this.parsePostfix();
  };
  Parser.prototype.parsePostfix = function () {
    var expr = this.parsePrimary();
    for (;;) {
      var t = this.peek();
      if (this.atOp("(")) {
        var args = this.parseArgs();
        expr = { kind: "call", callee: expr, args: args, line: t.line };
      } else if (this.atOp("[")) {
        this.next();
        var idx = this.parseExpr();
        this.expectOp("]");
        expr = { kind: "index", target: expr, index: idx, line: t.line };
      } else if (this.atOp(".")) {
        this.next();
        var member = this.expectIdent("a field or method name after '.'");
        expr = { kind: "member", target: expr, name: member.value, line: t.line };
      } else break;
    }
    return expr;
  };
  Parser.prototype.parseArgs = function () {
    this.expectOp("(");
    var args = [];
    this.skipNewlines();
    if (!this.atOp(")")) {
      for (;;) {
        args.push(this.parseExpr());
        this.skipNewlines();
        if (this.atOp(",")) { this.next(); this.skipNewlines(); continue; }
        break;
      }
    }
    this.expectOp(")");
    return args;
  };
  Parser.prototype.parsePrimary = function () {
    var t = this.next();
    if (t.type === "num") return { kind: "num", value: t.value, line: t.line };
    if (t.type === "str") {
      var parts = t.value.map(function (p) {
        if (p.lit !== undefined) return p;
        var sub = new Parser(tokenize(p.expr));
        var e = sub.parseExpr();
        if (sub.peek().type !== "eof")
          fail("Bad expression inside { } in this string", p.line);
        return { expr: e, line: p.line };
      });
      return { kind: "str", parts: parts, line: t.line };
    }
    if (t.type === "ident") return { kind: "name", name: t.value, line: t.line };
    if (t.type === "kw" && (t.value === "true" || t.value === "false"))
      return { kind: "bool", value: t.value === "true", line: t.line };
    if (t.type === "op" && t.value === "(") {
      var inner = this.parseExpr();
      this.expectOp(")");
      return inner;
    }
    if (t.type === "op" && t.value === "[") {
      var items = [];
      this.skipNewlines();
      if (!this.atOp("]")) {
        for (;;) {
          items.push(this.parseExpr());
          this.skipNewlines();
          if (this.atOp(",")) { this.next(); this.skipNewlines(); continue; }
          break;
        }
      }
      this.expectOp("]");
      return { kind: "list", items: items, line: t.line };
    }
    fail("Expected a value but found " + describe(t), t.line);
  };

  // ---------------- Runtime ----------------
  var MAX_STEPS = 1000000, MAX_OUTPUT = 10000, MAX_DEPTH = 500;

  function Env(parent) { this.vars = Object.create(null); this.parent = parent || null; }
  Env.prototype.lookup = function (name) {
    for (var e = this; e; e = e.parent)
      if (name in e.vars) return e.vars[name];
    return null;
  };

  function isErrorValue(v) { return v !== null && typeof v === "object" && v.__veyxonError === true; }
  function isStruct(v) { return v !== null && typeof v === "object" && typeof v.__struct === "string"; }
  function typeName(v) {
    if (v === null || v === undefined) return "Unit";
    if (typeof v === "number") return Number.isInteger(v) ? "i32" : "f64";
    if (typeof v === "string") return "String";
    if (typeof v === "boolean") return "Bool";
    if (Array.isArray(v)) return "List";
    if (isErrorValue(v)) return "error";
    if (isStruct(v)) return v.__struct;
    if (v && v.__module) return "module '" + v.__module + "'";
    if (v && v.__fn) return "function";
    return "value";
  }
  function format(v, nested) {
    if (v === null || v === undefined) return "";
    if (typeof v === "number") {
      if (!isFinite(v)) return String(v);
      return String(parseFloat(v.toPrecision(12)));
    }
    if (typeof v === "boolean") return v ? "true" : "false";
    if (typeof v === "string") return nested ? '"' + v + '"' : v;
    if (Array.isArray(v))
      return "[" + v.map(function (x) { return format(x, true); }).join(", ") + "]";
    if (isErrorValue(v)) return "error: " + v.message;
    if (isStruct(v)) {
      var self = v;
      return v.__struct + "(" + v.__fields.map(function (f) {
        return f + ": " + format(self.fields[f], true);
      }).join(", ") + ")";
    }
    return String(v);
  }
  function deepEqual(a, b) {
    if (a === b) return true;
    if (Array.isArray(a) && Array.isArray(b))
      return a.length === b.length && a.every(function (x, i) { return deepEqual(x, b[i]); });
    if (isStruct(a) && isStruct(b) && a.__struct === b.__struct)
      return a.__fields.every(function (f) { return deepEqual(a.fields[f], b.fields[f]); });
    if (isErrorValue(a) && isErrorValue(b)) return a.message === b.message;
    return false;
  }

  function ReturnSignal(value) { this.value = value; }
  var BREAK = { signal: "break" }, CONTINUE = { signal: "continue" };

  function Interpreter() {
    this.output = [];
    this.steps = 0;
    this.depth = 0;
    this.structs = Object.create(null);
    this.modules = Object.create(null); // imported module name -> true
  }
  Interpreter.prototype.step = function (line) {
    if (++this.steps > MAX_STEPS)
      fail("Program ran too long and was stopped. Check for an infinite loop.", line);
  };
  Interpreter.prototype.needNumber = function (v, line, what) {
    if (typeof v !== "number")
      fail((what || "Expected a number") + ", but got " + typeName(v) +
           (typeof v === "string" ? ' ("' + v + '")' : ""), line);
    return v;
  };
  Interpreter.prototype.needBool = function (v, line, what) {
    if (typeof v !== "boolean")
      fail((what || "Expected true or false") + ", but got " + typeName(v) +
           " (" + format(v) + ")", line);
    return v;
  };

  Interpreter.prototype.run = function (stmts) {
    var global = new Env(null);
    // Built-in helper available without an import.
    global.vars["length"] = { mutable: false, value: { __builtin: "length" } };
    this.execBlock(stmts, global);
  };

  Interpreter.prototype.execBlock = function (stmts, env) {
    for (var i = 0; i < stmts.length; i++) this.exec(stmts[i], env);
  };
  // Each block body gets its own scope; loop bodies get a fresh one per turn.
  Interpreter.prototype.execScoped = function (stmts, env) {
    this.execBlock(stmts, new Env(env));
  };

  Interpreter.prototype.exec = function (s, env) {
    this.step(s.line);
    var v, slot;
    switch (s.kind) {
      case "show":
        v = this.eval(s.expr, env);
        if (this.output.length >= MAX_OUTPUT)
          fail("Too much output. The program was stopped.", s.line);
        this.output.push(format(v));
        return;
      case "declare":
        if (s.name in env.vars)
          fail("'" + s.name + "' is already declared here. " +
               (env.vars[s.name].mutable
                 ? "Assign a new value with: " + s.name + " = ..."
                 : "It is immutable, so it cannot change. Use 'var " + s.name +
                   "' if it needs to change."), s.line);
        env.vars[s.name] = { mutable: s.mutable, value: this.eval(s.expr, env) };
        return;
      case "assign":
        v = this.eval(s.expr, env);
        slot = env.lookup(s.name);
        if (!slot) { // first assignment declares an immutable variable
          env.vars[s.name] = { mutable: false, value: v };
        } else if (!slot.mutable) {
          fail("Cannot change '" + s.name + "' because it is immutable. " +
               "Declare it with 'var " + s.name + " = ...' if it needs to change.", s.line);
        } else slot.value = v;
        return;
      case "set": {
        v = this.eval(s.expr, env);
        var target = s.target;
        if (target.kind === "index") {
          var list = this.eval(target.target, env);
          var idx = this.eval(target.index, env);
          if (!Array.isArray(list))
            fail("Only a list can be indexed for assignment, but got " + typeName(list), s.line);
          this.checkIndex(list, idx, s.line);
          list[idx] = v;
        } else { // member
          var obj = this.eval(target.target, env);
          if (!isStruct(obj))
            fail("Cannot set field '" + target.name + "' on " + typeName(obj), s.line);
          if (!(target.name in obj.fields))
            fail(obj.__struct + " has no field '" + target.name + "'. Fields: " +
                 obj.__fields.join(", "), s.line);
          obj.fields[target.name] = v;
        }
        return;
      }
      case "if":
        for (var i = 0; i < s.branches.length; i++) {
          var cond = this.needBool(this.eval(s.branches[i].cond, env), s.line,
                                   "An 'if' condition must be true or false");
          if (cond) { this.execScoped(s.branches[i].body, env); return; }
        }
        if (s.elseBody) this.execScoped(s.elseBody, env);
        return;
      case "repeat": {
        var count = this.needNumber(this.eval(s.count, env), s.line,
                                    "'repeat' needs a number of times");
        if (!Number.isInteger(count))
          fail("'repeat' needs a whole number of times, but got " + format(count), s.line);
        for (var r = 0; r < count; r++) {
          this.step(s.line);
          try { this.execScoped(s.body, env); }
          catch (e) { if (e === BREAK) break; if (e === CONTINUE) continue; throw e; }
        }
        return;
      }
      case "while":
        while (this.needBool(this.eval(s.cond, env), s.line,
                             "A 'while' condition must be true or false")) {
          this.step(s.line);
          try { this.execScoped(s.body, env); }
          catch (e) { if (e === BREAK) break; if (e === CONTINUE) continue; throw e; }
        }
        return;
      case "for": {
        var items;
        if (s.range) {
          var from = this.needNumber(this.eval(s.range.from, env), s.line, "Range start must be a number");
          var to = this.needNumber(this.eval(s.range.to, env), s.line, "Range end must be a number");
          if (!Number.isInteger(from) || !Number.isInteger(to))
            fail("Range bounds must be whole numbers, like 1..5 or 1..=5", s.line);
          items = [];
          for (var k = from; s.range.inclusive ? k <= to : k < to; k++) {
            items.push(k);
            if (items.length > MAX_STEPS)
              fail("This range is too large for the playground.", s.line);
          }
        } else {
          var listVal = this.eval(s.list, env);
          if (!Array.isArray(listVal))
            fail("'for' can loop over a range (1..5) or a list, but got " + typeName(listVal), s.line);
          items = listVal.slice();
        }
        for (var j = 0; j < items.length; j++) {
          this.step(s.line);
          var scope = new Env(env);
          scope.vars[s.name] = { mutable: false, value: items[j] };
          try { this.execBlock(s.body, scope); }
          catch (e) { if (e === BREAK) break; if (e === CONTINUE) continue; throw e; }
        }
        return;
      }
      case "function":
        env.vars[s.name] = { mutable: false, value: {
          __fn: true, name: s.name, params: s.params, body: s.body, env: env, line: s.line
        } };
        return;
      case "struct": {
        var methods = Object.create(null);
        s.methods.forEach(function (m) { methods[m.name] = m; });
        this.structs[s.name] = { name: s.name, fields: s.fields, methods: methods, env: env };
        env.vars[s.name] = { mutable: false, value: { __structCtor: s.name } };
        return;
      }
      case "return":
        throw new ReturnSignal(s.expr ? this.eval(s.expr, env) : null);
      case "break": throw BREAK;
      case "continue": throw CONTINUE;
      case "use":
        if (s.module !== "math" && s.module !== "list" && s.module !== "string")
          fail("Module '" + s.module + "' is not available in the playground. " +
               "Available modules: math, list, string.", s.line);
        this.modules[s.module] = true;
        env.vars[s.module] = { mutable: false, value: { __module: s.module } };
        return;
      case "expr":
        this.eval(s.expr, env);
        return;
    }
    fail("Internal error: unknown statement", s.line);
  };

  Interpreter.prototype.checkIndex = function (list, idx, line) {
    if (typeof idx !== "number" || !Number.isInteger(idx))
      fail("List index must be a whole number, but got " + format(idx), line);
    if (idx < 0 || idx >= list.length)
      fail("List index " + idx + " is out of bounds. This list has " +
           list.length + " item(s), so valid indexes are 0 to " +
           (list.length - 1) + ".", line);
  };

  Interpreter.prototype.eval = function (e, env) {
    this.step(e.line);
    var a, b;
    switch (e.kind) {
      case "num": case "bool": return e.value;
      case "str": {
        var out = "", self = this;
        e.parts.forEach(function (p) {
          out += p.lit !== undefined ? p.lit : format(self.eval(p.expr, env));
        });
        return out;
      }
      case "list":
        return e.items.map(function (item) { return this.eval(item, env); }, this);
      case "name": {
        var slot = env.lookup(e.name);
        if (!slot) {
          if (e.name === "math" || e.name === "list" || e.name === "string")
            fail("Add 'use " + e.name + "' at the top of your program first.", e.line);
          fail("'" + e.name + "' is not defined. Declare it first, like: " +
               e.name + " = ...", e.line);
        }
        return slot.value;
      }
      case "neg":
        return -this.needNumber(this.eval(e.expr, env), e.line, "Unary '-' needs a number");
      case "not":
        return !this.needBool(this.eval(e.expr, env), e.line, "'not' needs true or false");
      case "errorValue": {
        var msg = this.eval(e.expr, env);
        if (typeof msg !== "string")
          fail('An error needs a message string, like: error "something went wrong"', e.line);
        return { __veyxonError: true, message: msg };
      }
      case "isError": {
        var isErr = isErrorValue(this.eval(e.expr, env));
        return e.negated ? !isErr : isErr;
      }
      case "and":
        a = this.needBool(this.eval(e.left, env), e.line, "'and' needs true or false on both sides");
        if (!a) return false;
        return this.needBool(this.eval(e.right, env), e.line, "'and' needs true or false on both sides");
      case "or":
        a = this.needBool(this.eval(e.left, env), e.line, "'or' needs true or false on both sides");
        if (a) return true;
        return this.needBool(this.eval(e.right, env), e.line, "'or' needs true or false on both sides");
      case "binary": return this.evalBinary(e, env);
      case "index": {
        var target = this.eval(e.target, env);
        var idx = this.eval(e.index, env);
        if (Array.isArray(target)) {
          this.checkIndex(target, idx, e.line);
          return target[idx];
        }
        if (typeof target === "string") {
          this.checkIndex(target.split(""), idx, e.line);
          return target[idx];
        }
        fail("Only a list (or string) can be indexed with [ ], but got " + typeName(target), e.line);
        break;
      }
      case "member": return this.evalMember(e, env);
      case "call": return this.evalCall(e, env);
    }
    fail("Internal error: unknown expression", e.line);
  };

  Interpreter.prototype.evalBinary = function (e, env) {
    var a = this.eval(e.left, env), b = this.eval(e.right, env), op = e.op;
    if (op === "==") return deepEqual(a, b);
    if (op === "!=") return !deepEqual(a, b);
    if (op === "+" && typeof a === "string" && typeof b === "string") return a + b;
    if (typeof a !== "number" || typeof b !== "number") {
      if (op === "+" && (typeof a === "string" || typeof b === "string"))
        fail('Cannot add ' + typeName(a) + " and " + typeName(b) +
             '. To put a value inside text, use interpolation: "value: {x}"', e.line);
      fail("'" + op + "' needs numbers, but got " + typeName(a) +
           " and " + typeName(b), e.line);
    }
    switch (op) {
      case "+": return a + b;
      case "-": return a - b;
      case "*": return a * b;
      case "/":
        if (b === 0) fail("Division by zero", e.line);
        // Whole-number division stays whole, like i32 / i32 in VEYXON.
        return Number.isInteger(a) && Number.isInteger(b) ? Math.trunc(a / b) : a / b;
      case "%":
        if (b === 0) fail("Modulo by zero", e.line);
        return a % b;
      case "<": return a < b;
      case "<=": return a <= b;
      case ">": return a > b;
      case ">=": return a >= b;
    }
    fail("Unknown operator '" + op + "'", e.line);
  };

  Interpreter.prototype.evalMember = function (e, env) {
    var target = this.eval(e.target, env);
    if (isErrorValue(target)) {
      if (e.name === "message") return target.message;
      fail("An error value only has '.message', not '." + e.name + "'", e.line);
    }
    if (isStruct(target)) {
      if (e.name in target.fields) return target.fields[e.name];
      var def = this.structs[target.__struct];
      if (def && def.methods[e.name])
        fail("'" + e.name + "' is a method of " + target.__struct +
             ". Call it with parentheses: ." + e.name + "(...)", e.line);
      fail(target.__struct + " has no field '" + e.name + "'. Fields: " +
           target.__fields.join(", "), e.line);
    }
    if ((Array.isArray(target) || typeof target === "string") && e.name === "length")
      return target.length;
    if (target && target.__module)
      fail("'" + target.__module + "." + e.name + "' is a function. " +
           "Call it with parentheses.", e.line);
    fail(typeName(target) + " has no member '" + e.name + "'", e.line);
  };

  Interpreter.prototype.evalCall = function (e, env) {
    var self = this;
    var args = e.args.map(function (arg) { return self.eval(arg, env); });
    var callee = e.callee;

    // Module calls: math.abs(x), list.length(xs), ...
    if (callee.kind === "member") {
      var target = this.eval(callee.target, env);
      if (target && target.__module)
        return this.callModule(target.__module, callee.name, args, e.line);
      if (isStruct(target)) {
        var def = this.structs[target.__struct];
        var method = def && def.methods[callee.name];
        if (!method)
          fail(target.__struct + " has no method '" + callee.name + "'", e.line);
        return this.callFunction(
          { __fn: true, name: target.__struct + "." + callee.name,
            params: method.params, body: method.body, env: def.env },
          args, e.line, target);
      }
      fail(typeName(target) + " has no method '" + callee.name + "'", e.line);
    }

    var fn = this.eval(callee, env);
    if (fn && fn.__builtin === "length") {
      this.checkArity("length", 1, args, e.line);
      if (Array.isArray(args[0]) || typeof args[0] === "string") return args[0].length;
      fail("length(...) needs a list or a string, but got " + typeName(args[0]), e.line);
    }
    if (fn && fn.__structCtor) {
      var sdef = this.structs[fn.__structCtor];
      this.checkArity(fn.__structCtor, sdef.fields.length, args, e.line,
                      " (" + sdef.fields.join(", ") + ")");
      var fields = {};
      sdef.fields.forEach(function (f, i) { fields[f] = args[i]; });
      return { __struct: sdef.name, __fields: sdef.fields, fields: fields };
    }
    if (fn && fn.__fn) return this.callFunction(fn, args, e.line, null);
    var name = callee.kind === "name" ? "'" + callee.name + "'" : "This value";
    fail(name + " is not a function, so it cannot be called", e.line);
  };

  Interpreter.prototype.checkArity = function (name, expected, args, line, hint) {
    if (args.length !== expected)
      fail(name + " expects " + expected + " argument(s)" + (hint || "") +
           " but got " + args.length, line);
  };

  Interpreter.prototype.callFunction = function (fn, args, line, selfValue) {
    var params = fn.params.slice();
    var scope = new Env(fn.env);
    if (selfValue !== null && selfValue !== undefined) {
      if (params[0] !== "self")
        fail("Method '" + fn.name + "' must take 'self' as its first parameter", line);
      scope.vars["self"] = { mutable: false, value: selfValue };
      params = params.slice(1);
    }
    this.checkArity(fn.name, params.length, args, line,
                    params.length ? " (" + params.join(", ") + ")" : "");
    var self = this;
    params.forEach(function (p, i) {
      scope.vars[p] = { mutable: false, value: args[i] };
    });
    if (++this.depth > MAX_DEPTH) {
      this.depth--;
      fail("Too many nested function calls. Check for endless recursion in '" +
           fn.name + "'.", line);
    }
    try {
      this.execBlock(fn.body, scope);
    } catch (e) {
      if (e instanceof ReturnSignal) return e.value;
      throw e;
    } finally {
      this.depth--;
    }
    return null; // fell off the end: Unit
  };

  Interpreter.prototype.callModule = function (mod, name, args, line) {
    var self = this;
    function nums(count) {
      self.checkArity(mod + "." + name, count, args, line);
      return args.map(function (a) {
        return self.needNumber(a, line, mod + "." + name + " needs numbers");
      });
    }
    if (mod === "math") {
      switch (name) {
        case "abs": return Math.abs(nums(1)[0]);
        case "min": { var m = nums(2); return Math.min(m[0], m[1]); }
        case "max": { var M = nums(2); return Math.max(M[0], M[1]); }
        case "sqrt": {
          var x = nums(1)[0];
          if (x < 0) fail("math.sqrt cannot take a negative number (" + format(x) + ")", line);
          return Math.sqrt(x);
        }
        case "pow": { var p = nums(2); return Math.pow(p[0], p[1]); }
      }
      fail("math has no function '" + name + "'. Available: abs, min, max, sqrt, pow", line);
    }
    if (mod === "list") {
      switch (name) {
        case "length":
          this.checkArity("list.length", 1, args, line);
          if (!Array.isArray(args[0]))
            fail("list.length needs a list, but got " + typeName(args[0]), line);
          return args[0].length;
        case "push":
          this.checkArity("list.push", 2, args, line);
          if (!Array.isArray(args[0])) fail("list.push needs a list first", line);
          args[0].push(args[1]);
          return null;
        case "pop":
          this.checkArity("list.pop", 1, args, line);
          if (!Array.isArray(args[0])) fail("list.pop needs a list", line);
          if (args[0].length === 0) fail("Cannot pop from an empty list", line);
          return args[0].pop();
        case "remove":
          this.checkArity("list.remove", 2, args, line);
          if (!Array.isArray(args[0])) fail("list.remove needs a list first", line);
          this.checkIndex(args[0], args[1], line);
          return args[0].splice(args[1], 1)[0];
        case "reverse":
          this.checkArity("list.reverse", 1, args, line);
          if (!Array.isArray(args[0])) fail("list.reverse needs a list", line);
          args[0].reverse(); // in place, like list.push
          return null;
        case "contains": {
          this.checkArity("list.contains", 2, args, line);
          if (!Array.isArray(args[0])) fail("list.contains needs a list first", line);
          var wanted = args[1];
          return args[0].some(function (item) { return deepEqual(item, wanted); });
        }
      }
      fail("list has no function '" + name + "'. Available: length, push, pop, remove, reverse, contains", line);
    }
    if (mod === "string") {
      var needString = function (v, what) {
        if (typeof v !== "string")
          fail(what + " needs a string, but got " + typeName(v), line);
        return v;
      };
      switch (name) {
        case "trim":
          this.checkArity("string.trim", 1, args, line);
          return needString(args[0], "string.trim").trim();
        case "reverse":
          this.checkArity("string.reverse", 1, args, line);
          // Reverse by Unicode code point, so emoji stay whole.
          return Array.from(needString(args[0], "string.reverse")).reverse().join("");
        case "starts_with":
          this.checkArity("string.starts_with", 2, args, line);
          return needString(args[0], "string.starts_with")
            .startsWith(needString(args[1], "string.starts_with"));
        case "ends_with":
          this.checkArity("string.ends_with", 2, args, line);
          return needString(args[0], "string.ends_with")
            .endsWith(needString(args[1], "string.ends_with"));
        case "replace": {
          this.checkArity("string.replace", 3, args, line);
          var text = needString(args[0], "string.replace");
          var from = needString(args[1], "string.replace");
          var to = needString(args[2], "string.replace");
          if (from === "") return text; // empty search text: unchanged
          return text.split(from).join(to); // replaces every occurrence
        }
      }
      fail("string has no function '" + name + "'. Available: trim, reverse, starts_with, ends_with, replace", line);
    }
    fail("Module '" + mod + "' is not available in the playground", line);
  };

  // ---------------- Public API ----------------
  function run(source) {
    var interp = new Interpreter();
    try {
      var stmts = new Parser(tokenize(String(source))).parseProgram();
      try {
        interp.run(stmts);
      } catch (e) {
        if (e instanceof ReturnSignal) { /* top-level return: just stop */ }
        else if (e === BREAK || e === CONTINUE)
          fail("'" + e.signal + "' can only be used inside a loop", 0);
        else throw e;
      }
      return { output: interp.output, error: null };
    } catch (e) {
      if (e instanceof VeyxonError)
        return { output: interp.output, error: e.toString() };
      return { output: interp.output,
               error: "Something went wrong while running your program: " + e.message };
    }
  }

  return { run: run, version: "playground-1" };
});
