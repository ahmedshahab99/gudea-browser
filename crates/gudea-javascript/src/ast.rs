//! AST for the GUDEA JavaScript parser.
//!
//! Boxed tree (b03 §4: the AST is short-lived and top-down consumed; revisit
//! with an arena on profiling). **Every node carries a [`Span`]** with byte
//! offsets into the source. Numeric literals keep raw text.
//!
//! Deviation from b03 §4 ("binding patterns and assignment targets are
//! distinct shapes"): one [`Pattern`] enum is used, and the binding vs.
//! assignment distinction is enforced as an early error at conversion time
//! ([`Pattern::Member`] is rejected in binding positions). This keeps the
//! cover-grammar reinterpretation simple; documented here per the honesty
//! rule.
//!
//! # Coverage and status
//!
//! - Expressions, statements, patterns, classes, modules — **Implemented and
//!   tested** (parsed; not evaluated — execution is **Planned**).
//! - `to_debug_string` structural serializer — **Implemented and tested**
//!   (debug/test tooling, *not* a source printer; the printer for
//!   `Function.prototype.toString` is **Planned**).
//! - `Atom` interning — **Planned** (names are `String` for now).
//! - `LineMap` offset→line/column — **Planned**.

use crate::span::Span;

/// An identifier occurrence (binding, reference, label).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ident {
    /// Decoded name (escapes resolved).
    pub name: String,
    /// Source span.
    pub span: Span,
}

/// Goal the source was parsed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramKind {
    /// Classic script (sloppy allowed).
    Script,
    /// ES module (always strict).
    Module,
}

/// A parsed program.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// Script or Module.
    pub kind: ProgramKind,
    /// Top-level statements / module items.
    pub body: Vec<Stmt>,
    /// Whole-source span.
    pub span: Span,
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

/// Unary prefix operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Delete,
    Void,
    Typeof,
    Plus,
    Minus,
    BitNot,
    Not,
}

/// Update operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOp {
    Inc,
    Dec,
}

/// Binary operator (non-logical).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Shl,
    Shr,
    Ushr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    NotEq,
    StrictEq,
    StrictNotEq,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Instanceof,
}

/// Logical / coalescing operator (own node class in the AST).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalOp {
    And,
    Or,
    Coalesce,
}

/// Assignment operator (plain `=` and compounds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Shl,
    Shr,
    Ushr,
    BitAnd,
    BitOr,
    BitXor,
    And,
    Or,
    Coalesce,
}

impl UnaryOp {
    /// Source spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            UnaryOp::Delete => "delete",
            UnaryOp::Void => "void",
            UnaryOp::Typeof => "typeof",
            UnaryOp::Plus => "+",
            UnaryOp::Minus => "-",
            UnaryOp::BitNot => "~",
            UnaryOp::Not => "!",
        }
    }
}

impl UpdateOp {
    /// Source spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            UpdateOp::Inc => "++",
            UpdateOp::Dec => "--",
        }
    }
}

impl BinaryOp {
    /// Source spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Mod => "%",
            BinaryOp::Pow => "**",
            BinaryOp::Shl => "<<",
            BinaryOp::Shr => ">>",
            BinaryOp::Ushr => ">>>",
            BinaryOp::BitAnd => "&",
            BinaryOp::BitOr => "|",
            BinaryOp::BitXor => "^",
            BinaryOp::Eq => "==",
            BinaryOp::NotEq => "!=",
            BinaryOp::StrictEq => "===",
            BinaryOp::StrictNotEq => "!==",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Ge => ">=",
            BinaryOp::In => "in",
            BinaryOp::Instanceof => "instanceof",
        }
    }
}

impl LogicalOp {
    /// Source spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            LogicalOp::And => "&&",
            LogicalOp::Or => "||",
            LogicalOp::Coalesce => "??",
        }
    }
}

impl AssignOp {
    /// Source spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            AssignOp::Assign => "=",
            AssignOp::Add => "+=",
            AssignOp::Sub => "-=",
            AssignOp::Mul => "*=",
            AssignOp::Div => "/=",
            AssignOp::Mod => "%=",
            AssignOp::Pow => "**=",
            AssignOp::Shl => "<<=",
            AssignOp::Shr => ">>=",
            AssignOp::Ushr => ">>>=",
            AssignOp::BitAnd => "&=",
            AssignOp::BitOr => "|=",
            AssignOp::BitXor => "^=",
            AssignOp::And => "&&=",
            AssignOp::Or => "||=",
            AssignOp::Coalesce => "??=",
        }
    }
}

/// Property key (object literals, classes, member expressions).
#[derive(Debug, Clone, PartialEq)]
pub enum PropKey {
    /// `name` (identifier-name spelling; keywords allowed).
    Ident(Ident),
    /// `"string"` / `'string'`.
    Str { cooked: String, span: Span },
    /// Numeric key, raw text kept.
    Num { raw: String, span: Span },
    /// `[expr]`.
    Computed {
        /// Index expression.
        expr: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// `#name` (class members only).
    Private { name: String, span: Span },
}

/// One template chunk between substitutions.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateChunk {
    /// Raw source between the delimiters.
    pub raw: String,
    /// Cooked value; `None` when escapes were malformed (legal only in
    /// tagged templates — the parser enforces it).
    pub cooked: Option<String>,
    /// Source span of the chunk (delimiters excluded).
    pub span: Span,
}

/// A template literal: chunks `c0 ${ e0 } c1 ${ e1 } c2 ...`.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateExpr {
    /// Cooked/raw chunks; always `substitutions.len() + 1` entries.
    pub chunks: Vec<TemplateChunk>,
    /// Substitution expressions in order.
    pub substitutions: Vec<Expr>,
    /// Whole template span (backtick to backtick).
    pub span: Span,
}

/// `...expr` spread (array/call arguments, object literals).
#[derive(Debug, Clone, PartialEq)]
pub struct Spread {
    /// Spread expression.
    pub argument: Expr,
    /// Source span.
    pub span: Span,
}

/// Array literal (elements may be `None` for holes; spread is `Expr::Spread`).
#[derive(Debug, Clone, PartialEq)]
pub struct ArrayLit {
    /// Elements, `None` = elision.
    pub elements: Vec<Option<Expr>>,
    /// Source span.
    pub span: Span,
}

/// What kind of method a [`MethodDef`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodKind {
    /// Ordinary method (incl. constructors — the parser marks those).
    Method,
    /// `get key() {}`.
    Get,
    /// `set key(v) {}`.
    Set,
    /// `constructor(...)` in a class body.
    Constructor,
}

/// A method definition (object literals and class bodies).
#[derive(Debug, Clone, PartialEq)]
pub struct MethodDef {
    /// Method key.
    pub key: PropKey,
    /// Method/Get/Set/Constructor.
    pub kind: MethodKind,
    /// `static` (class bodies only).
    pub is_static: bool,
    /// `async` method.
    pub is_async: bool,
    /// Generator method (`*m() {}`).
    pub is_generator: bool,
    /// Parameters (patterns, incl. defaults/rest).
    pub params: Vec<Pattern>,
    /// Body statements.
    pub body: Vec<Stmt>,
    /// Source span.
    pub span: Span,
}

/// Object literal property.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectProp {
    /// `{ key: value }`.
    Prop {
        /// Property key.
        key: PropKey,
        /// Value expression.
        value: Expr,
        /// Source span.
        span: Span,
    },
    /// `{ name }` shorthand.
    Shorthand {
        /// The name.
        name: Ident,
        /// Source span.
        span: Span,
    },
    /// `{ name = value }` — only legal where the object is a destructuring
    /// cover; kept until the parser decides (cover grammar, b02 §5).
    ShorthandDefault {
        /// The name (also the assignment target).
        name: Ident,
        /// Default value expression.
        value: Expr,
        /// Source span.
        span: Span,
    },
    /// Method / getter / setter / generator / async method.
    Method {
        /// The method definition.
        method: MethodDef,
    },
    /// `{ ...spread }`.
    Spread {
        /// Spread expression.
        spread: Spread,
    },
}

/// Object literal.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectLit {
    /// Properties in order.
    pub props: Vec<ObjectProp>,
    /// Source span.
    pub span: Span,
}

/// Function kind classification is expressed via `is_async`/`is_generator`
/// on [`Function`] and [`MethodDef`].
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    /// Name (`None` for anonymous function expressions).
    pub name: Option<Ident>,
    /// `async function`.
    pub is_async: bool,
    /// `function*`.
    pub is_generator: bool,
    /// Parameters.
    pub params: Vec<Pattern>,
    /// Body statements.
    pub body: Vec<Stmt>,
    /// Source span.
    pub span: Span,
}

/// Arrow function body: concise expression or block.
#[derive(Debug, Clone, PartialEq)]
pub enum ArrowBody {
    /// `=> expr`.
    Expr(Expr),
    /// `=> { ... }`.
    Block(Vec<Stmt>),
}

/// Arrow function (incl. async).
#[derive(Debug, Clone, PartialEq)]
pub struct ArrowFn {
    /// `async x => ...`.
    pub is_async: bool,
    /// Parameters (cover-grammar resolved).
    pub params: Vec<Pattern>,
    /// Body.
    pub body: ArrowBody,
    /// Source span.
    pub span: Span,
}

/// Class member.
#[derive(Debug, Clone, PartialEq)]
pub enum ClassMember {
    /// Method / getter / setter / constructor / generator / async.
    Method(MethodDef),
    /// `#x = init` / `x;` field.
    Field {
        /// Field key (incl. private).
        key: PropKey,
        /// `static` field.
        is_static: bool,
        /// Initializer.
        value: Option<Expr>,
        /// Source span.
        span: Span,
    },
    /// `static { ... }` block.
    StaticBlock {
        /// Statements.
        body: Vec<Stmt>,
        /// Source span.
        span: Span,
    },
}

/// Class declaration or expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    /// Binding name (`None` for anonymous class expressions).
    pub name: Option<Ident>,
    /// `extends` clause.
    pub super_class: Option<Expr>,
    /// Members.
    pub members: Vec<ClassMember>,
    /// Source span.
    pub span: Span,
}

/// Pattern: binding pattern or assignment target (see module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    /// Plain identifier binding / target.
    Ident(Ident),
    /// `[a, , b, ...rest]`; holes are `None`.
    Array {
        /// Elements (may be `Pattern::Rest` in the last slot).
        elements: Vec<Option<Pattern>>,
        /// Source span.
        span: Span,
    },
    /// `{ a, b: p, [c]: q = 1, ...rest }`.
    Object {
        /// Properties.
        props: Vec<ObjectPatProp>,
        /// `...rest` tail.
        rest: Option<Box<Pattern>>,
        /// Source span.
        span: Span,
    },
    /// `target = default`.
    Assign {
        /// Target pattern.
        target: Box<Pattern>,
        /// Default expression.
        value: Expr,
        /// Source span.
        span: Span,
    },
    /// `...target` (rest element).
    Rest {
        /// Rest target.
        target: Box<Pattern>,
        /// Source span.
        span: Span,
    },
    /// `obj.prop` / `obj[expr]` — assignment targets only (rejected in
    /// binding positions as an early error).
    Member {
        /// Object expression.
        object: Expr,
        /// Property key.
        property: PropKey,
        /// `?.` chain (illegal as target — caught by early error).
        optional: bool,
        /// Source span.
        span: Span,
    },
}

/// Object-pattern property.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectPatProp {
    /// `{ key: pattern }` (shorthand uses a `Pattern::Ident` value).
    Prop {
        /// Property key.
        key: PropKey,
        /// Bound pattern.
        value: Pattern,
        /// Source span.
        span: Span,
    },
    /// `{ ...rest }`.
    Rest {
        /// Rest pattern (identifier or member).
        target: Pattern,
        /// Source span.
        span: Span,
    },
}

/// Expression node.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Identifier reference.
    Ident(Ident),
    /// Numeric literal (raw text).
    Num {
        /// Raw source text.
        raw: String,
        /// Source span.
        span: Span,
    },
    /// String literal.
    Str {
        /// Raw text between quotes.
        raw: String,
        /// Cooked value.
        cooked: String,
        /// Source span.
        span: Span,
    },
    /// `true` / `false`.
    Bool {
        /// Value.
        value: bool,
        /// Source span.
        span: Span,
    },
    /// `null`.
    Null {
        /// Source span.
        span: Span,
    },
    /// `this`.
    This {
        /// Source span.
        span: Span,
    },
    /// `super` (call or member base; placement checked as early error).
    Super {
        /// Source span.
        span: Span,
    },
    /// `new.target`.
    NewTarget {
        /// Source span.
        span: Span,
    },
    /// `import.meta` (module only).
    ImportMeta {
        /// Source span.
        span: Span,
    },
    /// `import(expr)`.
    ImportCall {
        /// Source expression.
        source: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// `/pattern/flags`.
    Regex {
        /// Pattern text (raw).
        pattern: String,
        /// Flags text.
        flags: String,
        /// Source span.
        span: Span,
    },
    /// Template literal.
    Template(Box<TemplateExpr>),
    /// Array literal.
    Array(Box<ArrayLit>),
    /// Object literal.
    Object(Box<ObjectLit>),
    /// Function expression.
    Function(Box<Function>),
    /// Arrow function.
    Arrow(Box<ArrowFn>),
    /// Class expression.
    Class(Box<Class>),
    /// Parenthesized expression (kept for cover-grammar fidelity).
    Paren {
        /// Inner expression.
        inner: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// `...expr` (legal only as array/call argument; validated by parser).
    Spread(Box<Spread>),
    /// Prefix unary (`delete`, `void`, `typeof`, `+ - ~ !`).
    Unary {
        /// Operator.
        op: UnaryOp,
        /// Operand.
        argument: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// `++`/`--`, prefix or postfix.
    Update {
        /// Operator.
        op: UpdateOp,
        /// `true` for `++x`, `false` for `x++`.
        prefix: bool,
        /// Operand.
        argument: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// Binary operator.
    Binary {
        /// Operator.
        op: BinaryOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// `&&`, `||`, `??`.
    Logical {
        /// Operator.
        op: LogicalOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// Assignment; target already pattern-resolved (see module docs).
    Assign {
        /// Operator (`=`, `+=`, `&&=`, `??=`, ...).
        op: AssignOp,
        /// Target pattern.
        target: Box<Pattern>,
        /// Right-hand side.
        value: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// `test ? consequent : alternate`.
    Cond {
        /// Condition.
        test: Box<Expr>,
        /// Then-branch.
        consequent: Box<Expr>,
        /// Else-branch.
        alternate: Box<Expr>,
        /// Source span.
        span: Span,
    },
    /// Comma expression.
    Sequence {
        /// Expressions in order.
        exprs: Vec<Expr>,
        /// Source span.
        span: Span,
    },
    /// Call expression; `optional` marks `f?.()`.
    Call {
        /// Callee.
        callee: Box<Expr>,
        /// Arguments (spread = `Expr::Spread`).
        args: Vec<Expr>,
        /// `?.(` call.
        optional: bool,
        /// Source span.
        span: Span,
    },
    /// `new Callee(args)`.
    New {
        /// Callee.
        callee: Box<Expr>,
        /// Arguments.
        args: Vec<Expr>,
        /// Source span.
        span: Span,
    },
    /// Member access; `optional` marks `a?.b`.
    Member {
        /// Object.
        object: Box<Expr>,
        /// Property key (`Ident` or `Computed`).
        property: PropKey,
        /// `?.` access.
        optional: bool,
        /// Source span.
        span: Span,
    },
    /// Tagged template: `` tag`...` ``.
    TaggedTemplate {
        /// Tag expression.
        tag: Box<Expr>,
        /// Template.
        template: Box<TemplateExpr>,
        /// Source span.
        span: Span,
    },
    /// `yield` / `yield*`.
    Yield {
        /// Argument expression, if any.
        argument: Option<Box<Expr>>,
        /// `yield*`.
        delegate: bool,
        /// Source span.
        span: Span,
    },
    /// `await expr`.
    Await {
        /// Operand.
        argument: Box<Expr>,
        /// Source span.
        span: Span,
    },
}

// ---------------------------------------------------------------------------
// Patterns: see `Pattern` above (shared binding/assignment shape).
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Statements
// ---------------------------------------------------------------------------

/// `var` / `let` / `const`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind {
    /// `var`.
    Var,
    /// `let`.
    Let,
    /// `const`.
    Const,
}

impl VarKind {
    /// Source spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            VarKind::Var => "var",
            VarKind::Let => "let",
            VarKind::Const => "const",
        }
    }
}

/// One declarator: `pat = init`.
#[derive(Debug, Clone, PartialEq)]
pub struct Declarator {
    /// Binding pattern.
    pub pat: Pattern,
    /// Initializer.
    pub init: Option<Expr>,
    /// Source span.
    pub span: Span,
}

/// Variable declaration (statement or `for` initializer).
#[derive(Debug, Clone, PartialEq)]
pub struct VarDecl {
    /// `var`/`let`/`const`.
    pub kind: VarKind,
    /// Declarators.
    pub decls: Vec<Declarator>,
    /// Source span.
    pub span: Span,
}

/// `for` initializer.
#[derive(Debug, Clone, PartialEq)]
pub enum ForInit {
    /// `for (var/let/const ...)`.
    Var(VarDecl),
    /// `for (expr; ...)`.
    Expr(Expr),
}

/// `case test: body` / `default: body`.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    /// `case` test; `None` for `default`.
    pub test: Option<Expr>,
    /// Case body statements.
    pub body: Vec<Stmt>,
    /// Source span.
    pub span: Span,
}

/// `catch (param) { ... }` (param optional).
#[derive(Debug, Clone, PartialEq)]
pub struct CatchClause {
    /// Catch parameter pattern (`None` = `catch {}`).
    pub param: Option<Pattern>,
    /// Catch body.
    pub body: Vec<Stmt>,
    /// Source span.
    pub span: Span,
}

/// Statement node.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// Expression statement.
    Expr {
        /// Expression.
        expr: Expr,
        /// Source span (includes the semicolon).
        span: Span,
    },
    /// `{ ... }`.
    Block {
        /// Statements.
        body: Vec<Stmt>,
        /// Source span.
        span: Span,
    },
    /// `;`.
    Empty {
        /// Source span.
        span: Span,
    },
    /// `var`/`let`/`const` declaration.
    VarDecl {
        /// Declaration.
        decl: VarDecl,
        /// Source span.
        span: Span,
    },
    /// `if (test) ... else ...`.
    If {
        /// Condition.
        test: Expr,
        /// Then-branch.
        consequent: Box<Stmt>,
        /// Else-branch.
        alternate: Option<Box<Stmt>>,
        /// Source span.
        span: Span,
    },
    /// Classic `for`.
    For {
        /// Initializer.
        init: Option<ForInit>,
        /// Test expression.
        test: Option<Expr>,
        /// Update expression.
        update: Option<Expr>,
        /// Body.
        body: Box<Stmt>,
        /// Source span.
        span: Span,
    },
    /// `for (target in obj)`.
    ForIn {
        /// Iteration target pattern.
        target: Pattern,
        /// Iterated expression.
        object: Expr,
        /// Body.
        body: Box<Stmt>,
        /// Source span.
        span: Span,
    },
    /// `for [[await] (target of obj)]`.
    ForOf {
        /// Iteration target pattern.
        target: Pattern,
        /// Iterated expression.
        object: Expr,
        /// Body.
        body: Box<Stmt>,
        /// `for await (... of ...)`.
        is_await: bool,
        /// Source span.
        span: Span,
    },
    /// `while (test) body`.
    While {
        /// Test.
        test: Expr,
        /// Body.
        body: Box<Stmt>,
        /// Source span.
        span: Span,
    },
    /// `do body while (test)`.
    DoWhile {
        /// Body.
        body: Box<Stmt>,
        /// Test.
        test: Expr,
        /// Source span.
        span: Span,
    },
    /// `switch`.
    Switch {
        /// Discriminant.
        discriminant: Expr,
        /// Cases.
        cases: Vec<SwitchCase>,
        /// Source span.
        span: Span,
    },
    /// `try` with `catch` and/or `finally`.
    Try {
        /// Try block.
        block: Vec<Stmt>,
        /// Catch clause.
        handler: Option<CatchClause>,
        /// Finally block.
        finalizer: Option<Vec<Stmt>>,
        /// Source span.
        span: Span,
    },
    /// `throw expr`.
    Throw {
        /// Thrown expression.
        argument: Expr,
        /// Source span.
        span: Span,
    },
    /// `return [expr]`.
    Return {
        /// Returned expression (restricted production).
        argument: Option<Expr>,
        /// Source span.
        span: Span,
    },
    /// `break [label]`.
    Break {
        /// Label.
        label: Option<Ident>,
        /// Source span.
        span: Span,
    },
    /// `continue [label]`.
    Continue {
        /// Label.
        label: Option<Ident>,
        /// Source span.
        span: Span,
    },
    /// `label: stmt`.
    Labeled {
        /// Label name.
        label: Ident,
        /// Labeled statement.
        body: Box<Stmt>,
        /// Source span.
        span: Span,
    },
    /// `with (obj) stmt` (parsed; strict-mode error is an early error).
    With {
        /// Object expression.
        object: Expr,
        /// Body.
        body: Box<Stmt>,
        /// Source span.
        span: Span,
    },
    /// `debugger`.
    Debugger {
        /// Source span.
        span: Span,
    },
    /// Function declaration.
    FunctionDecl(Function),
    /// Class declaration.
    ClassDecl(Class),
    /// `import ...`.
    Import(ImportDecl),
    /// `export ...`.
    Export(ExportDecl),
}

// ---------------------------------------------------------------------------
// Modules
// ---------------------------------------------------------------------------

/// Name forms in module clauses (`as` names can be strings).
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleName {
    /// Identifier.
    Ident(Ident),
    /// `"string-name"`.
    Str {
        /// Cooked value.
        cooked: String,
        /// Source span.
        span: Span,
    },
}

/// Import specifier.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportSpecifier {
    /// `import local from ...`.
    Default {
        /// Local binding.
        local: Ident,
        /// Source span.
        span: Span,
    },
    /// `import * as local from ...`.
    Namespace {
        /// Local binding.
        local: Ident,
        /// Source span.
        span: Span,
    },
    /// `import { imported as local } from ...`.
    Named {
        /// Imported name.
        imported: ModuleName,
        /// Local binding.
        local: Ident,
        /// Source span.
        span: Span,
    },
}

/// `import ... from "source"`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportDecl {
    /// Specifiers (empty = side-effect import).
    pub specifiers: Vec<ImportSpecifier>,
    /// Module source text (cooked).
    pub source: String,
    /// Source span.
    pub span: Span,
}

/// `export { local as exported }`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSpecifier {
    /// Local/exported-from name.
    pub local: ModuleName,
    /// Exported name.
    pub exported: ModuleName,
    /// Source span.
    pub span: Span,
}

/// `export default ...`.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportDefaultDecl {
    /// `export default expr;`.
    Expr(Expr),
    /// `export default function ...`.
    Function(Function),
    /// `export default class ...`.
    Class(Class),
}

/// `export` declaration.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportDecl {
    /// `export { a, b as c } [from "m"]`.
    Named {
        /// Specifiers.
        specifiers: Vec<ExportSpecifier>,
        /// Re-export source.
        source: Option<String>,
        /// Source span.
        span: Span,
    },
    /// `export * [as ns] from "m"`.
    All {
        /// `as ns` namespace alias.
        namespace: Option<Ident>,
        /// Source module.
        source: String,
        /// Source span.
        span: Span,
    },
    /// `export default ...`.
    Default {
        /// Default export.
        decl: ExportDefaultDecl,
        /// Source span.
        span: Span,
    },
    /// `export var/function/class/...`.
    Decl {
        /// The declaration statement (VarDecl/FunctionDecl/ClassDecl).
        decl: Box<Stmt>,
        /// Source span.
        span: Span,
    },
}

// ---------------------------------------------------------------------------
// Debug serializer (structural dump; used by the test-suite "round-trip")
// ---------------------------------------------------------------------------

/// Serialize a program to a deterministic structural dump.
///
/// This is a *debug* format for tests and tooling — not source code and not
/// a stable API. A source printer (for `Function.prototype.toString`) is
/// **Planned**.
pub fn to_debug_string(program: &Program) -> String {
    let mut out = String::new();
    dump_program(program, &mut out);
    out
}

impl Program {
    /// Structural debug dump (see [`to_debug_string`]).
    pub fn to_debug_string(&self) -> String {
        to_debug_string(self)
    }
}

fn w(out: &mut String, s: &str) {
    out.push_str(s);
}

fn dump_program(p: &Program, out: &mut String) {
    w(out, "Program[");
    w(out, match p.kind {
        ProgramKind::Script => "Script]",
        ProgramKind::Module => "Module]",
    });
    dump_stmt_list(&p.body, out);
}

fn dump_stmt_list(list: &[Stmt], out: &mut String) {
    w(out, "[");
    for (i, s) in list.iter().enumerate() {
        if i > 0 {
            w(out, ", ");
        }
        dump_stmt(s, out);
    }
    w(out, "]");
}

fn dump_expr_list(list: &[Expr], out: &mut String) {
    w(out, "[");
    for (i, e) in list.iter().enumerate() {
        if i > 0 {
            w(out, ", ");
        }
        dump_expr(e, out);
    }
    w(out, "]");
}

fn dump_opt_expr(e: &Option<Expr>, out: &mut String) {
    match e {
        Some(e) => dump_expr(e, out),
        None => w(out, "None"),
    }
}

fn dump_stmt(s: &Stmt, out: &mut String) {
    match s {
        Stmt::Expr { expr, .. } => {
            w(out, "ExprStmt(");
            dump_expr(expr, out);
            w(out, ")");
        }
        Stmt::Block { body, .. } => {
            w(out, "Block");
            dump_stmt_list(body, out);
        }
        Stmt::Empty { .. } => w(out, "Empty"),
        Stmt::VarDecl { decl, .. } => dump_var_decl(decl, out),
        Stmt::If {
            test,
            consequent,
            alternate,
            ..
        } => {
            w(out, "If(");
            dump_expr(test, out);
            w(out, ", ");
            dump_stmt(consequent, out);
            if let Some(alt) = alternate {
                w(out, ", ");
                dump_stmt(alt, out);
            }
            w(out, ")");
        }
        Stmt::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            w(out, "For(");
            match init {
                Some(ForInit::Var(d)) => dump_var_decl(d, out),
                Some(ForInit::Expr(e)) => dump_expr(e, out),
                None => w(out, "None"),
            }
            w(out, ", ");
            dump_opt_expr(test, out);
            w(out, ", ");
            dump_opt_expr(update, out);
            w(out, ", ");
            dump_stmt(body, out);
            w(out, ")");
        }
        Stmt::ForIn {
            target,
            object,
            body,
            ..
        } => {
            w(out, "ForIn(");
            dump_pattern(target, out);
            w(out, ", ");
            dump_expr(object, out);
            w(out, ", ");
            dump_stmt(body, out);
            w(out, ")");
        }
        Stmt::ForOf {
            target,
            object,
            body,
            is_await,
            ..
        } => {
            w(out, if *is_await { "ForOfAwait(" } else { "ForOf(" });
            dump_pattern(target, out);
            w(out, ", ");
            dump_expr(object, out);
            w(out, ", ");
            dump_stmt(body, out);
            w(out, ")");
        }
        Stmt::While { test, body, .. } => {
            w(out, "While(");
            dump_expr(test, out);
            w(out, ", ");
            dump_stmt(body, out);
            w(out, ")");
        }
        Stmt::DoWhile { body, test, .. } => {
            w(out, "DoWhile(");
            dump_stmt(body, out);
            w(out, ", ");
            dump_expr(test, out);
            w(out, ")");
        }
        Stmt::Switch {
            discriminant,
            cases,
            ..
        } => {
            w(out, "Switch(");
            dump_expr(discriminant, out);
            w(out, ", [");
            for (i, c) in cases.iter().enumerate() {
                if i > 0 {
                    w(out, ", ");
                }
                match &c.test {
                    Some(t) => {
                        w(out, "Case(");
                        dump_expr(t, out);
                        w(out, ", ");
                        dump_stmt_list(&c.body, out);
                        w(out, ")");
                    }
                    None => {
                        w(out, "Default");
                        dump_stmt_list(&c.body, out);
                    }
                }
            }
            w(out, "])");
        }
        Stmt::Try {
            block,
            handler,
            finalizer,
            ..
        } => {
            w(out, "Try(");
            dump_stmt_list(block, out);
            if let Some(h) = handler {
                w(out, ", Catch(");
                match &h.param {
                    Some(p) => dump_pattern(p, out),
                    None => w(out, "None"),
                }
                w(out, ", ");
                dump_stmt_list(&h.body, out);
                w(out, ")");
            }
            if let Some(f) = finalizer {
                w(out, ", Finally");
                dump_stmt_list(f, out);
            }
            w(out, ")");
        }
        Stmt::Throw { argument, .. } => {
            w(out, "Throw(");
            dump_expr(argument, out);
            w(out, ")");
        }
        Stmt::Return { argument, .. } => {
            w(out, "Return(");
            if let Some(a) = argument {
                dump_expr(a, out);
            }
            w(out, ")");
        }
        Stmt::Break { label, .. } => {
            w(out, "Break(");
            if let Some(l) = label {
                w(out, &l.name);
            }
            w(out, ")");
        }
        Stmt::Continue { label, .. } => {
            w(out, "Continue(");
            if let Some(l) = label {
                w(out, &l.name);
            }
            w(out, ")");
        }
        Stmt::Labeled { label, body, .. } => {
            w(out, "Labeled(");
            w(out, &label.name);
            w(out, ", ");
            dump_stmt(body, out);
            w(out, ")");
        }
        Stmt::With { object, body, .. } => {
            w(out, "With(");
            dump_expr(object, out);
            w(out, ", ");
            dump_stmt(body, out);
            w(out, ")");
        }
        Stmt::Debugger { .. } => w(out, "Debugger"),
        Stmt::FunctionDecl(f) => dump_function(f, out),
        Stmt::ClassDecl(c) => {
            w(out, "ClassDecl");
            dump_class(c, out);
        }
        Stmt::Import(d) => dump_import(d, out),
        Stmt::Export(d) => dump_export(d, out),
    }
}

fn dump_var_decl(d: &VarDecl, out: &mut String) {
    w(out, "VarDecl(");
    w(out, d.kind.as_str());
    w(out, ", [");
    for (i, decl) in d.decls.iter().enumerate() {
        if i > 0 {
            w(out, ", ");
        }
        w(out, "Declar(");
        dump_pattern(&decl.pat, out);
        if let Some(init) = &decl.init {
            w(out, ", ");
            dump_expr(init, out);
        }
        w(out, ")");
    }
    w(out, "])");
}

fn dump_pattern(p: &Pattern, out: &mut String) {
    match p {
        Pattern::Ident(id) => {
            w(out, "PatIdent(");
            w(out, &id.name);
            w(out, ")");
        }
        Pattern::Array { elements, .. } => {
            w(out, "PatArray([");
            for (i, e) in elements.iter().enumerate() {
                if i > 0 {
                    w(out, ", ");
                }
                match e {
                    Some(p) => dump_pattern(p, out),
                    None => w(out, "_"),
                }
            }
            w(out, "])");
        }
        Pattern::Object { props, rest, .. } => {
            w(out, "PatObject([");
            for (i, prop) in props.iter().enumerate() {
                if i > 0 {
                    w(out, ", ");
                }
                match prop {
                    ObjectPatProp::Prop { key, value, .. } => {
                        w(out, "PatProp(");
                        dump_key(key, out);
                        w(out, ", ");
                        dump_pattern(value, out);
                        w(out, ")");
                    }
                    ObjectPatProp::Rest { target, .. } => {
                        w(out, "PatObjRest(");
                        dump_pattern(target, out);
                        w(out, ")");
                    }
                }
            }
            w(out, "]");
            if let Some(r) = rest {
                w(out, ", ");
                dump_pattern(r, out);
            }
            w(out, ")");
        }
        Pattern::Assign { target, value, .. } => {
            w(out, "PatAssign(");
            dump_pattern(target, out);
            w(out, ", ");
            dump_expr(value, out);
            w(out, ")");
        }
        Pattern::Rest { target, .. } => {
            w(out, "PatRest(");
            dump_pattern(target, out);
            w(out, ")");
        }
        Pattern::Member {
            object,
            property,
            optional,
            ..
        } => {
            w(out, if *optional { "PatOptMember(" } else { "PatMember(" });
            dump_expr(object, out);
            w(out, ", ");
            dump_key(property, out);
            w(out, ")");
        }
    }
}

fn dump_key(k: &PropKey, out: &mut String) {
    match k {
        PropKey::Ident(id) => {
            w(out, "Key(");
            w(out, &id.name);
            w(out, ")");
        }
        PropKey::Str { cooked, .. } => {
            w(out, "KeyStr(");
            w(out, &format!("{:?}", cooked));
            w(out, ")");
        }
        PropKey::Num { raw, .. } => {
            w(out, "KeyNum(");
            w(out, raw);
            w(out, ")");
        }
        PropKey::Computed { expr, .. } => {
            w(out, "KeyComp(");
            dump_expr(expr, out);
            w(out, ")");
        }
        PropKey::Private { name, .. } => {
            w(out, "KeyPriv(#");
            w(out, name);
            w(out, ")");
        }
    }
}

fn dump_function(f: &Function, out: &mut String) {
    w(
        out,
        match (f.is_async, f.is_generator) {
            (false, false) => "Function(",
            (true, false) => "AsyncFunction(",
            (false, true) => "GenFunction(",
            (true, true) => "AsyncGenFunction(",
        },
    );
    match &f.name {
        Some(n) => w(out, &n.name),
        None => w(out, "None"),
    }
    w(out, ", ");
    dump_pattern_slice(&f.params, out);
    w(out, ", ");
    dump_stmt_list(&f.body, out);
    w(out, ")");
}

fn dump_pattern_slice(list: &[Pattern], out: &mut String) {
    w(out, "[");
    for (i, p) in list.iter().enumerate() {
        if i > 0 {
            w(out, ", ");
        }
        dump_pattern(p, out);
    }
    w(out, "]");
}

fn dump_method(m: &MethodDef, out: &mut String) {
    if m.is_static {
        w(out, "Static");
    }
    if m.is_async {
        w(out, "Async");
    }
    if m.is_generator {
        w(out, "Gen");
    }
    match m.kind {
        MethodKind::Method => w(out, "Method("),
        MethodKind::Get => w(out, "Get("),
        MethodKind::Set => w(out, "Set("),
        MethodKind::Constructor => w(out, "Ctor("),
    }
    if m.kind != MethodKind::Constructor {
        dump_key(&m.key, out);
        w(out, ", ");
    }
    dump_pattern_slice(&m.params, out);
    w(out, ", ");
    dump_stmt_list(&m.body, out);
    w(out, ")");
}

fn dump_class(c: &Class, out: &mut String) {
    w(out, "(");
    match &c.name {
        Some(n) => w(out, &n.name),
        None => w(out, "None"),
    }
    w(out, ", ");
    match &c.super_class {
        Some(s) => dump_expr(s, out),
        None => w(out, "None"),
    }
    w(out, ", [");
    for (i, m) in c.members.iter().enumerate() {
        if i > 0 {
            w(out, ", ");
        }
        match m {
            ClassMember::Method(md) => dump_method(md, out),
            ClassMember::Field {
                key,
                is_static,
                value,
                ..
            } => {
                if *is_static {
                    w(out, "StaticField(");
                } else {
                    w(out, "Field(");
                }
                dump_key(key, out);
                if let Some(v) = value {
                    w(out, ", ");
                    dump_expr(v, out);
                }
                w(out, ")");
            }
            ClassMember::StaticBlock { body, .. } => {
                w(out, "StaticBlock");
                dump_stmt_list(body, out);
            }
        }
    }
    w(out, "])");
}

fn dump_name(n: &ModuleName, out: &mut String) {
    match n {
        ModuleName::Ident(id) => w(out, &id.name),
        ModuleName::Str { cooked, .. } => w(out, &format!("{:?}", cooked)),
    }
}

fn dump_import(d: &ImportDecl, out: &mut String) {
    w(out, "ImportDecl(");
    if d.specifiers.is_empty() {
        w(out, "None");
    } else {
        w(out, "[");
        for (i, s) in d.specifiers.iter().enumerate() {
            if i > 0 {
                w(out, ", ");
            }
            match s {
                ImportSpecifier::Default { local, .. } => {
                    w(out, "ImportDefault(");
                    w(out, &local.name);
                    w(out, ")");
                }
                ImportSpecifier::Namespace { local, .. } => {
                    w(out, "ImportNamespace(");
                    w(out, &local.name);
                    w(out, ")");
                }
                ImportSpecifier::Named { imported, local, .. } => {
                    w(out, "ImportNamed(");
                    dump_name(imported, out);
                    w(out, ", ");
                    w(out, &local.name);
                    w(out, ")");
                }
            }
        }
        w(out, "]");
    }
    w(out, ", ");
    w(out, &format!("{:?})", d.source));
}

fn dump_export(d: &ExportDecl, out: &mut String) {
    match d {
        ExportDecl::Named {
            specifiers,
            source,
            ..
        } => {
            w(out, "ExportNamed([");
            for (i, s) in specifiers.iter().enumerate() {
                if i > 0 {
                    w(out, ", ");
                }
                w(out, "ExportAs(");
                dump_name(&s.local, out);
                w(out, ", ");
                dump_name(&s.exported, out);
                w(out, ")");
            }
            w(out, "]");
            if let Some(src) = source {
                w(out, ", ");
                w(out, &format!("{:?}", src));
            }
            w(out, ")");
        }
        ExportDecl::All {
            namespace,
            source,
            ..
        } => {
            w(out, "ExportAll(");
            match namespace {
                Some(ns) => w(out, &ns.name),
                None => w(out, "None"),
            }
            w(out, ", ");
            w(out, &format!("{:?})", source));
        }
        ExportDecl::Default { decl, .. } => {
            w(out, "ExportDefault(");
            match decl {
                ExportDefaultDecl::Expr(e) => dump_expr(e, out),
                ExportDefaultDecl::Function(f) => dump_function(f, out),
                ExportDefaultDecl::Class(c) => {
                    w(out, "ClassDecl");
                    dump_class(c, out);
                }
            }
            w(out, ")");
        }
        ExportDecl::Decl { decl, .. } => {
            w(out, "ExportDecl(");
            dump_stmt(decl, out);
            w(out, ")");
        }
    }
}

fn dump_object_prop(p: &ObjectProp, out: &mut String) {
    match p {
        ObjectProp::Prop { key, value, .. } => {
            w(out, "Prop(");
            dump_key(key, out);
            w(out, ", ");
            dump_expr(value, out);
            w(out, ")");
        }
        ObjectProp::Shorthand { name, .. } => {
            w(out, "Shorthand(");
            w(out, &name.name);
            w(out, ")");
        }
        ObjectProp::ShorthandDefault { name, value, .. } => {
            w(out, "ShorthandDefault(");
            w(out, &name.name);
            w(out, ", ");
            dump_expr(value, out);
            w(out, ")");
        }
        ObjectProp::Method { method } => dump_method(method, out),
        ObjectProp::Spread { spread } => {
            w(out, "SpreadProp(");
            dump_expr(&spread.argument, out);
            w(out, ")");
        }
    }
}

fn dump_template(t: &TemplateExpr, out: &mut String) {
    w(out, "Template([");
    for (i, c) in t.chunks.iter().enumerate() {
        if i > 0 {
            w(out, ", ");
        }
        match &c.cooked {
            Some(v) => w(out, &format!("{:?}", v)),
            None => w(out, "<bad-escape>"),
        }
    }
    w(out, "], ");
    dump_expr_list(&t.substitutions, out);
    w(out, ")");
}

fn dump_expr(e: &Expr, out: &mut String) {
    match e {
        Expr::Ident(id) => {
            w(out, "Ident(");
            w(out, &id.name);
            w(out, ")");
        }
        Expr::Num { raw, .. } => {
            w(out, "Num(");
            w(out, raw);
            w(out, ")");
        }
        Expr::Str { cooked, .. } => {
            w(out, "Str(");
            w(out, &format!("{:?}", cooked));
            w(out, ")");
        }
        Expr::Bool { value, .. } => {
            w(out, if *value { "Bool(true)" } else { "Bool(false)" });
        }
        Expr::Null { .. } => w(out, "Null"),
        Expr::This { .. } => w(out, "This"),
        Expr::Super { .. } => w(out, "Super"),
        Expr::NewTarget { .. } => w(out, "NewTarget"),
        Expr::ImportMeta { .. } => w(out, "ImportMeta"),
        Expr::ImportCall { source, .. } => {
            w(out, "ImportCall(");
            dump_expr(source, out);
            w(out, ")");
        }
        Expr::Regex {
            pattern, flags, ..
        } => {
            w(out, "Regex(/");
            w(out, pattern);
            w(out, "/");
            w(out, flags);
            w(out, ")");
        }
        Expr::Template(t) => dump_template(t, out),
        Expr::Array(a) => {
            w(out, "Array([");
            for (i, el) in a.elements.iter().enumerate() {
                if i > 0 {
                    w(out, ", ");
                }
                match el {
                    Some(e) => dump_expr(e, out),
                    None => w(out, "_"),
                }
            }
            w(out, "])");
        }
        Expr::Object(o) => {
            w(out, "Object([");
            for (i, p) in o.props.iter().enumerate() {
                if i > 0 {
                    w(out, ", ");
                }
                dump_object_prop(p, out);
            }
            w(out, "])");
        }
        Expr::Function(f) => dump_function(f, out),
        Expr::Arrow(a) => {
            w(
                out,
                if a.is_async {
                    "AsyncArrow("
                } else {
                    "Arrow("
                },
            );
            dump_pattern_slice(&a.params, out);
            w(out, ", ");
            match &a.body {
                ArrowBody::Expr(e) => dump_expr(e, out),
                ArrowBody::Block(stmts) => dump_stmt_list(stmts, out),
            }
            w(out, ")");
        }
        Expr::Class(c) => {
            w(out, "ClassExpr");
            dump_class(c, out);
        }
        Expr::Paren { inner, .. } => {
            w(out, "Paren(");
            dump_expr(inner, out);
            w(out, ")");
        }
        Expr::Spread(s) => {
            w(out, "Spread(");
            dump_expr(&s.argument, out);
            w(out, ")");
        }
        Expr::Unary {
            op, argument, ..
        } => {
            w(out, "Unary(");
            w(out, op.as_str());
            w(out, ", ");
            dump_expr(argument, out);
            w(out, ")");
        }
        Expr::Update {
            op,
            prefix,
            argument,
            ..
        } => {
            w(
                out,
                match (op, prefix) {
                    (UpdateOp::Inc, true) => "PreInc(",
                    (UpdateOp::Inc, false) => "PostInc(",
                    (UpdateOp::Dec, true) => "PreDec(",
                    (UpdateOp::Dec, false) => "PostDec(",
                },
            );
            dump_expr(argument, out);
            w(out, ")");
        }
        Expr::Binary {
            op,
            left,
            right,
            ..
        } => {
            w(out, "Binary(");
            w(out, op.as_str());
            w(out, ", ");
            dump_expr(left, out);
            w(out, ", ");
            dump_expr(right, out);
            w(out, ")");
        }
        Expr::Logical {
            op,
            left,
            right,
            ..
        } => {
            w(out, "Logical(");
            w(out, op.as_str());
            w(out, ", ");
            dump_expr(left, out);
            w(out, ", ");
            dump_expr(right, out);
            w(out, ")");
        }
        Expr::Assign {
            op,
            target,
            value,
            ..
        } => {
            w(out, "Assign(");
            w(out, op.as_str());
            w(out, ", ");
            dump_pattern(target, out);
            w(out, ", ");
            dump_expr(value, out);
            w(out, ")");
        }
        Expr::Cond {
            test,
            consequent,
            alternate,
            ..
        } => {
            w(out, "Cond(");
            dump_expr(test, out);
            w(out, ", ");
            dump_expr(consequent, out);
            w(out, ", ");
            dump_expr(alternate, out);
            w(out, ")");
        }
        Expr::Sequence { exprs, .. } => {
            w(out, "Seq");
            dump_expr_list(exprs, out);
        }
        Expr::Call {
            callee,
            args,
            optional,
            ..
        } => {
            w(out, if *optional { "OptCall(" } else { "Call(" });
            dump_expr(callee, out);
            w(out, ", ");
            dump_expr_list(args, out);
            w(out, ")");
        }
        Expr::New { callee, args, .. } => {
            w(out, "New(");
            dump_expr(callee, out);
            w(out, ", ");
            dump_expr_list(args, out);
            w(out, ")");
        }
        Expr::Member {
            object,
            property,
            optional,
            ..
        } => {
            w(out, if *optional { "OptMember(" } else { "Member(" });
            dump_expr(object, out);
            w(out, ", ");
            dump_key(property, out);
            w(out, ")");
        }
        Expr::TaggedTemplate { tag, template, .. } => {
            w(out, "Tagged(");
            dump_expr(tag, out);
            w(out, ", ");
            dump_template(template, out);
            w(out, ")");
        }
        Expr::Yield {
            argument,
            delegate,
            ..
        } => {
            w(out, if *delegate { "YieldStar(" } else { "Yield(" });
            if let Some(a) = argument {
                dump_expr(a, out);
            }
            w(out, ")");
        }
        Expr::Await { argument, .. } => {
            w(out, "Await(");
            dump_expr(argument, out);
            w(out, ")");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_string_is_deterministic() {
        let program = Program {
            kind: ProgramKind::Script,
            body: vec![Stmt::Expr {
                expr: Expr::Binary {
                    op: BinaryOp::Add,
                    left: Box::new(Expr::Num {
                        raw: "1".into(),
                        span: Span::new(0, 1),
                    }),
                    right: Box::new(Expr::Num {
                        raw: "2".into(),
                        span: Span::new(4, 5),
                    }),
                    span: Span::new(0, 5),
                },
                span: Span::new(0, 5),
            }],
            span: Span::new(0, 5),
        };
        assert_eq!(
            to_debug_string(&program),
            "Program[Script][ExprStmt(Binary(+, Num(1), Num(2)))]"
        );
    }
}

