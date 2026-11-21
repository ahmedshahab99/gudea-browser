//! Parser integration tests: debug-serializer goldens, ASI, precedence,
//! destructuring/arrows, classes, modules, error spans.

use gudea_javascript::{parse_module, parse_script, SyntaxErrorKind};

fn dump_script(src: &str) -> String {
    parse_script(src)
        .unwrap_or_else(|e| panic!("failed to parse {:?}: {}", src, e))
        .to_debug_string()
}

fn dump_module(src: &str) -> String {
    parse_module(src)
        .unwrap_or_else(|e| panic!("failed to parse {:?}: {}", src, e))
        .to_debug_string()
}

#[test]
fn smoke_expression_statement() {
    assert_eq!(
        dump_script("1 + 2;"),
        "Program[Script][ExprStmt(Binary(+, Num(1), Num(2)))]"
    );
}

#[test]
fn smoke_precedence_2_plus_3_times_4() {
    // 2 + 3 * 4 => 2 + (3 * 4)
    assert_eq!(
        dump_script("2 + 3 * 4"),
        "Program[Script][ExprStmt(Binary(+, Num(2), Binary(*, Num(3), Num(4))))]"
    );
}

#[test]
fn smoke_asi_return_newline_value() {
    // return\nvalue => return; value
    let d = dump_script("function f() {\n  return\n  value\n}");
    assert!(
        d.contains("Return(), ExprStmt(Ident(value))"),
        "expected bare return + expr stmt, got {}",
        d
    );
}

#[test]
fn smoke_call_across_newline() {
    // a\n(b) is a call: ASI does not fire.
    assert_eq!(
        dump_script("a\n(b)"),
        "Program[Script][ExprStmt(Call(Ident(a), [Ident(b)]))]"
    );
}

#[test]
fn smoke_postfix_restricted() {
    // a\n++b => a; ++b
    assert_eq!(
        dump_script("a\n++b"),
        "Program[Script][ExprStmt(Ident(a)), ExprStmt(PreInc(Ident(b)))]"
    );
}

#[test]
fn regexp_goal_after_asi_newline() {
    // `return` is a restricted production: the newline inserts a semicolon,
    // so the next statement starts in RegExp goal and `/2/` is a literal.
    let d = dump_script("function f(){\nreturn\n/2/.test('2')\n}\n3");
    assert!(
        d.contains("Return(), ExprStmt(Call(Member(Regex(/2/), Key(test)), [Str(\"2\")]))"),
        "expected regex literal after ASI newline, got {d}"
    );
}

#[test]
fn division_goal_is_kept_when_expression_continues_across_newline() {
    // ECMA-262 §12: a `/` after a LineTerminator stays a division operator
    // when the grammar context permits it — ASI does not fire at that newline.
    assert_eq!(
        dump_script("var a = 1\n/2"),
        "Program[Script][VarDecl(var, [Declar(PatIdent(a), Binary(/, Num(1), Num(2)))])]"
    );
}

#[test]
fn smoke_nullish_precedence() {
    assert_eq!(
        dump_script("a ?? b"),
        "Program[Script][ExprStmt(Logical(??, Ident(a), Ident(b)))]"
    );
}

#[test]
fn smoke_nullish_or_mix_is_error() {
    let err = parse_script("a ?? b || c").unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::MixingNullishLogical);
    let err2 = parse_script("a || b ?? c").unwrap_err();
    assert_eq!(err2.kind, SyntaxErrorKind::MixingNullishLogical);
    // parenthesized is fine
    assert!(parse_script("a ?? (b || c)").is_ok());
    assert!(parse_script("(a ?? b) || c").is_ok());
}

#[test]
fn smoke_exponent_right_assoc() {
    assert_eq!(
        dump_script("a ** b ** c"),
        "Program[Script][ExprStmt(Binary(**, Ident(a), Binary(**, Ident(b), Ident(c))))]"
    );
}

#[test]
fn smoke_arrow_single_param() {
    assert_eq!(
        dump_script("x => x + 1"),
        "Program[Script][ExprStmt(Arrow([PatIdent(x)], Binary(+, Ident(x), Num(1))))]"
    );
}

#[test]
fn smoke_module_import_export() {
    let d = dump_module("import def, { a as b } from \"m\";\nexport { b as c };");
    assert!(
        d.starts_with("Program[Module][ImportDecl([ImportDefault(def), ImportNamed(a, b)], \"m\")"),
        "got {}",
        d
    );
    assert!(d.contains("ExportNamed([ExportAs(b, c)])"), "got {}", d);
}

// ---- precedence trees -----------------------------------------------------

#[test]
fn precedence_left_associative() {
    assert_eq!(
        dump_script("1 + 2 + 3"),
        "Program[Script][ExprStmt(Binary(+, Binary(+, Num(1), Num(2)), Num(3)))]"
    );
}

#[test]
fn precedence_bitwise_chain() {
    // | (5) < ^ (6) < & (7)
    assert_eq!(
        dump_script("a | b ^ c & d"),
        "Program[Script][ExprStmt(Binary(|, Ident(a), Binary(^, Ident(b), Binary(&, Ident(c), Ident(d)))))]"
    );
}

#[test]
fn exponent_unary_operand_error() {
    assert!(parse_script("-a ** b").is_err());
    assert!(parse_script("(-a) ** b").is_ok());
    assert!(parse_script("a ** -b").is_ok());
}

#[test]
fn conditional_is_right_associative() {
    assert_eq!(
        dump_script("a ? b : c ? d : e"),
        "Program[Script][ExprStmt(Cond(Ident(a), Ident(b), Cond(Ident(c), Ident(d), Ident(e))))]"
    );
}

#[test]
fn assignment_right_associative() {
    assert_eq!(
        dump_script("x = y = 1"),
        "Program[Script][ExprStmt(Assign(=, PatIdent(x), Assign(=, PatIdent(y), Num(1))))]"
    );
}

#[test]
fn sequence_and_grouping() {
    assert_eq!(
        dump_script("(a, b)"),
        "Program[Script][ExprStmt(Paren(Seq[Ident(a), Ident(b)]))]"
    );
}

// ---- arrows and destructuring ambiguity ----------------------------------

#[test]
fn arrow_paren_params() {
    assert_eq!(
        dump_script("(a, b) => a"),
        "Program[Script][ExprStmt(Arrow([PatIdent(a), PatIdent(b)], Ident(a)))]"
    );
    assert_eq!(
        dump_script("(a = 1) => a"),
        "Program[Script][ExprStmt(Arrow([PatAssign(PatIdent(a), Num(1))], Ident(a)))]"
    );
    assert_eq!(
        dump_script("(...a) => a"),
        "Program[Script][ExprStmt(Arrow([PatRest(PatIdent(a))], Ident(a)))]"
    );
    assert!(
        parse_script("(a,) => a").is_ok(),
        "trailing comma in params"
    );
}

#[test]
fn arrow_paren_cover_errors() {
    assert!(
        parse_script("((a)) => b").is_err(),
        "nested parens in params"
    );
    assert!(parse_script("(a,)").is_err(), "trailing comma in grouping");
    assert!(parse_script("()").is_err(), "empty grouping");
    assert!(parse_script("() => 1").is_ok(), "empty params are fine");
}

#[test]
fn async_arrow_vs_call_vs_newline() {
    assert_eq!(
        dump_script("async (x) => x"),
        "Program[Script][ExprStmt(AsyncArrow([PatIdent(x)], Ident(x)))]"
    );
    assert_eq!(
        dump_script("async x => x"),
        "Program[Script][ExprStmt(AsyncArrow([PatIdent(x)], Ident(x)))]"
    );
    assert_eq!(
        dump_script("async(x)"),
        "Program[Script][ExprStmt(Call(Ident(async), [Ident(x)]))]"
    );
    // `async\n(x)` is a call across a newline (like `a\n(b)`), not an arrow.
    assert_eq!(
        dump_script("async\n(x)"),
        "Program[Script][ExprStmt(Call(Ident(async), [Ident(x)]))]"
    );
}

#[test]
fn destructuring_declarations() {
    assert_eq!(
        dump_script("let {a} = x;"),
        "Program[Script][VarDecl(let, [Declar(PatObject([PatProp(Key(a), PatIdent(a))]), Ident(x))])]"
    );
    assert_eq!(
        dump_script("const [a, , b = 1, ...c] = d;"),
        "Program[Script][VarDecl(const, [Declar(PatArray([PatIdent(a), _, PatAssign(PatIdent(b), Num(1)), PatRest(PatIdent(c))]), Ident(d))])]"
    );
}

#[test]
fn destructuring_assignments() {
    assert_eq!(
        dump_script("[a, ...b] = c;"),
        "Program[Script][ExprStmt(Assign(=, PatArray([PatIdent(a), PatRest(PatIdent(b))]), Ident(c)))]"
    );
    assert_eq!(
        dump_script("({a: obj.x} = y);"),
        "Program[Script][ExprStmt(Paren(Assign(=, PatObject([PatProp(Key(a), PatMember(Ident(obj), Key(x)))]), Ident(y))))]"
    );
}

#[test]
fn destructuring_rest_must_be_last() {
    assert!(parse_script("[...a, b] = c;").is_err());
    assert!(parse_script("({ ...a, b } = c);").is_err());
}

#[test]
fn shorthand_default_is_cover_only() {
    // `{ a = 1 }` is legal only where the object becomes a pattern.
    assert!(parse_script("({ a = 1 } = x);").is_ok());
    assert!(parse_script("({ a = 1 }) => 1;").is_ok());
    assert!(parse_script("x = { a = 1 };").is_err(), "value position");
}

#[test]
fn function_params_destructuring() {
    assert_eq!(
        dump_script("function f({a, b = 1}, [c], ...d) {}"),
        "Program[Script][Function(f, [PatObject([PatProp(Key(a), PatIdent(a)), PatProp(Key(b), PatAssign(PatIdent(b), Num(1)))]), PatArray([PatIdent(c)]), PatRest(PatIdent(d))], [])]"
    );
}

// ---- object literals, templates, chains ----------------------------------

#[test]
fn object_literal_forms() {
    let d = dump_script("({a, b: 1, [c]: 2, ...d, m() {}})");
    assert_eq!(
        d,
        "Program[Script][ExprStmt(Paren(Object([Shorthand(a), Prop(Key(b), Num(1)), Prop(KeyComp(Ident(c)), Num(2)), SpreadProp(Ident(d)), Method(Key(m), [], [])])))]"
    );
}

#[test]
fn template_and_tagged_template() {
    assert_eq!(
        dump_script("`a${b}c`"),
        "Program[Script][ExprStmt(Template([\"a\", \"c\"], [Ident(b)]))]"
    );
    assert_eq!(
        dump_script("f`x${y}`"),
        "Program[Script][ExprStmt(Tagged(Ident(f), Template([\"x\", \"\"], [Ident(y)])))]"
    );
}

#[test]
fn optional_chaining_and_new() {
    assert_eq!(
        dump_script("a?.b.c"),
        "Program[Script][ExprStmt(Member(OptMember(Ident(a), Key(b)), Key(c)))]"
    );
    assert_eq!(
        dump_script("new A.B()"),
        "Program[Script][ExprStmt(New(Member(Ident(A), Key(B)), []))]"
    );
}

// ---- classes ---------------------------------------------------------------

#[test]
fn class_members() {
    let d = dump_script(
        "class A extends B { #x = 1; static #y; m() {} static s() {} get g() {} static { f(); } }",
    );
    assert_eq!(
        d,
        "Program[Script][ClassDecl(A, Ident(B), [Field(KeyPriv(#x), Num(1)), StaticField(KeyPriv(#y)), Method(Key(m), [], []), StaticMethod(Key(s), [], []), Get(Key(g), [], []), StaticBlock[ExprStmt(Call(Ident(f), []))]])]"
    );
}

#[test]
fn class_errors() {
    assert!(
        parse_script("class A { #x; #x; }").is_err(),
        "duplicate private"
    );
    assert!(
        parse_script("class A { #constructor() {} }").is_err(),
        "reserved private name"
    );
    assert!(
        parse_script("class A { constructor() {} constructor() {} }").is_err(),
        "duplicate constructor"
    );
    assert!(
        parse_script("class A { get g(x) {} }").is_err(),
        "getter arity"
    );
}

// ---- statements ------------------------------------------------------------

#[test]
fn control_flow_dump() {
    assert_eq!(
        dump_script("if (a) b; else c;"),
        "Program[Script][If(Ident(a), ExprStmt(Ident(b)), ExprStmt(Ident(c)))]"
    );
    assert_eq!(
        dump_script("for (;;) break;"),
        "Program[Script][For(None, None, None, Break())]"
    );
    assert_eq!(
        dump_script("switch (x) { case 1: y; break; default: z; }"),
        "Program[Script][Switch(Ident(x), [Case(Num(1), [ExprStmt(Ident(y)), Break()]), Default[ExprStmt(Ident(z))]])]"
    );
}

#[test]
fn try_catch_optional_binding() {
    assert_eq!(
        dump_script("try { a } catch (e) { b } finally { c }"),
        "Program[Script][Try([ExprStmt(Ident(a))], Catch(PatIdent(e), [ExprStmt(Ident(b))]), Finally[ExprStmt(Ident(c))])]"
    );
    assert_eq!(
        dump_script("try { a } catch {}"),
        "Program[Script][Try([ExprStmt(Ident(a))], Catch(None, []))]"
    );
}

#[test]
fn labels_and_loops() {
    assert_eq!(
        dump_script("outer: for (;;) { break outer; }"),
        "Program[Script][Labeled(outer, For(None, None, None, Block[Break(outer)]))]"
    );
    assert!(parse_script("break;").is_err(), "bare break outside loop");
    assert!(
        parse_script("continue;").is_err(),
        "bare continue outside loop"
    );
    assert!(
        parse_script("outer: { continue outer; }").is_err(),
        "continue label must be a loop"
    );
}

#[test]
fn with_statement_and_strict() {
    assert_eq!(
        dump_script("with (a) { b }"),
        "Program[Script][With(Ident(a), Block[ExprStmt(Ident(b))])]"
    );
    let err = parse_script("\"use strict\"; with (a) {}").unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::StrictModeViolation);
}

#[test]
fn let_contextual_vs_expression() {
    assert_eq!(
        dump_script("let x = 1;"),
        "Program[Script][VarDecl(let, [Declar(PatIdent(x), Num(1))])]"
    );
    assert_eq!(
        dump_script("let + 1"),
        "Program[Script][ExprStmt(Binary(+, Ident(let), Num(1)))]"
    );
}

// ---- ASI --------------------------------------------------------------------

#[test]
fn asi_simple_and_do_while() {
    assert_eq!(
        dump_script("x\ny"),
        "Program[Script][ExprStmt(Ident(x)), ExprStmt(Ident(y))]"
    );
    assert_eq!(
        dump_script("do x(); while (y) z"),
        "Program[Script][DoWhile(ExprStmt(Call(Ident(x), [])), Ident(y)), ExprStmt(Ident(z))]"
    );
}

#[test]
fn asi_continue_label_restricted() {
    let d = dump_script("a: while (1) { continue\na }");
    assert!(
        d.contains("Continue(), ExprStmt(Ident(a))"),
        "label after newline is a new statement, got {}",
        d
    );
}

#[test]
fn throw_newline_is_error() {
    let err = parse_script("throw\nx").unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::UnexpectedToken);
    assert_eq!(err.span.start, 6);
}

// ---- error spans -------------------------------------------------------------

#[test]
fn error_span_binding_target() {
    let err = parse_script("let 5 = x").unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::UnexpectedToken);
    assert_eq!(err.span.start, 4);
    assert_eq!(err.span.end, 5);
}

#[test]
fn error_span_nullish_mix() {
    let err = parse_script("a ?? b || c").unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::MixingNullishLogical);
    assert_eq!(err.span.start, 7, "error points at `||`");
    assert_eq!(err.span.end, 9);
}

#[test]
fn error_span_number_chain() {
    let err = parse_script("1.2.3").unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::UnexpectedToken);
    assert_eq!(err.span.start, 3);
}

// ---- module syntax round-trip --------------------------------------------------

#[test]
fn module_roundtrip_debug_dump() {
    let src = concat!(
        "import def from \"m\";\n",
        "import * as ns from \"n\";\n",
        "import { a as b, c } from \"p\";\n",
        "export { x as y };\n",
        "export * from \"q\";\n",
        "export * as z from \"r\";\n",
        "export default 42;\n",
    );
    let d = dump_module(src);
    assert_eq!(
        d,
        concat!(
            "Program[Module][",
            "ImportDecl([ImportDefault(def)], \"m\"), ",
            "ImportDecl([ImportNamespace(ns)], \"n\"), ",
            "ImportDecl([ImportNamed(a, b), ImportNamed(c, c)], \"p\"), ",
            "ExportNamed([ExportAs(x, y)]), ",
            "ExportAll(None, \"q\"), ",
            "ExportAll(z, \"r\"), ",
            "ExportDefault(Num(42))]"
        )
    );
}

#[test]
fn module_export_declarations() {
    assert_eq!(
        dump_module("export var v = 1;"),
        "Program[Module][ExportDecl(VarDecl(var, [Declar(PatIdent(v), Num(1))]))]"
    );
    assert_eq!(
        dump_module("export default function () {}"),
        "Program[Module][ExportDefault(Function(None, [], []))]"
    );
    assert_eq!(
        dump_module("export function f() {}"),
        "Program[Module][ExportDecl(Function(f, [], []))]"
    );
}

#[test]
fn module_is_strict() {
    // Modules are always strict: `with` and legacy octal fail without a
    // "use strict" directive.
    assert!(parse_module("with (a) {}").is_err());
    let err = parse_module("let x = 0755;").unwrap_err();
    assert_eq!(err.kind, SyntaxErrorKind::StrictModeViolation);
}
