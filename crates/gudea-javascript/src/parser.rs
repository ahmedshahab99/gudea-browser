//! Recursive-descent parser for ECMAScript (Script and Module goals).
//!
//! Written from scratch for GUDEA (std-only, zero `unsafe`, no code from any
//! existing JS engine). Produces the [`crate::ast`] with byte-accurate spans
//! and reports the first [`SyntaxError`] (v1: no multi-error recovery).
//!
//! # Key mechanisms (b02/b03 where sound)
//!
//! - **Regex vs. division:** the parser owns lexical goals. Tokens are
//!   requested in *operand* position with [`LexGoal::RegExp`] and in
//!   *operator* position with [`LexGoal::Div`]; the tokenizer re-scans on a
//!   goal switch (checkpoint/rewind), so no `/` ambiguity heuristic is used.
//! - **ASI (automatic semicolon insertion)** is implemented **in the parser**
//!   ([`Parser::expect_semi`]) over the tokenizer's `NEWLINE_BEFORE` flags —
//!   the tokenizer never invents virtual terminators. Restricted productions
//!   (`return`/`throw`/`break`/`continue`/`yield`, postfix `++`/`--`) are
//!   handled where parsed.
//! - **Cover grammars:** `( ... )` is parsed once as a parenthesized cover
//!   and reinterpreted to arrow parameters at `=>`; object/array literals
//!   convert to destructuring patterns via [`Pattern`] conversion; `{ a = 1 }`
//!   shorthand-with-default is kept as a cover shape and validated when the
//!   object is finalized as a literal (b02 §5).
//! - **Hardening:** a nesting-depth limit returns an error instead of
//!   overflowing the stack.
//!
//! # Coverage and status
//!
//! - Full expression grammar, precedence/associativity incl. `**` right-assoc
//!   and `??` mixing errors — **Implemented and tested**.
//! - Arrow functions (incl. `async`, paren disambiguation), destructuring,
//!   spread/rest, object literals, classes (incl. `#private`, static blocks),
//!   generators/`yield`, `await` — **Implemented and tested** (syntax only).
//! - All statements incl. ASI, labels, `with`, optional catch binding —
//!   **Implemented and tested** (strict-mode early errors partial — see
//!   below).
//! - Module syntax (`import`/`export`) — **Implemented and tested**;
//!   module *evaluation/resolution* — **Planned**.
//! - Strict-mode early errors implemented: `with`, legacy octal, strict
//!   reserved words as bindings, `delete` of a bare identifier, top-level
//!   `return`. Remaining strict checks (duplicate params, `eval`/`arguments`
//!   assignment targets, etc.) — **Planned**.
//! - Annex B web-compat grammar (function-in-if-head, etc.) — **Planned**.
//! - `__proto__` duplicate-key early error — **Planned** (documented note in
//!   [`crate::ast::ObjectLit`]).
//! - `#x in obj` private brand checks — **Planned**.
//! - Import attributes (`with { type: "json" }`) — **Planned**.
//! - Decorators — **Planned**.

use crate::ast::*;
use crate::error::{SyntaxError, SyntaxErrorKind};
use crate::span::Span;
use crate::token::{Keyword, LexGoal, Punct, TemplatePos, Token, TokenFlags, TokenKind};
use crate::tokenizer::Tokenizer;

/// Maximum statement/expression nesting depth (hardening limit).
pub const MAX_NESTING_DEPTH: usize = 512;

/// Parse a classic script.
pub fn parse_script(src: &str) -> Result<Program, SyntaxError> {
    let mut p = Parser::new(src, false)?;
    p.parse_program()
}

/// Parse an ES module (always strict).
pub fn parse_module(src: &str) -> Result<Program, SyntaxError> {
    let mut p = Parser::new(src, true)?;
    p.parse_program()
}

/// Parser state.
pub struct Parser<'a> {
    src: &'a str,
    tok: Tokenizer<'a>,
    peeked: Option<Peeked<'a>>,
    /// Strict-mode flag (directives, modules, class bodies).
    strict: bool,
    in_module: bool,
    /// Inside a function body (allows `return`).
    in_function: bool,
    /// Inside a generator (allows `yield`).
    in_generator: bool,
    /// Inside an async function/arrow (allows `await`).
    in_async: bool,
    /// `in` operator suppressed (for-init of `for (... in ...)`).
    no_in: bool,
    /// Nesting depth guard.
    depth: usize,
    /// Label stack: (name, is_iteration_target).
    labels: Vec<(String, bool)>,
    /// Loop nesting (bare `break`/`continue` legality).
    loop_depth: usize,
    /// Switch nesting (bare `break` legality).
    switch_depth: usize,
    /// End offset of the last consumed token (span bookkeeping).
    last_end: u32,
    /// Cover-grammar pending errors (e.g. `{ a = 1 }` shorthand defaults,
    /// `(a,)` trailing comma) — forgiven if the cover is reinterpreted as a
    /// pattern, flushed as errors when the expression is used as a value.
    deferred: Vec<(Span, SyntaxError)>,
}

struct Peeked<'a> {
    token: Token<'a>,
    goal: LexGoal,
    state: crate::tokenizer::TokenizerState,
    end_state: crate::tokenizer::TokenizerState,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, in_module: bool) -> Result<Parser<'a>, SyntaxError> {
        Ok(Parser {
            src,
            tok: Tokenizer::new(src)?,
            peeked: None,
            strict: in_module,
            in_module,
            in_function: false,
            in_generator: false,
            in_async: false,
            no_in: false,
            depth: 0,
            labels: Vec::new(),
            loop_depth: 0,
            switch_depth: 0,
            last_end: 0,
            deferred: Vec::new(),
        })
    }

    // ---- token plumbing ---------------------------------------------

    fn error(&self, kind: SyntaxErrorKind, span: Span, msg: impl Into<String>) -> SyntaxError {
        SyntaxError::new(kind, span, msg)
    }

    /// Look at the next token under `goal`, re-scanning if a previous peek
    /// used a different goal.
    fn peek(&mut self, goal: LexGoal) -> Result<Token<'a>, SyntaxError> {
        if let Some(p) = &self.peeked {
            if p.goal == goal {
                return Ok(p.token.clone());
            }
        }
        // Re-scan from the saved checkpoint with the requested goal.
        if let Some(p) = self.peeked.take() {
            self.tok.restore(p.state);
        }
        let state = self.tok.state();
        let token = self.tok.next_token(goal)?;
        let end_state = self.tok.state();
        self.peeked = Some(Peeked {
            token: token.clone(),
            goal,
            state,
            end_state,
        });
        Ok(token)
    }

    /// Look two tokens ahead (token 1 under `goal1`, token 2 under `goal2`)
    /// without consuming anything.
    fn lookahead2(&mut self, goal1: LexGoal, goal2: LexGoal) -> Result<Token<'a>, SyntaxError> {
        self.peek(goal1)?;
        let after = self.peeked.as_ref().unwrap().end_state;
        self.tok.restore(after);
        let t2 = self.tok.next_token(goal2)?;
        self.tok.restore(after);
        Ok(t2)
    }

    /// Consume the next token under `goal`.
    fn advance(&mut self, goal: LexGoal) -> Result<Token<'a>, SyntaxError> {
        let token = match self.peeked.take() {
            Some(p) if p.goal == goal => Ok(p.token),
            Some(p) => {
                self.tok.restore(p.state);
                self.tok.next_token(goal)
            }
            None => self.tok.next_token(goal),
        }?;
        self.last_end = token.span.end;
        Ok(token)
    }

    fn at_punct(&mut self, goal: LexGoal, p: Punct) -> Result<bool, SyntaxError> {
        Ok(matches!(self.peek(goal)?.kind, TokenKind::Punctuator(q) if q == p))
    }

    fn eat_punct(&mut self, goal: LexGoal, p: Punct) -> Result<bool, SyntaxError> {
        if self.at_punct(goal, p)? {
            self.advance(goal)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn expect_punct(&mut self, goal: LexGoal, p: Punct) -> Result<Token<'a>, SyntaxError> {
        let t = self.peek(goal)?;
        match t.kind {
            TokenKind::Punctuator(q) if q == p => self.advance(goal),
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("expected `{}`, found {}", p.as_str(), t),
            )),
        }
    }

    fn at_kw(&mut self, goal: LexGoal, k: Keyword) -> Result<bool, SyntaxError> {
        Ok(matches!(self.peek(goal)?.kind, TokenKind::Keyword(q) if q == k))
    }

    fn eat_kw(&mut self, goal: LexGoal, k: Keyword) -> Result<bool, SyntaxError> {
        if self.at_kw(goal, k)? {
            self.advance(goal)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn at_ident(&mut self, goal: LexGoal, name: &str) -> Result<bool, SyntaxError> {
        Ok(self.peek(goal)?.is_ident_named(name))
    }

    fn eat_ident(&mut self, goal: LexGoal, name: &str) -> Result<bool, SyntaxError> {
        if self.at_ident(goal, name)? {
            self.advance(goal)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// True when the next token under `goal` is the identifier `name` and no
    /// line terminator precedes it (contextual keywords, restricted forms).
    fn at_ident_same_line(&mut self, goal: LexGoal, name: &str) -> Result<bool, SyntaxError> {
        let t = self.peek(goal)?;
        Ok(t.is_ident_named(name) && !t.newline_before())
    }

    fn expect_ident(&mut self, goal: LexGoal) -> Result<Ident, SyntaxError> {
        let t = self.peek(goal)?;
        match &t.kind {
            TokenKind::Identifier(name) => {
                let id = Ident {
                    name: name.to_string(),
                    span: t.span,
                };
                self.advance(goal)?;
                Ok(id)
            }
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("expected identifier, found {}", t),
            )),
        }
    }

    // ---- ASI --------------------------------------------------------

    /// Consume a statement terminator, applying automatic semicolon
    /// insertion (ECMA-262 ASI rules 1-3): a missing `;` is inserted before
    /// `}`, at EOF, or when the next token is on a new line.
    fn expect_semi(&mut self) -> Result<(), SyntaxError> {
        if self.eat_punct(LexGoal::Div, Punct::Semi)? {
            return Ok(());
        }
        let t = self.peek(LexGoal::Div)?;
        match t.kind {
            TokenKind::Punctuator(Punct::RBrace) | TokenKind::Eof => Ok(()),
            _ if t.newline_before() => {
                // ASI at a line terminator ends this statement. The lookahead
                // above was taken in *division* goal (it belongs to the old
                // statement); rewind it so the next statement is lexed from a
                // fresh *regexp* goal - ECMA-262 §12: a `/` beginning a new
                // statement is an InputElementRegExp, never a division.
                // (Only a `/` that can continue the current expression keeps
                // the division goal; that is decided by `parse_binary`.)
                if let Some(p) = self.peeked.take() {
                    self.tok.restore(p.state);
                }
                Ok(())
            }
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("expected `;`, found {}", t),
            )),
        }
    }

    /// `do ... while (...)` always gets a semicolon (rule 3 variant).
    fn expect_semi_always(&mut self) -> Result<(), SyntaxError> {
        let _ = self.eat_punct(LexGoal::Div, Punct::Semi)?;
        Ok(())
    }

    // ---- program ----------------------------------------------------

    fn parse_program(&mut self) -> Result<Program, SyntaxError> {
        let start = 0u32;
        let mut body = Vec::new();
        self.parse_directives()?;
        while !matches!(self.peek(LexGoal::RegExp)?.kind, TokenKind::Eof) {
            let item = if self.in_module {
                self.parse_module_item()?
            } else {
                self.parse_statement()?
            };
            body.push(item);
        }
        Ok(Program {
            kind: if self.in_module {
                ProgramKind::Module
            } else {
                ProgramKind::Script
            },
            body,
            span: Span::new(start, self.src.len() as u32),
        })
    }

    /// Directive prologue: leading `"use strict"` switches strict mode on.
    ///
    /// Only `"use strict"` is consumed here; any other leading string is an
    /// ordinary expression statement (it may continue, e.g. `'a' + 1`) and
    /// is left to [`Self::parse_statement`] — which also keeps its
    /// completion value.
    fn parse_directives(&mut self) -> Result<(), SyntaxError> {
        loop {
            let t = self.peek(LexGoal::RegExp)?;
            match &t.kind {
                TokenKind::StringLit { raw, .. } if *raw == "use strict" => {
                    self.strict = true;
                    self.advance(LexGoal::RegExp)?;
                    self.expect_semi()?;
                }
                _ => return Ok(()),
            }
        }
    }

    fn parse_statement_list(&mut self, stop_at_rbrace: bool) -> Result<Vec<Stmt>, SyntaxError> {
        let mut body = Vec::new();
        loop {
            let t = self.peek(LexGoal::RegExp)?;
            match t.kind {
                TokenKind::Eof => {
                    if stop_at_rbrace {
                        return Err(self.error(
                            SyntaxErrorKind::UnexpectedEof,
                            t.span,
                            "unexpected end of input in block",
                        ));
                    }
                    return Ok(body);
                }
                TokenKind::Punctuator(Punct::RBrace) if stop_at_rbrace => return Ok(body),
                _ => {}
            }
            if self.in_module {
                body.push(self.parse_module_item()?);
            } else {
                body.push(self.parse_statement()?);
            }
        }
    }

    fn parse_block_body(&mut self) -> Result<(Vec<Stmt>, Span), SyntaxError> {
        let open = self.expect_punct(LexGoal::RegExp, Punct::LBrace)?;
        let body = self.parse_statement_list(true)?;
        let close = self.expect_punct(LexGoal::RegExp, Punct::RBrace)?;
        Ok((body, open.span.merge(close.span)))
    }

    // ---- statements -------------------------------------------------

    fn parse_statement(&mut self) -> Result<Stmt, SyntaxError> {
        self.depth += 1;
        if self.depth > MAX_NESTING_DEPTH {
            self.depth -= 1;
            let t = self.peek(LexGoal::RegExp)?;
            return Err(self.error(
                SyntaxErrorKind::DepthLimit,
                t.span,
                "maximum nesting depth exceeded",
            ));
        }
        let r = self.parse_statement_inner();
        self.depth -= 1;
        let stmt = r?;
        // Cover-grammar pending errors surface when the statement's
        // expressions were used as values (not converted to patterns).
        if let Some((_, e)) = self.deferred.first().cloned() {
            self.deferred.clear();
            return Err(e);
        }
        self.deferred.clear();
        Ok(stmt)
    }

    fn parse_statement_inner(&mut self) -> Result<Stmt, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::Punctuator(Punct::LBrace) => {
                let (body, span) = self.parse_block_body()?;
                Ok(Stmt::Block { body, span })
            }
            TokenKind::Punctuator(Punct::Semi) => {
                let t = self.advance(LexGoal::RegExp)?;
                Ok(Stmt::Empty { span: t.span })
            }
            TokenKind::Keyword(k) => match k {
                Keyword::Var => self.parse_var_stmt(VarKind::Var),
                Keyword::Const => self.parse_var_stmt(VarKind::Const),
                Keyword::Function => {
                    let f = self.parse_function(false, false)?;
                    Ok(Stmt::FunctionDecl(f))
                }
                Keyword::Class => {
                    let c = self.parse_class(true)?;
                    Ok(Stmt::ClassDecl(c))
                }
                Keyword::If => self.parse_if(),
                Keyword::For => self.parse_for(),
                Keyword::While => self.parse_while(),
                Keyword::Do => self.parse_do_while(),
                Keyword::Switch => self.parse_switch(),
                Keyword::Try => self.parse_try(),
                Keyword::Throw => self.parse_throw(),
                Keyword::Return => self.parse_return(),
                Keyword::Break => self.parse_break_continue(false),
                Keyword::Continue => self.parse_break_continue(true),
                Keyword::With => self.parse_with(),
                Keyword::Debugger => {
                    let t = self.advance(LexGoal::RegExp)?;
                    self.expect_semi()?;
                    Ok(Stmt::Debugger { span: t.span })
                }
                Keyword::Import => {
                    // `import(` / `import.` start expressions (dynamic
                    // import / import.meta); anything else is a declaration.
                    let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::RegExp)?;
                    let is_expr = matches!(
                        nxt.kind,
                        TokenKind::Punctuator(Punct::LParen) | TokenKind::Punctuator(Punct::Dot)
                    );
                    if is_expr {
                        self.parse_expression_statement()
                    } else {
                        self.parse_import()
                    }
                }
                Keyword::Export => self.parse_export(),
                _ => self.parse_expression_statement(),
            },
            TokenKind::Identifier(name) if name == "async" => {
                // `async function` declaration (no line break in between).
                let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::RegExp)?;
                let is_decl = !nxt.newline_before()
                    && matches!(nxt.kind, TokenKind::Keyword(Keyword::Function));
                if is_decl {
                    self.advance(LexGoal::RegExp)?; // `async`
                    let f = self.parse_function(true, false)?;
                    Ok(Stmt::FunctionDecl(f))
                } else {
                    self.parse_statement_tail_ident()
                }
            }
            TokenKind::Identifier(name) if name == "let" => {
                // `let [` / `let {` / `let ident` starts a declaration.
                let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::RegExp)?;
                let is_decl = matches!(
                    nxt.kind,
                    TokenKind::Punctuator(Punct::LBracket | Punct::LBrace)
                        | TokenKind::Identifier(_)
                );
                if is_decl {
                    self.parse_var_stmt(VarKind::Let)
                } else {
                    self.parse_statement_tail_ident()
                }
            }
            TokenKind::Identifier(_) => self.parse_statement_tail_ident(),
            _ => self.parse_expression_statement(),
        }
    }

    /// Identifier-led statement: labeled statement or expression statement.
    fn parse_statement_tail_ident(&mut self) -> Result<Stmt, SyntaxError> {
        let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::Div)?;
        if matches!(nxt.kind, TokenKind::Punctuator(Punct::Colon)) {
            let label = self.expect_ident(LexGoal::RegExp)?;
            if self.labels.iter().any(|(n, _)| *n == label.name) {
                return Err(self.error(
                    SyntaxErrorKind::Misplaced,
                    label.span,
                    format!("duplicate label {:?}", label.name),
                ));
            }
            self.expect_punct(LexGoal::RegExp, Punct::Colon)?;
            let is_loop = {
                let t = self.peek(LexGoal::RegExp)?;
                matches!(
                    t.kind,
                    TokenKind::Keyword(Keyword::For | Keyword::While | Keyword::Do)
                )
            };
            self.labels.push((label.name.clone(), is_loop));
            let body = self.parse_statement()?;
            self.labels.pop();
            let span = label.span.merge(stmt_span(&body));
            Ok(Stmt::Labeled {
                label,
                body: Box::new(body),
                span,
            })
        } else {
            self.parse_expression_statement()
        }
    }

    fn parse_expression_statement(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.peek(LexGoal::RegExp)?.span;
        let expr = self.parse_expression()?;
        self.expect_semi()?;
        let span = start.merge(last_expr_span(&expr));
        Ok(Stmt::Expr { expr, span })
    }

    fn parse_var_stmt(&mut self, kind: VarKind) -> Result<Stmt, SyntaxError> {
        let decl = self.parse_var_decl(kind)?;
        let span = decl.span;
        Ok(Stmt::VarDecl { decl, span })
    }

    /// `var`/`let`/`const` declaration; `for_init` forbids initializers in
    /// `for (x in/of ...)` heads.
    fn parse_var_decl(&mut self, kind: VarKind) -> Result<VarDecl, SyntaxError> {
        let start = self.peek(LexGoal::RegExp)?.span;
        match kind {
            VarKind::Var => {
                self.expect_kw_token(Keyword::Var)?;
            }
            VarKind::Const => {
                self.expect_kw_token(Keyword::Const)?;
            }
            VarKind::Let => {
                self.advance(LexGoal::RegExp)?; // contextual `let`
            }
        }
        let mut decls = Vec::new();
        loop {
            let pat = self.parse_binding_pattern()?;
            let init = if self.eat_punct(LexGoal::RegExp, Punct::Eq)? {
                Some(self.parse_assignment()?)
            } else {
                if !matches!(pat, Pattern::Ident(_)) && kind != VarKind::Var {
                    // destructuring declarations require initializers
                    let t = self.peek(LexGoal::Div)?;
                    return Err(self.error(
                        SyntaxErrorKind::InvalidDestructuring,
                        t.span,
                        "destructuring declaration requires an initializer",
                    ));
                }
                None
            };
            let mut span = pat_span(&pat);
            if let Some(i) = &init {
                span = span.merge(last_expr_span(i));
            }
            decls.push(Declarator { pat, init, span });
            if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                break;
            }
        }
        let mut span = start.merge(decls.last().map(|d| d.span).unwrap_or(start));
        self.expect_semi()?;
        span.end = span.end.max(self.prev_end());
        Ok(VarDecl { kind, decls, span })
    }

    fn expect_kw_token(&mut self, k: Keyword) -> Result<Token<'a>, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match t.kind {
            TokenKind::Keyword(q) if q == k => self.advance(LexGoal::RegExp),
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("expected `{}`, found {}", k.as_str(), t),
            )),
        }
    }

    // ---- control-flow statements -----------------------------------

    fn parse_if(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::If)?.span;
        self.expect_punct(LexGoal::RegExp, Punct::LParen)?;
        let test = self.parse_expression()?;
        self.expect_punct(LexGoal::Div, Punct::RParen)?;
        let consequent = Box::new(self.parse_statement()?);
        let alternate = if self.eat_kw(LexGoal::RegExp, Keyword::Else)? {
            Some(Box::new(self.parse_statement()?))
        } else {
            None
        };
        let mut span = start.merge(stmt_span(&consequent));
        if let Some(a) = &alternate {
            span = span.merge(stmt_span(a));
        }
        Ok(Stmt::If {
            test,
            consequent,
            alternate,
            span,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::While)?.span;
        self.expect_punct(LexGoal::RegExp, Punct::LParen)?;
        let test = self.parse_expression()?;
        self.expect_punct(LexGoal::Div, Punct::RParen)?;
        self.loop_depth += 1;
        let body = self.parse_statement()?;
        self.loop_depth -= 1;
        let span = start.merge(stmt_span(&body));
        Ok(Stmt::While {
            test,
            body: Box::new(body),
            span,
        })
    }

    fn parse_do_while(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Do)?.span;
        self.loop_depth += 1;
        let body = self.parse_statement()?;
        self.loop_depth -= 1;
        self.expect_kw_token(Keyword::While)?;
        self.expect_punct(LexGoal::RegExp, Punct::LParen)?;
        let test = self.parse_expression()?;
        let close = self.expect_punct(LexGoal::Div, Punct::RParen)?;
        // A semicolon is always inserted after do-while (ASI rule 3).
        self.expect_semi_always()?;
        let span = start.merge(close.span);
        Ok(Stmt::DoWhile {
            body: Box::new(body),
            test,
            span,
        })
    }

    /// `for`, `for-in`, `for-of` (incl. `for await`). The head is parsed as
    /// a cover expression when it does not start with a declaration keyword,
    /// then reinterpreted as an iteration target on `in`/`of`.
    fn parse_for(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::For)?.span;
        let is_await = self.at_ident_same_line(LexGoal::RegExp, "await")?;
        if is_await {
            self.advance(LexGoal::RegExp)?;
            if !self.in_async {
                return Err(self.error(
                    SyntaxErrorKind::Misplaced,
                    Span::new(start.start, self.prev_end()),
                    "`for await` is only allowed in async functions",
                ));
            }
        }
        self.expect_punct(LexGoal::RegExp, Punct::LParen)?;

        // Declaration head: `for (var/let/const ... in/of ...)`.
        let t = self.peek(LexGoal::RegExp)?;
        let decl_kind = match &t.kind {
            TokenKind::Keyword(Keyword::Var) => Some(VarKind::Var),
            TokenKind::Keyword(Keyword::Const) => Some(VarKind::Const),
            TokenKind::Identifier(name) if name == "let" => Some(VarKind::Let),
            _ => None,
        };
        if let Some(kind) = decl_kind {
            self.advance(LexGoal::RegExp)?;
            let pat = self.parse_binding_pattern()?;
            // `for (x in ...)` / `for (x of ...)`: no initializer allowed.
            let t2 = self.peek(LexGoal::Div)?;
            if t2.is_ident_named("of") {
                self.advance(LexGoal::Div)?;
                let object = self.parse_expression()?;
                self.expect_punct(LexGoal::Div, Punct::RParen)?;
                self.loop_depth += 1;
                let body = self.parse_statement()?;
                self.loop_depth -= 1;
                let span = start.merge(stmt_span(&body));
                return Ok(Stmt::ForOf {
                    target: pat,
                    object,
                    body: Box::new(body),
                    is_await,
                    span,
                });
            }
            if self.eat_kw(LexGoal::Div, Keyword::In)? {
                let object = self.parse_expression()?;
                self.expect_punct(LexGoal::Div, Punct::RParen)?;
                self.loop_depth += 1;
                let body = self.parse_statement()?;
                self.loop_depth -= 1;
                let span = start.merge(stmt_span(&body));
                return Ok(Stmt::ForIn {
                    target: pat,
                    object,
                    body: Box::new(body),
                    span,
                });
            }
            // Classic `for (var/let/const ...; ...; ...)`.
            let init = {
                let mut decls = Vec::new();
                let dspan = pat_span(&pat);
                let init = if self.eat_punct(LexGoal::Div, Punct::Eq)? {
                    Some(self.parse_assignment()?)
                } else {
                    None
                };
                decls.push(Declarator {
                    pat,
                    init,
                    span: dspan,
                });
                while self.eat_punct(LexGoal::Div, Punct::Comma)? {
                    let p = self.parse_binding_pattern()?;
                    let i = if self.eat_punct(LexGoal::Div, Punct::Eq)? {
                        Some(self.parse_assignment()?)
                    } else {
                        None
                    };
                    let sp = pat_span(&p);
                    decls.push(Declarator {
                        pat: p,
                        init: i,
                        span: sp,
                    });
                }
                ForInit::Var(VarDecl {
                    kind,
                    decls,
                    span: start,
                })
            };
            self.expect_punct(LexGoal::Div, Punct::Semi)?;
            return self.parse_for_tail(start, Some(init), is_await, false);
        }

        // Expression head: `for (expr; ...)` / `for (expr in ...)` / `of`.
        if self.at_punct(LexGoal::RegExp, Punct::Semi)? {
            self.advance(LexGoal::RegExp)?;
            return self.parse_for_tail(start, None, is_await, false);
        }
        let saved_no_in = self.no_in;
        self.no_in = true;
        let cover = self.parse_expression()?;
        self.no_in = saved_no_in;
        let t2 = self.peek(LexGoal::Div)?;
        if t2.is_ident_named("of") {
            self.advance(LexGoal::Div)?;
            let target = self.target_pattern(cover, true)?;
            let object = self.parse_expression()?;
            self.expect_punct(LexGoal::Div, Punct::RParen)?;
            self.loop_depth += 1;
            let body = self.parse_statement()?;
            self.loop_depth -= 1;
            let span = start.merge(stmt_span(&body));
            return Ok(Stmt::ForOf {
                target,
                object,
                body: Box::new(body),
                is_await,
                span,
            });
        }
        if self.eat_kw(LexGoal::Div, Keyword::In)? {
            let target = self.target_pattern(cover, true)?;
            let object = self.parse_expression()?;
            self.expect_punct(LexGoal::Div, Punct::RParen)?;
            self.loop_depth += 1;
            let body = self.parse_statement()?;
            self.loop_depth -= 1;
            let span = start.merge(stmt_span(&body));
            return Ok(Stmt::ForIn {
                target,
                object,
                body: Box::new(body),
                span,
            });
        }
        self.expect_punct(LexGoal::Div, Punct::Semi)?;
        self.parse_for_tail(start, Some(ForInit::Expr(cover)), is_await, true)
    }

    /// Test/update parts and body of a classic `for`.
    fn parse_for_tail(
        &mut self,
        start: Span,
        init: Option<ForInit>,
        _is_await: bool,
        _expr_head: bool,
    ) -> Result<Stmt, SyntaxError> {
        let test = if self.at_punct(LexGoal::RegExp, Punct::Semi)? {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect_punct(LexGoal::Div, Punct::Semi)?;
        let update = if self.at_punct(LexGoal::Div, Punct::RParen)? {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect_punct(LexGoal::Div, Punct::RParen)?;
        self.loop_depth += 1;
        let body = self.parse_statement()?;
        self.loop_depth -= 1;
        let span = start.merge(stmt_span(&body));
        Ok(Stmt::For {
            init,
            test,
            update,
            body: Box::new(body),
            span,
        })
    }

    fn parse_switch(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Switch)?.span;
        self.expect_punct(LexGoal::RegExp, Punct::LParen)?;
        let discriminant = self.parse_expression()?;
        self.expect_punct(LexGoal::Div, Punct::RParen)?;
        self.expect_punct(LexGoal::RegExp, Punct::LBrace)?;
        let mut cases = Vec::new();
        let mut seen_default = false;
        self.switch_depth += 1;
        loop {
            let t = self.peek(LexGoal::RegExp)?;
            match t.kind {
                TokenKind::Punctuator(Punct::RBrace) => break,
                TokenKind::Eof => {
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedEof,
                        t.span,
                        "unexpected end of input in switch",
                    ))
                }
                _ => {}
            }
            if self.eat_kw(LexGoal::RegExp, Keyword::Case)? {
                let test = self.parse_expression()?;
                let cspan = last_expr_span(&test);
                self.expect_punct(LexGoal::Div, Punct::Colon)?;
                let mut body = Vec::new();
                loop {
                    let t = self.peek(LexGoal::RegExp)?;
                    if matches!(
                        t.kind,
                        TokenKind::Punctuator(Punct::RBrace)
                            | TokenKind::Keyword(Keyword::Case | Keyword::Default)
                    ) {
                        break;
                    }
                    body.push(self.parse_statement()?);
                }
                cases.push(SwitchCase {
                    test: Some(test),
                    body,
                    span: cspan,
                });
            } else if self.eat_kw(LexGoal::RegExp, Keyword::Default)? {
                if seen_default {
                    return Err(self.error(
                        SyntaxErrorKind::Misplaced,
                        Span::new(t.span.start, t.span.start + 7),
                        "more than one `default` clause in switch",
                    ));
                }
                seen_default = true;
                self.expect_punct(LexGoal::Div, Punct::Colon)?;
                let mut body = Vec::new();
                loop {
                    let t = self.peek(LexGoal::RegExp)?;
                    if matches!(
                        t.kind,
                        TokenKind::Punctuator(Punct::RBrace)
                            | TokenKind::Keyword(Keyword::Case | Keyword::Default)
                    ) {
                        break;
                    }
                    body.push(self.parse_statement()?);
                }
                cases.push(SwitchCase {
                    test: None,
                    body,
                    span: t.span,
                });
            } else {
                return Err(self.error(
                    SyntaxErrorKind::UnexpectedToken,
                    t.span,
                    format!("expected `case` or `default`, found {}", t),
                ));
            }
        }
        self.switch_depth -= 1;
        let close = self.expect_punct(LexGoal::RegExp, Punct::RBrace)?;
        Ok(Stmt::Switch {
            discriminant,
            cases,
            span: start.merge(close.span),
        })
    }

    fn parse_try(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Try)?.span;
        let (block, _) = self.parse_block_body()?;
        let mut handler = None;
        let mut finalizer = None;
        if self.eat_kw(LexGoal::RegExp, Keyword::Catch)? {
            let param = if self.eat_punct(LexGoal::RegExp, Punct::LParen)? {
                let p = self.parse_binding_pattern()?;
                self.expect_punct(LexGoal::Div, Punct::RParen)?;
                Some(p)
            } else {
                None
            };
            let (body, cspan) = self.parse_block_body()?;
            handler = Some(CatchClause {
                param,
                body,
                span: cspan,
            });
        }
        if self.eat_kw(LexGoal::RegExp, Keyword::Finally)? {
            let (body, _) = self.parse_block_body()?;
            finalizer = Some(body);
        }
        if handler.is_none() && finalizer.is_none() {
            return Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                Span::new(start.start, self.prev_end()),
                "`try` requires `catch` or `finally`",
            ));
        }
        Ok(Stmt::Try {
            block,
            handler,
            finalizer,
            span: Span::new(start.start, self.prev_end()),
        })
    }

    fn parse_throw(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Throw)?.span;
        // Restricted production: no LineTerminator after `throw`.
        let t = self.peek(LexGoal::RegExp)?;
        if t.newline_before() {
            return Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                "no line break allowed after `throw`",
            ));
        }
        let argument = self.parse_expression()?;
        self.expect_semi()?;
        Ok(Stmt::Throw {
            argument,
            span: Span::new(start.start, self.prev_end()),
        })
    }

    fn parse_return(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Return)?.span;
        if !self.in_function {
            return Err(self.error(
                SyntaxErrorKind::Misplaced,
                start,
                "`return` outside of a function",
            ));
        }
        // Restricted production: `return\nx` is `return; x`.
        let t = self.peek(LexGoal::RegExp)?;
        let argument = if t.newline_before()
            || matches!(
                t.kind,
                TokenKind::Punctuator(Punct::Semi | Punct::RBrace) | TokenKind::Eof
            ) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect_semi()?;
        Ok(Stmt::Return {
            argument,
            span: Span::new(start.start, self.prev_end()),
        })
    }

    fn parse_break_continue(&mut self, is_continue: bool) -> Result<Stmt, SyntaxError> {
        let kw = if is_continue {
            Keyword::Continue
        } else {
            Keyword::Break
        };
        let start = self.expect_kw_token(kw)?.span;
        // Label only on the same line (restricted production).
        let t = self.peek(LexGoal::Div)?;
        let label = if !t.newline_before() && t.is_identifier() {
            Some(self.expect_ident(LexGoal::Div)?)
        } else {
            None
        };
        match &label {
            None => {
                if is_continue && self.loop_depth == 0 {
                    return Err(self.error(
                        SyntaxErrorKind::Misplaced,
                        start,
                        "`continue` outside of a loop",
                    ));
                }
                if !is_continue && self.loop_depth == 0 && self.switch_depth == 0 {
                    return Err(self.error(
                        SyntaxErrorKind::Misplaced,
                        start,
                        "`break` outside of a loop or switch",
                    ));
                }
            }
            Some(l) => match self.labels.iter().rev().find(|(n, _)| *n == l.name) {
                None => {
                    return Err(self.error(
                        SyntaxErrorKind::Misplaced,
                        l.span,
                        format!("undefined label {:?}", l.name),
                    ))
                }
                Some((_, is_loop)) => {
                    if is_continue && !is_loop {
                        return Err(self.error(
                            SyntaxErrorKind::Misplaced,
                            l.span,
                            format!(
                                "`continue` label {:?} is not an iteration statement",
                                l.name
                            ),
                        ));
                    }
                }
            },
        }
        self.expect_semi()?;
        if is_continue {
            Ok(Stmt::Continue {
                label,
                span: Span::new(start.start, self.prev_end()),
            })
        } else {
            Ok(Stmt::Break {
                label,
                span: Span::new(start.start, self.prev_end()),
            })
        }
    }

    fn parse_with(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::With)?.span;
        if self.strict {
            return Err(self.error(
                SyntaxErrorKind::StrictModeViolation,
                start,
                "`with` statements are not allowed in strict mode",
            ));
        }
        self.expect_punct(LexGoal::RegExp, Punct::LParen)?;
        let object = self.parse_expression()?;
        self.expect_punct(LexGoal::Div, Punct::RParen)?;
        let body = self.parse_statement()?;
        let span = start.merge(stmt_span(&body));
        Ok(Stmt::With {
            object,
            body: Box::new(body),
            span,
        })
    }

    // ---- functions and patterns ------------------------------------

    /// `function`, `function*`, or (when `is_async`) `async function` head
    /// already consumed. `is_decl` requires a name.
    fn parse_function(&mut self, is_async: bool, _is_decl: bool) -> Result<Function, SyntaxError> {
        let start = self.peek(LexGoal::RegExp)?.span;
        self.expect_kw_token(Keyword::Function)?;
        let is_generator = self.eat_punct(LexGoal::RegExp, Punct::Star)?;
        // Name: required for declarations; the statement layer routes only
        // declarations here, so require it unless followed by `(`.
        let name = if self.at_punct(LexGoal::RegExp, Punct::LParen)? {
            None
        } else {
            Some(self.parse_binding_ident()?)
        };
        let params = self.parse_params()?;
        let saved_gen = self.in_generator;
        let saved_async = self.in_async;
        self.in_generator = is_generator || self.in_generator;
        self.in_async = is_async || self.in_async;
        let (body, bspan) = self.parse_function_body()?;
        self.in_generator = saved_gen;
        self.in_async = saved_async;
        let span = start.merge(bspan);
        Ok(Function {
            name,
            is_async,
            is_generator,
            params,
            body,
            span,
        })
    }

    /// Parse a function/method body with context save/restore and its own
    /// directive prologue.
    fn parse_function_body(&mut self) -> Result<(Vec<Stmt>, Span), SyntaxError> {
        let open = self.expect_punct(LexGoal::RegExp, Punct::LBrace)?;
        let saved = (
            self.in_function,
            self.in_generator,
            self.in_async,
            self.strict,
        );
        let saved_labels = std::mem::take(&mut self.labels);
        let saved_loops = self.loop_depth;
        let saved_switch = self.switch_depth;
        self.in_function = true;
        self.loop_depth = 0;
        self.switch_depth = 0;
        self.parse_directives()?;
        let body = self.parse_statement_list(true);
        self.labels = saved_labels;
        self.loop_depth = saved_loops;
        self.switch_depth = saved_switch;
        (
            self.in_function,
            self.in_generator,
            self.in_async,
            self.strict,
        ) = saved;
        let body = body?;
        let close = self.expect_punct(LexGoal::RegExp, Punct::RBrace)?;
        Ok((body, open.span.merge(close.span)))
    }

    /// Binding identifier with strict-mode / context checks.
    fn parse_binding_ident(&mut self) -> Result<Ident, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::Identifier(name) => {
                let name = name.to_string();
                self.check_binding_name(&name, t.span)?;
                self.advance(LexGoal::RegExp)?;
                Ok(Ident { name, span: t.span })
            }
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("expected a binding identifier, found {}", t),
            )),
        }
    }

    fn check_binding_name(&self, name: &str, span: Span) -> Result<(), SyntaxError> {
        const STRICT_RESERVED: [&str; 9] = [
            "implements",
            "interface",
            "let",
            "package",
            "private",
            "protected",
            "public",
            "static",
            "yield",
        ];
        if self.strict && (STRICT_RESERVED.contains(&name) || name == "eval" || name == "arguments")
        {
            return Err(self.error(
                SyntaxErrorKind::StrictModeViolation,
                span,
                format!("{:?} is not a valid binding name in strict mode", name),
            ));
        }
        if (self.in_generator || self.strict) && name == "yield" {
            return Err(self.error(
                SyntaxErrorKind::StrictModeViolation,
                span,
                "`yield` is not a valid binding name here",
            ));
        }
        if (self.in_async || self.in_module || self.strict) && name == "await" {
            return Err(self.error(
                SyntaxErrorKind::StrictModeViolation,
                span,
                "`await` is not a valid binding name here",
            ));
        }
        Ok(())
    }

    /// `( ... )` parameter list, parsed directly as binding patterns
    /// (cover-grammar lists are converted separately).
    fn parse_params(&mut self) -> Result<Vec<Pattern>, SyntaxError> {
        self.expect_punct(LexGoal::RegExp, Punct::LParen)?;
        let mut params = Vec::new();
        if self.eat_punct(LexGoal::Div, Punct::RParen)? {
            return Ok(params);
        }
        loop {
            if self.eat_punct(LexGoal::RegExp, Punct::Ellipsis)? {
                let target = self.parse_binding_pattern()?;
                let span = pat_span(&target);
                params.push(Pattern::Rest {
                    target: Box::new(target),
                    span,
                });
                self.expect_punct(LexGoal::Div, Punct::RParen)?;
                return Ok(params);
            }
            params.push(self.parse_binding_element()?);
            if self.eat_punct(LexGoal::Div, Punct::Comma)? {
                if self.at_punct(LexGoal::Div, Punct::RParen)? {
                    self.advance(LexGoal::Div)?; // trailing comma
                    return Ok(params);
                }
                continue;
            }
            self.expect_punct(LexGoal::Div, Punct::RParen)?;
            return Ok(params);
        }
    }

    /// `pattern [= default]`.
    fn parse_binding_element(&mut self) -> Result<Pattern, SyntaxError> {
        let pat = self.parse_binding_pattern()?;
        if self.eat_punct(LexGoal::RegExp, Punct::Eq)? {
            let value = self.parse_assignment()?;
            let span = pat_span(&pat).merge(last_expr_span(&value));
            return Ok(Pattern::Assign {
                target: Box::new(pat),
                value,
                span,
            });
        }
        Ok(pat)
    }

    /// Binding pattern (identifier, array, object).
    fn parse_binding_pattern(&mut self) -> Result<Pattern, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::Punctuator(Punct::LBracket) => self.parse_array_binding(),
            TokenKind::Punctuator(Punct::LBrace) => self.parse_object_binding(),
            _ => Ok(Pattern::Ident(self.parse_binding_ident()?)),
        }
    }

    fn parse_array_binding(&mut self) -> Result<Pattern, SyntaxError> {
        let open = self.expect_punct(LexGoal::RegExp, Punct::LBracket)?;
        let mut elements: Vec<Option<Pattern>> = Vec::new();
        let mut rest = None;
        loop {
            if self.at_punct(LexGoal::Div, Punct::RBracket)? {
                break;
            }
            if self.eat_punct(LexGoal::RegExp, Punct::Comma)? {
                elements.push(None); // elision
                continue;
            }
            if self.eat_punct(LexGoal::RegExp, Punct::Ellipsis)? {
                let target = self.parse_binding_pattern()?;
                let span = pat_span(&target);
                rest = Some(Box::new(Pattern::Rest {
                    target: Box::new(target),
                    span,
                }));
                break;
            }
            elements.push(Some(self.parse_binding_element()?));
            if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                break;
            }
        }
        let close = self.expect_punct(LexGoal::Div, Punct::RBracket)?;
        if let Some(r) = rest {
            elements.push(Some(*r));
        }
        Ok(Pattern::Array {
            elements,
            span: open.span.merge(close.span),
        })
    }

    fn parse_object_binding(&mut self) -> Result<Pattern, SyntaxError> {
        let open = self.expect_punct(LexGoal::RegExp, Punct::LBrace)?;
        let mut props = Vec::new();
        let mut rest = None;
        loop {
            if self.at_punct(LexGoal::Div, Punct::RBrace)? {
                break;
            }
            if self.eat_punct(LexGoal::RegExp, Punct::Ellipsis)? {
                let target = self.parse_binding_pattern()?;
                rest = Some(Box::new(target));
                break;
            }
            let key = self.parse_property_key()?;
            if self.eat_punct(LexGoal::Div, Punct::Colon)? {
                let value = self.parse_binding_element()?;
                let span = pat_span(&value);
                props.push(ObjectPatProp::Prop { key, value, span });
            } else {
                // Shorthand: `{ a }`, `{ a = 1 }`.
                let name = match &key {
                    PropKey::Ident(id) => id.clone(),
                    _ => {
                        return Err(self.error(
                            SyntaxErrorKind::InvalidDestructuring,
                            open.span,
                            "shorthand property must be an identifier",
                        ))
                    }
                };
                self.check_binding_name(&name.name, name.span)?;
                let value = if self.eat_punct(LexGoal::Div, Punct::Eq)? {
                    let d = self.parse_assignment()?;
                    let span = name.span.merge(last_expr_span(&d));
                    Pattern::Assign {
                        target: Box::new(Pattern::Ident(name)),
                        value: d,
                        span,
                    }
                } else {
                    Pattern::Ident(name)
                };
                let span = pat_span(&value);
                props.push(ObjectPatProp::Prop { key, value, span });
            }
            if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                break;
            }
        }
        let close = self.expect_punct(LexGoal::Div, Punct::RBrace)?;
        Ok(Pattern::Object {
            props,
            rest,
            span: open.span.merge(close.span),
        })
    }

    /// Property key: ident/keyword name, string, number, or computed.
    fn parse_property_key(&mut self) -> Result<PropKey, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::Identifier(name) => {
                let id = Ident {
                    name: name.to_string(),
                    span: t.span,
                };
                self.advance(LexGoal::RegExp)?;
                Ok(PropKey::Ident(id))
            }
            TokenKind::Keyword(k) => {
                let id = Ident {
                    name: k.as_str().to_string(),
                    span: t.span,
                };
                self.advance(LexGoal::RegExp)?;
                Ok(PropKey::Ident(id))
            }
            TokenKind::StringLit { cooked, .. } => {
                let cooked = cooked.clone();
                self.advance(LexGoal::RegExp)?;
                Ok(PropKey::Str {
                    cooked,
                    span: t.span,
                })
            }
            TokenKind::Numeric { raw, .. } => {
                let raw = raw.to_string();
                self.advance(LexGoal::RegExp)?;
                Ok(PropKey::Num { raw, span: t.span })
            }
            TokenKind::Punctuator(Punct::LBracket) => {
                self.advance(LexGoal::RegExp)?;
                let expr = Box::new(self.parse_assignment()?);
                self.expect_punct(LexGoal::Div, Punct::RBracket)?;
                Ok(PropKey::Computed {
                    expr,
                    span: t
                        .span
                        .merge(Span::new(self.prev_end() - 1, self.prev_end())),
                })
            }
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("expected a property key, found {}", t),
            )),
        }
    }

    // ---- expressions ------------------------------------------------

    /// Comma expression (`a, b, c`).
    fn parse_expression(&mut self) -> Result<Expr, SyntaxError> {
        self.depth += 1;
        if self.depth > MAX_NESTING_DEPTH {
            self.depth -= 1;
            let t = self.peek(LexGoal::RegExp)?;
            return Err(self.error(
                SyntaxErrorKind::DepthLimit,
                t.span,
                "maximum nesting depth exceeded",
            ));
        }
        let r = self.parse_expression_inner();
        self.depth -= 1;
        r
    }

    fn parse_expression_inner(&mut self) -> Result<Expr, SyntaxError> {
        let first = self.parse_assignment()?;
        if self.at_punct(LexGoal::Div, Punct::Comma)? {
            let mut exprs = vec![first];
            let mut span = last_expr_span(&exprs[0]);
            while self.eat_punct(LexGoal::Div, Punct::Comma)? {
                let e = self.parse_assignment()?;
                span = span.merge(last_expr_span(&e));
                exprs.push(e);
            }
            Ok(Expr::Sequence { exprs, span })
        } else {
            Ok(first)
        }
    }

    /// AssignmentExpression: arrows, `yield`, assignments, conditional.
    fn parse_assignment(&mut self) -> Result<Expr, SyntaxError> {
        // `yield` (generators): restricted production — no argument after a
        // line break or before a closing token.
        let t = self.peek(LexGoal::RegExp)?;
        if t.is_ident_named("yield") {
            if self.in_generator {
                let start = t.span;
                self.advance(LexGoal::RegExp)?;
                let nt = self.peek(LexGoal::RegExp)?;
                let no_arg = nt.newline_before()
                    || matches!(
                        nt.kind,
                        TokenKind::Punctuator(
                            Punct::RParen
                                | Punct::RBracket
                                | Punct::RBrace
                                | Punct::Comma
                                | Punct::Semi
                                | Punct::Colon
                        ) | TokenKind::Eof
                    );
                if no_arg {
                    return Ok(Expr::Yield {
                        argument: None,
                        delegate: false,
                        span: Span::new(start.start, self.prev_end()),
                    });
                }
                let delegate = self.eat_punct(LexGoal::RegExp, Punct::Star)?;
                let arg = self.parse_assignment()?;
                let span = start.merge(last_expr_span(&arg));
                return Ok(Expr::Yield {
                    argument: Some(Box::new(arg)),
                    delegate,
                    span,
                });
            }
            if self.strict || self.in_module {
                return Err(self.error(
                    SyntaxErrorKind::StrictModeViolation,
                    t.span,
                    "`yield` is a reserved word here",
                ));
            }
        }

        let mark = self.deferred.len();
        let left = self.parse_conditional()?;

        // `params => body` — only a bare identifier can appear here; cover
        // parenthesized params are resolved at the `(` site.
        if self.at_punct(LexGoal::Div, Punct::Arrow)? {
            let params = match left {
                Expr::Ident(id) => {
                    self.check_binding_name(&id.name, id.span)?;
                    vec![Pattern::Ident(id)]
                }
                other => {
                    return Err(self.error(
                        SyntaxErrorKind::InvalidAssignmentTarget,
                        last_expr_span(&other),
                        "invalid arrow function parameters",
                    ))
                }
            };
            self.deferred.truncate(mark);
            return self.finish_arrow(false, params);
        }

        if let Some(op) = self.peek_assign_op()? {
            let target = self.convert_to_pattern(left, mark)?;
            if op != AssignOp::Assign {
                // Compound assignment: destructuring is not allowed.
                match &target {
                    Pattern::Ident(_)
                    | Pattern::Member {
                        optional: false, ..
                    } => {}
                    Pattern::Member {
                        optional: true,
                        span: ospan,
                        ..
                    } => {
                        return Err(self.error(
                            SyntaxErrorKind::InvalidAssignmentTarget,
                            *ospan,
                            "optional chain cannot be an assignment target",
                        ))
                    }
                    _ => {
                        return Err(self.error(
                            SyntaxErrorKind::InvalidAssignmentTarget,
                            pat_span(&target),
                            "invalid target for compound assignment",
                        ))
                    }
                }
            }
            self.advance(LexGoal::Div)?;
            let value = self.parse_assignment()?;
            let span = pat_span(&target).merge(last_expr_span(&value));
            return Ok(Expr::Assign {
                op,
                target: Box::new(target),
                value: Box::new(value),
                span,
            });
        }

        Ok(left)
    }

    /// `=> body` (params already converted).
    fn finish_arrow(&mut self, is_async: bool, params: Vec<Pattern>) -> Result<Expr, SyntaxError> {
        self.expect_punct(LexGoal::Div, Punct::Arrow)?;
        let saved = (self.in_function, self.in_generator, self.in_async);
        self.in_function = true;
        self.in_generator = false;
        self.in_async = is_async || self.in_async;
        let body = if self.at_punct(LexGoal::RegExp, Punct::LBrace)? {
            let (stmts, _) = self.parse_function_body()?;
            ArrowBody::Block(stmts)
        } else {
            ArrowBody::Expr(self.parse_assignment()?)
        };
        (self.in_function, self.in_generator, self.in_async) = saved;
        let span = match &body {
            ArrowBody::Expr(e) => last_expr_span(e),
            ArrowBody::Block(_) => Span::new(0, self.prev_end()),
        };
        Ok(Expr::Arrow(Box::new(ArrowFn {
            is_async,
            params,
            body,
            span: Span::new(span.start, self.prev_end()),
        })))
    }

    /// Peek an assignment operator (in operator position).
    fn peek_assign_op(&mut self) -> Result<Option<AssignOp>, SyntaxError> {
        let t = self.peek(LexGoal::Div)?;
        Ok(match t.kind {
            TokenKind::Punctuator(p) => match p {
                Punct::Eq => Some(AssignOp::Assign),
                Punct::PlusEq => Some(AssignOp::Add),
                Punct::MinusEq => Some(AssignOp::Sub),
                Punct::StarEq => Some(AssignOp::Mul),
                Punct::SlashEq => Some(AssignOp::Div),
                Punct::PercentEq => Some(AssignOp::Mod),
                Punct::StarStarEq => Some(AssignOp::Pow),
                Punct::ShlEq => Some(AssignOp::Shl),
                Punct::ShrEq => Some(AssignOp::Shr),
                Punct::UshrEq => Some(AssignOp::Ushr),
                Punct::AmpEq => Some(AssignOp::BitAnd),
                Punct::PipeEq => Some(AssignOp::BitOr),
                Punct::CaretEq => Some(AssignOp::BitXor),
                Punct::AmpAmpEq => Some(AssignOp::And),
                Punct::PipePipeEq => Some(AssignOp::Or),
                Punct::QuestionQuestionEq => Some(AssignOp::Coalesce),
                _ => None,
            },
            _ => None,
        })
    }

    /// Convert an assignment target expression to a [`Pattern`], forgiving
    /// cover-grammar deferred errors inside the converted spans.
    fn convert_to_pattern(&mut self, left: Expr, mark: usize) -> Result<Pattern, SyntaxError> {
        let mut forgiven = Vec::new();
        let pat = expr_to_pattern_inner(left, true, true, &mut forgiven)?;
        self.forgive_cover_errors(&forgiven);
        let _ = mark;
        Ok(pat)
    }

    /// Convert `e` to a destructuring target pattern (assignments,
    /// `for-in`/`for-of` heads) and forgive cover errors in converted spans.
    fn target_pattern(&mut self, e: Expr, allow_member: bool) -> Result<Pattern, SyntaxError> {
        let mut forgiven = Vec::new();
        let pat = expr_to_pattern_inner(e, allow_member, true, &mut forgiven)?;
        if self.strict {
            if let Pattern::Ident(id) = &pat {
                if matches!(id.name.as_str(), "eval" | "arguments" | "yield" | "await") {
                    return Err(self.error(
                        SyntaxErrorKind::StrictModeViolation,
                        id.span,
                        format!(
                            "{:?} is not a valid assignment target in strict mode",
                            id.name
                        ),
                    ));
                }
            }
        }
        self.forgive_cover_errors(&forgiven);
        Ok(pat)
    }

    /// Drop pending cover errors whose spans fall inside converted pattern
    /// nodes (the cover was legitimately reinterpreted).
    fn forgive_cover_errors(&mut self, forgiven: &[Span]) {
        self.deferred = std::mem::take(&mut self.deferred)
            .into_iter()
            .filter(|(span, _)| {
                !forgiven
                    .iter()
                    .any(|f| f.start <= span.start && span.end <= f.end)
            })
            .collect();
    }

    fn parse_conditional(&mut self) -> Result<Expr, SyntaxError> {
        let test = self.parse_binary(0)?;
        if self.eat_punct(LexGoal::Div, Punct::Question)? {
            let consequent = self.parse_assignment()?;
            self.expect_punct(LexGoal::Div, Punct::Colon)?;
            let alternate = self.parse_assignment()?;
            let span = last_expr_span(&test).merge(last_expr_span(&alternate));
            Ok(Expr::Cond {
                test: Box::new(test),
                consequent: Box::new(consequent),
                alternate: Box::new(alternate),
                span,
            })
        } else {
            Ok(test)
        }
    }

    // ---- binary / unary --------------------------------------------

    fn parse_binary(&mut self, min_prec: u8) -> Result<Expr, SyntaxError> {
        let (mut left, mut left_is_unary) = self.parse_unary()?;
        loop {
            let t = self.peek(LexGoal::Div)?;
            let op_info = bin_op_of(&t, self.no_in);
            let (op, prec, right_assoc) = match op_info {
                Some(x) => x,
                None => break,
            };
            if prec < min_prec {
                break;
            }
            if matches!(op, BinOp::Bin(BinaryOp::Pow)) && left_is_unary {
                return Err(self.error(
                    SyntaxErrorKind::UnexpectedToken,
                    t.span,
                    "unparenthesized unary operand of `**` is a syntax error",
                ));
            }
            self.advance(LexGoal::Div)?;
            let right = self.parse_binary(if right_assoc { prec } else { prec + 1 })?;
            // `??` cannot mix with `||`/`&&` without parentheses.
            check_nullish_mix(op, &left, &right, t.span)?;
            let span = last_expr_span(&left).merge(last_expr_span(&right));
            left = match op {
                BinOp::Log(lo) => Expr::Logical {
                    op: lo,
                    left: Box::new(left),
                    right: Box::new(right),
                    span,
                },
                BinOp::Bin(bo) => Expr::Binary {
                    op: bo,
                    left: Box::new(left),
                    right: Box::new(right),
                    span,
                },
            };
            left_is_unary = false;
        }
        Ok(left)
    }

    /// Prefix unary / update, then postfix update.
    fn parse_unary(&mut self) -> Result<(Expr, bool), SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        let uop = match &t.kind {
            TokenKind::Keyword(Keyword::Delete) => Some(UnaryOp::Delete),
            TokenKind::Keyword(Keyword::Void) => Some(UnaryOp::Void),
            TokenKind::Keyword(Keyword::Typeof) => Some(UnaryOp::Typeof),
            TokenKind::Punctuator(Punct::Plus) => Some(UnaryOp::Plus),
            TokenKind::Punctuator(Punct::Minus) => Some(UnaryOp::Minus),
            TokenKind::Punctuator(Punct::Tilde) => Some(UnaryOp::BitNot),
            TokenKind::Punctuator(Punct::Bang) => Some(UnaryOp::Not),
            _ => None,
        };
        if let Some(op) = uop {
            let start = t.span;
            self.advance(LexGoal::RegExp)?;
            let (arg, _) = self.parse_unary()?;
            if op == UnaryOp::Delete {
                if let Expr::Ident(id) = &arg {
                    if self.strict {
                        return Err(self.error(
                            SyntaxErrorKind::StrictModeViolation,
                            id.span,
                            "`delete` of an unqualified identifier is not allowed in strict mode",
                        ));
                    }
                }
            }
            let span = start.merge(last_expr_span(&arg));
            return Ok((
                Expr::Unary {
                    op,
                    argument: Box::new(arg),
                    span,
                },
                true,
            ));
        }
        // Prefix ++/--
        let up = match &t.kind {
            TokenKind::Punctuator(Punct::PlusPlus) => Some(UpdateOp::Inc),
            TokenKind::Punctuator(Punct::MinusMinus) => Some(UpdateOp::Dec),
            _ => None,
        };
        if let Some(op) = up {
            let start = t.span;
            self.advance(LexGoal::RegExp)?;
            let (arg, _) = self.parse_unary()?;
            check_update_target(&arg).map_err(|m| {
                self.error(
                    SyntaxErrorKind::InvalidAssignmentTarget,
                    last_expr_span(&arg),
                    m,
                )
            })?;
            let span = start.merge(last_expr_span(&arg));
            return Ok((
                Expr::Update {
                    op,
                    prefix: true,
                    argument: Box::new(arg),
                    span,
                },
                false,
            ));
        }
        // `await expr` in async contexts.
        if t.is_ident_named("await") && self.allow_await() && !t.newline_before() {
            let start = t.span;
            self.advance(LexGoal::RegExp)?;
            let (arg, _) = self.parse_unary()?;
            let span = start.merge(last_expr_span(&arg));
            return Ok((
                Expr::Await {
                    argument: Box::new(arg),
                    span,
                },
                true,
            ));
        }
        // Postfix path.
        let expr = self.parse_lhs()?;
        let t = self.peek(LexGoal::Div)?;
        if !t.newline_before() {
            let op = match &t.kind {
                TokenKind::Punctuator(Punct::PlusPlus) => Some(UpdateOp::Inc),
                TokenKind::Punctuator(Punct::MinusMinus) => Some(UpdateOp::Dec),
                _ => None,
            };
            if let Some(op) = op {
                check_update_target(&expr)
                    .map_err(|m| self.error(SyntaxErrorKind::InvalidAssignmentTarget, t.span, m))?;
                self.advance(LexGoal::Div)?;
                let span = last_expr_span(&expr).merge(Span::new(t.span.start, self.prev_end()));
                return Ok((
                    Expr::Update {
                        op,
                        prefix: false,
                        argument: Box::new(expr),
                        span,
                    },
                    false,
                ));
            }
        }
        Ok((expr, false))
    }

    /// `await` is allowed inside async functions/arrows and at module top
    /// level. It remains a syntax error in classic scripts and inside nested
    /// non-async functions of a module.
    fn allow_await(&self) -> bool {
        self.in_async || (self.in_module && !self.in_function)
    }

    // ---- call/member chains and primaries -------------------------

    fn parse_lhs(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = if self.at_kw(LexGoal::RegExp, Keyword::New)? {
            self.parse_new()?
        } else {
            self.parse_primary()?
        };
        loop {
            if matches!(expr, Expr::Arrow(_)) {
                // A completed arrow is an AssignmentExpression; nothing may
                // chain onto it at this level.
                break;
            }
            let t = self.peek(LexGoal::Div)?;
            match &t.kind {
                TokenKind::Punctuator(Punct::Dot) => {
                    self.advance(LexGoal::Div)?;
                    let key = self.parse_member_key(t.span)?;
                    let span = last_expr_span(&expr).merge(key_span(&key));
                    expr = Expr::Member {
                        object: Box::new(expr),
                        property: key,
                        optional: false,
                        span,
                    };
                }
                TokenKind::Punctuator(Punct::QuestionDot) => {
                    self.advance(LexGoal::Div)?;
                    let after = self.peek(LexGoal::Div)?;
                    if matches!(after.kind, TokenKind::Punctuator(Punct::LParen)) {
                        let (items, _) = self.parse_paren_cover()?;
                        let args = cover_items_to_args(items)?;
                        let span =
                            last_expr_span(&expr).merge(Span::new(t.span.start, self.prev_end()));
                        expr = Expr::Call {
                            callee: Box::new(expr),
                            args,
                            optional: true,
                            span,
                        };
                    } else if matches!(after.kind, TokenKind::Punctuator(Punct::LBracket)) {
                        self.advance(LexGoal::Div)?;
                        let idx = self.parse_expression()?;
                        self.expect_punct(LexGoal::Div, Punct::RBracket)?;
                        let span =
                            last_expr_span(&expr).merge(Span::new(t.span.start, self.prev_end()));
                        expr = Expr::Member {
                            object: Box::new(expr),
                            property: PropKey::Computed {
                                expr: Box::new(idx),
                                span: after.span,
                            },
                            optional: true,
                            span,
                        };
                    } else {
                        let key = self.parse_member_key(after.span)?;
                        let span = last_expr_span(&expr).merge(key_span(&key));
                        expr = Expr::Member {
                            object: Box::new(expr),
                            property: key,
                            optional: true,
                            span,
                        };
                    }
                }
                TokenKind::Punctuator(Punct::LBracket) => {
                    self.advance(LexGoal::Div)?;
                    let idx = self.parse_expression()?;
                    self.expect_punct(LexGoal::Div, Punct::RBracket)?;
                    let span =
                        last_expr_span(&expr).merge(Span::new(t.span.start, self.prev_end()));
                    expr = Expr::Member {
                        object: Box::new(expr),
                        property: PropKey::Computed {
                            expr: Box::new(idx),
                            span: t.span,
                        },
                        optional: false,
                        span,
                    };
                }
                TokenKind::Punctuator(Punct::LParen) => {
                    // `async ( ... )` may be an async arrow (cover grammar).
                    let async_arrow = matches!(&expr, Expr::Ident(id) if id.name == "async")
                        && !t.newline_before();
                    let (items, _) = self.parse_paren_cover()?;
                    if async_arrow && self.at_punct(LexGoal::Div, Punct::Arrow)? {
                        let params = self.cover_items_to_params(items)?;
                        return self.finish_arrow(true, params);
                    }
                    let args = cover_items_to_args(items)?;
                    let span =
                        last_expr_span(&expr).merge(Span::new(t.span.start, self.prev_end()));
                    expr = Expr::Call {
                        callee: Box::new(expr),
                        args,
                        optional: false,
                        span,
                    };
                }
                TokenKind::Template { .. } => {
                    let template = self.parse_template()?;
                    let span = last_expr_span(&expr).merge(template.span);
                    expr = Expr::TaggedTemplate {
                        tag: Box::new(expr),
                        template: Box::new(template),
                        span,
                    };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    /// `a.b`, `a?.b`, `a.#x` property names after `.`.
    fn parse_member_key(&mut self, dot_span: Span) -> Result<PropKey, SyntaxError> {
        let t = self.peek(LexGoal::Div)?;
        match &t.kind {
            TokenKind::Identifier(name) => {
                let id = Ident {
                    name: name.to_string(),
                    span: t.span,
                };
                self.advance(LexGoal::Div)?;
                Ok(PropKey::Ident(id))
            }
            TokenKind::Keyword(k) => {
                let id = Ident {
                    name: k.as_str().to_string(),
                    span: t.span,
                };
                self.advance(LexGoal::Div)?;
                Ok(PropKey::Ident(id))
            }
            TokenKind::PrivateIdentifier(name) => {
                let name = name.to_string();
                self.advance(LexGoal::Div)?;
                Ok(PropKey::Private { name, span: t.span })
            }
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span.merge(dot_span),
                format!("expected a property name, found {}", t),
            )),
        }
    }

    fn parse_new(&mut self) -> Result<Expr, SyntaxError> {
        let start = self.expect_kw_token(Keyword::New)?.span;
        if self.at_punct(LexGoal::Div, Punct::Dot)? {
            self.advance(LexGoal::Div)?;
            let t = self.peek(LexGoal::Div)?;
            if t.is_ident_named("target") {
                self.advance(LexGoal::Div)?;
                return Ok(Expr::NewTarget {
                    span: start.merge(t.span),
                });
            }
            return Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                "expected `target` after `new.`",
            ));
        }
        let callee = self.parse_new_callee()?;
        if matches!(&callee, Expr::Arrow(_)) {
            return Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                last_expr_span(&callee),
                "arrow functions cannot be `new` callees",
            ));
        }
        let (items, _) = if self.at_punct(LexGoal::Div, Punct::LParen)? {
            self.parse_paren_cover()?
        } else {
            (Vec::new(), false)
        };
        let args = cover_items_to_args(items)?;
        let span = start.merge(Span::new(0, self.prev_end()));
        Ok(Expr::New {
            callee: Box::new(callee),
            args,
            span: Span::new(span.start, self.prev_end()),
        })
    }

    /// MemberExpression for `new` callees (no call arguments).
    fn parse_new_callee(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = if self.at_kw(LexGoal::RegExp, Keyword::New)? {
            self.parse_new()?
        } else {
            self.parse_primary()?
        };
        loop {
            if matches!(expr, Expr::Arrow(_)) {
                break;
            }
            let t = self.peek(LexGoal::Div)?;
            match &t.kind {
                TokenKind::Punctuator(Punct::Dot) => {
                    self.advance(LexGoal::Div)?;
                    let key = self.parse_member_key(t.span)?;
                    let span = last_expr_span(&expr).merge(key_span(&key));
                    expr = Expr::Member {
                        object: Box::new(expr),
                        property: key,
                        optional: false,
                        span,
                    };
                }
                TokenKind::Punctuator(Punct::QuestionDot) => {
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        t.span,
                        "optional chain not allowed in `new` callee",
                    ))
                }
                TokenKind::Punctuator(Punct::LBracket) => {
                    self.advance(LexGoal::Div)?;
                    let idx = self.parse_expression()?;
                    self.expect_punct(LexGoal::Div, Punct::RBracket)?;
                    let span =
                        last_expr_span(&expr).merge(Span::new(t.span.start, self.prev_end()));
                    expr = Expr::Member {
                        object: Box::new(expr),
                        property: PropKey::Computed {
                            expr: Box::new(idx),
                            span: t.span,
                        },
                        optional: false,
                        span,
                    };
                }
                TokenKind::Template { .. } => {
                    let template = self.parse_template()?;
                    let span = last_expr_span(&expr).merge(template.span);
                    expr = Expr::TaggedTemplate {
                        tag: Box::new(expr),
                        template: Box::new(template),
                        span,
                    };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    /// `( item, ... )` — the parenthesized cover (grouping / call args /
    /// arrow parameters). Assumes `(` was consumed; consumes the `)`.
    fn parse_paren_cover(&mut self) -> Result<(Vec<CoverItem>, bool), SyntaxError> {
        self.expect_punct(LexGoal::Div, Punct::LParen)?;
        let mut items = Vec::new();
        let mut trailing = false;
        loop {
            if self.eat_punct(LexGoal::Div, Punct::RParen)? {
                break;
            }
            if self.eat_punct(LexGoal::RegExp, Punct::Ellipsis)? {
                let arg = self.parse_assignment()?;
                let span = last_expr_span(&arg);
                items.push(CoverItem::Spread(arg, span));
                self.expect_punct(LexGoal::Div, Punct::RParen)?;
                break;
            }
            items.push(CoverItem::Expr(self.parse_assignment()?));
            if self.eat_punct(LexGoal::Div, Punct::Comma)? {
                if self.at_punct(LexGoal::Div, Punct::RParen)? {
                    self.advance(LexGoal::Div)?;
                    trailing = true;
                    break;
                }
                continue;
            }
            self.expect_punct(LexGoal::Div, Punct::RParen)?;
            break;
        }
        Ok((items, trailing))
    }

    /// Cover items → arrow parameters (spread becomes rest).
    fn cover_items_to_params(
        &mut self,
        items: Vec<CoverItem>,
    ) -> Result<Vec<Pattern>, SyntaxError> {
        let mut params = Vec::new();
        let n = items.len();
        let mut all_forgiven = Vec::new();
        for (i, item) in items.into_iter().enumerate() {
            match item {
                CoverItem::Expr(e) => {
                    let mut forgiven = Vec::new();
                    let p = expr_to_pattern_inner(e, false, false, &mut forgiven).map_err(
                        |mut err| {
                            err.message = format!("invalid arrow parameter: {}", err.message);
                            err
                        },
                    )?;
                    all_forgiven.extend(forgiven);
                    params.push(p);
                }
                CoverItem::Spread(arg, span) => {
                    if i + 1 != n {
                        return Err(self.error(
                            SyntaxErrorKind::InvalidDestructuring,
                            span,
                            "rest element must be last",
                        ));
                    }
                    let mut forgiven = Vec::new();
                    let target = expr_to_pattern_inner(arg, false, false, &mut forgiven)?;
                    all_forgiven.extend(forgiven);
                    params.push(Pattern::Rest {
                        target: Box::new(target),
                        span,
                    });
                }
            }
        }
        self.forgive_cover_errors(&all_forgiven);
        Ok(params)
    }

    /// Consume a template continuation chunk (after a substitution's `}`).
    fn advance_template_chunk(&mut self) -> Result<Token<'a>, SyntaxError> {
        let t = self.tok.next_template_chunk()?;
        self.last_end = t.span.end;
        Ok(t)
    }

    fn parse_primary(&mut self) -> Result<Expr, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::Keyword(Keyword::This) => {
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::This { span: t.span })
            }
            TokenKind::Keyword(Keyword::Super) => {
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Super { span: t.span })
            }
            TokenKind::Keyword(Keyword::Null) => {
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Null { span: t.span })
            }
            TokenKind::Keyword(Keyword::True) => {
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Bool {
                    value: true,
                    span: t.span,
                })
            }
            TokenKind::Keyword(Keyword::False) => {
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Bool {
                    value: false,
                    span: t.span,
                })
            }
            TokenKind::Keyword(Keyword::Function) => {
                let f = self.parse_function(false, false)?;
                Ok(Expr::Function(Box::new(f)))
            }
            TokenKind::Keyword(Keyword::Class) => {
                let c = self.parse_class(false)?;
                Ok(Expr::Class(Box::new(c)))
            }
            TokenKind::Keyword(Keyword::Import) => {
                self.advance(LexGoal::RegExp)?;
                if self.eat_punct(LexGoal::Div, Punct::Dot)? {
                    let t2 = self.peek(LexGoal::Div)?;
                    if t2.is_ident_named("meta") {
                        self.advance(LexGoal::Div)?;
                        // `import.meta` is only allowed in modules
                        // (ECMA-262, Module goal early error).
                        if !self.in_module {
                            return Err(self.error(
                                SyntaxErrorKind::UnexpectedToken,
                                t2.span,
                                "`import.meta` is only allowed in modules",
                            ));
                        }
                        return Ok(Expr::ImportMeta {
                            span: t.span.merge(t2.span),
                        });
                    }
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        t2.span,
                        "expected `meta` after `import.`",
                    ));
                }
                if self.at_punct(LexGoal::RegExp, Punct::LParen)? {
                    let (items, _) = self.parse_paren_cover()?;
                    let mut args = cover_items_to_args(items)?;
                    if args.len() != 1 {
                        return Err(self.error(
                            SyntaxErrorKind::UnexpectedToken,
                            t.span,
                            "`import()` takes exactly one argument",
                        ));
                    }
                    let source = Box::new(args.pop().unwrap());
                    return Ok(Expr::ImportCall {
                        source,
                        span: Span::new(t.span.start, self.prev_end()),
                    });
                }
                Err(self.error(
                    SyntaxErrorKind::UnexpectedToken,
                    t.span,
                    "`import` can only appear as a declaration or `import()`/`import.meta`",
                ))
            }
            TokenKind::Keyword(_) => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("unexpected token {}", t),
            )),
            TokenKind::Identifier(name) => {
                // `async` prefix for async arrows / async calls (cover).
                if name == "async"
                    && !t.newline_before()
                    && !t.flags.contains(TokenFlags::CONTAINS_ESCAPE)
                {
                    let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::Div)?;
                    if !nxt.newline_before() {
                        match &nxt.kind {
                            // `async function (...) { ... }` expression.
                            TokenKind::Keyword(Keyword::Function) => {
                                self.advance(LexGoal::RegExp)?; // `async`
                                let f = self.parse_function(true, false)?;
                                return Ok(Expr::Function(Box::new(f)));
                            }
                            TokenKind::Punctuator(Punct::LParen) => {
                                self.advance(LexGoal::RegExp)?; // `async`
                                let (items, _) = self.parse_paren_cover()?;
                                if self.at_punct(LexGoal::Div, Punct::Arrow)? {
                                    let params = self.cover_items_to_params(items)?;
                                    return self.finish_arrow(true, params);
                                }
                                let args = cover_items_to_args(items)?;
                                let id = Ident {
                                    name: "async".to_string(),
                                    span: t.span,
                                };
                                return Ok(Expr::Call {
                                    callee: Box::new(Expr::Ident(id)),
                                    args,
                                    optional: false,
                                    span: Span::new(t.span.start, self.prev_end()),
                                });
                            }
                            TokenKind::Identifier(_) => {
                                self.advance(LexGoal::RegExp)?; // `async`
                                let p = self.parse_binding_ident()?;
                                if !self.at_punct(LexGoal::Div, Punct::Arrow)? {
                                    let t2 = self.peek(LexGoal::Div)?;
                                    return Err(self.error(
                                        SyntaxErrorKind::UnexpectedToken,
                                        t2.span,
                                        "expected `=>` in async arrow function",
                                    ));
                                }
                                return self.finish_arrow(true, vec![Pattern::Ident(p)]);
                            }
                            _ => {}
                        }
                    }
                }
                let id = Ident {
                    name: name.to_string(),
                    span: t.span,
                };
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Ident(id))
            }
            TokenKind::Numeric { raw, value } => {
                if t.flags.contains(TokenFlags::LEGACY_OCTAL) && self.strict {
                    return Err(self.error(
                        SyntaxErrorKind::StrictModeViolation,
                        t.span,
                        "legacy octal literals are not allowed in strict mode",
                    ));
                }
                let raw = raw.to_string();
                let _ = value;
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Num { raw, span: t.span })
            }
            TokenKind::StringLit { raw, cooked } => {
                if t.flags.contains(TokenFlags::OCTAL_ESCAPE) && self.strict {
                    return Err(self.error(
                        SyntaxErrorKind::StrictModeViolation,
                        t.span,
                        "octal escape sequences are not allowed in strict mode",
                    ));
                }
                let raw = raw.to_string();
                let cooked = cooked.clone();
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Str {
                    raw,
                    cooked,
                    span: t.span,
                })
            }
            TokenKind::Regex { pattern, flags } => {
                let pattern = pattern.to_string();
                let flags = flags.to_string();
                self.advance(LexGoal::RegExp)?;
                Ok(Expr::Regex {
                    pattern,
                    flags,
                    span: t.span,
                })
            }
            TokenKind::Template { .. } => {
                let tpl = self.parse_template()?;
                for c in &tpl.chunks {
                    if c.cooked.is_none() {
                        return Err(self.error(
                            SyntaxErrorKind::InvalidEscape,
                            tpl.span,
                            "invalid escape sequence in template literal (only allowed in tagged templates)",
                        ));
                    }
                }
                Ok(Expr::Template(Box::new(tpl)))
            }
            TokenKind::Punctuator(Punct::LParen) => {
                let (items, trailing) = self.parse_paren_cover()?;
                if self.at_punct(LexGoal::Div, Punct::Arrow)? {
                    let params = self.cover_items_to_params(items)?;
                    return self.finish_arrow(false, params);
                }
                // Grouping / sequence.
                if trailing {
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        Span::new(t.span.start, self.prev_end()),
                        "unexpected trailing comma in parenthesized expression",
                    ));
                }
                let mut exprs = Vec::new();
                let mut span = t.span;
                for item in items {
                    match item {
                        CoverItem::Expr(e) => {
                            span = span.merge(last_expr_span(&e));
                            exprs.push(e);
                        }
                        CoverItem::Spread(_, sp) => {
                            return Err(self.error(
                                SyntaxErrorKind::InvalidDestructuring,
                                sp,
                                "rest element is only valid in parameter lists",
                            ))
                        }
                    }
                }
                if exprs.is_empty() {
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        Span::new(t.span.start, self.prev_end()),
                        "empty parenthesized expression",
                    ));
                }
                let span = span.merge(Span::new(
                    self.prev_end().saturating_sub(1),
                    self.prev_end(),
                ));
                let inner = if exprs.len() == 1 {
                    exprs.pop().unwrap()
                } else {
                    Expr::Sequence { exprs, span }
                };
                Ok(Expr::Paren {
                    inner: Box::new(inner),
                    span,
                })
            }
            TokenKind::Punctuator(Punct::LBracket) => self.parse_array_literal(),
            TokenKind::Punctuator(Punct::LBrace) => self.parse_object_literal(),
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("unexpected token {}", t),
            )),
        }
    }

    fn parse_template(&mut self) -> Result<TemplateExpr, SyntaxError> {
        let first = self.advance(LexGoal::RegExp)?;
        let start = first.span;
        let mut chunks = Vec::new();
        let mut substitutions = Vec::new();
        let mut last_span = first.span;
        match first.kind {
            TokenKind::Template { raw, cooked, pos } => {
                chunks.push(TemplateChunk {
                    raw: raw.to_string(),
                    cooked: cooked.ok(),
                    span: first.span,
                });
                if pos == TemplatePos::Tail {
                    return Ok(TemplateExpr {
                        chunks,
                        substitutions,
                        span: start.merge(last_span),
                    });
                }
            }
            _ => {
                return Err(self.error(
                    SyntaxErrorKind::UnterminatedTemplate,
                    first.span,
                    "expected a template chunk",
                ))
            }
        }
        loop {
            let e = self.parse_expression()?;
            substitutions.push(e);
            self.expect_punct(LexGoal::Div, Punct::RBrace)?;
            let t = self.advance_template_chunk()?;
            last_span = t.span;
            match t.kind {
                TokenKind::Template { raw, cooked, pos } => {
                    chunks.push(TemplateChunk {
                        raw: raw.to_string(),
                        cooked: cooked.ok(),
                        span: t.span,
                    });
                    if pos == TemplatePos::Tail {
                        break;
                    }
                }
                _ => {
                    return Err(self.error(
                        SyntaxErrorKind::UnterminatedTemplate,
                        t.span,
                        "expected a template chunk",
                    ))
                }
            }
        }
        Ok(TemplateExpr {
            chunks,
            substitutions,
            span: start.merge(last_span),
        })
    }

    fn parse_array_literal(&mut self) -> Result<Expr, SyntaxError> {
        let open = self.expect_punct(LexGoal::RegExp, Punct::LBracket)?;
        let mut elements: Vec<Option<Expr>> = Vec::new();
        loop {
            if self.at_punct(LexGoal::Div, Punct::RBracket)? {
                self.advance(LexGoal::Div)?;
                break;
            }
            if self.eat_punct(LexGoal::Div, Punct::Comma)? {
                elements.push(None); // elision
                continue;
            }
            if self.eat_punct(LexGoal::RegExp, Punct::Ellipsis)? {
                let arg = self.parse_assignment()?;
                let span = last_expr_span(&arg);
                elements.push(Some(Expr::Spread(Box::new(Spread {
                    argument: arg,
                    span,
                }))));
            } else {
                elements.push(Some(self.parse_assignment()?));
            }
            if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                self.expect_punct(LexGoal::Div, Punct::RBracket)?;
                break;
            }
        }
        Ok(Expr::Array(Box::new(ArrayLit {
            elements,
            span: open.span.merge(Span::new(
                self.prev_end().saturating_sub(1),
                self.prev_end(),
            )),
        })))
    }

    fn parse_object_literal(&mut self) -> Result<Expr, SyntaxError> {
        let open = self.expect_punct(LexGoal::RegExp, Punct::LBrace)?;
        let mut props: Vec<ObjectProp> = Vec::new();
        loop {
            if self.at_punct(LexGoal::Div, Punct::RBrace)? {
                self.advance(LexGoal::Div)?;
                break;
            }
            // `...spread`
            if self.eat_punct(LexGoal::RegExp, Punct::Ellipsis)? {
                let arg = self.parse_assignment()?;
                let span = last_expr_span(&arg);
                props.push(ObjectProp::Spread {
                    spread: Spread {
                        argument: arg,
                        span,
                    },
                });
            } else {
                // Modifiers: `async`, `get`, `set`, `*`.
                let t0 = self.peek(LexGoal::RegExp)?;
                let mut is_async = false;
                let mut is_generator = false;
                let mut accessor: Option<MethodKind> = None;
                if matches!(t0.kind, TokenKind::Punctuator(Punct::Star)) {
                    self.advance(LexGoal::RegExp)?;
                    is_generator = true;
                } else if t0.is_ident_named("async") && !t0.newline_before() {
                    let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::Div)?;
                    let starts_key = matches!(
                        nxt.kind,
                        TokenKind::Identifier(_)
                            | TokenKind::Keyword(_)
                            | TokenKind::StringLit { .. }
                            | TokenKind::Numeric { .. }
                            | TokenKind::Punctuator(Punct::LBracket | Punct::Star)
                    );
                    if starts_key && !nxt.newline_before() {
                        self.advance(LexGoal::RegExp)?;
                        is_async = true;
                        if self.eat_punct(LexGoal::RegExp, Punct::Star)? {
                            is_generator = true;
                        }
                    }
                } else if t0.is_ident_named("get") || t0.is_ident_named("set") {
                    // `get`/`set` accessors have no LineTerminator restriction
                    // before the keyword or the key (unlike `async`).
                    let is_get = t0.is_ident_named("get");
                    let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::Div)?;
                    let starts_key = matches!(
                        nxt.kind,
                        TokenKind::Identifier(_)
                            | TokenKind::Keyword(_)
                            | TokenKind::StringLit { .. }
                            | TokenKind::Numeric { .. }
                            | TokenKind::Punctuator(Punct::LBracket)
                    );
                    if starts_key {
                        self.advance(LexGoal::RegExp)?;
                        accessor = Some(if is_get {
                            MethodKind::Get
                        } else {
                            MethodKind::Set
                        });
                    }
                }

                // Key + body.
                let tkey = self.peek(LexGoal::RegExp)?;
                let key_is_plain_ident = matches!(tkey.kind, TokenKind::Identifier(_));
                let key = self.parse_property_key()?;
                if self.at_punct(LexGoal::Div, Punct::LParen)? {
                    // Method definition.
                    let kind = accessor.unwrap_or(MethodKind::Method);
                    let params = self.parse_params()?;
                    if kind == MethodKind::Get && !params.is_empty() {
                        return Err(self.error(
                            SyntaxErrorKind::UnexpectedToken,
                            tkey.span,
                            "getter must not have parameters",
                        ));
                    }
                    if kind == MethodKind::Set && params.len() != 1 {
                        return Err(self.error(
                            SyntaxErrorKind::UnexpectedToken,
                            tkey.span,
                            "setter must have exactly one parameter",
                        ));
                    }
                    let saved_gen = self.in_generator;
                    let saved_async = self.in_async;
                    self.in_generator = is_generator || self.in_generator;
                    self.in_async = is_async || self.in_async;
                    let (body, bspan) = self.parse_function_body()?;
                    self.in_generator = saved_gen;
                    self.in_async = saved_async;
                    props.push(ObjectProp::Method {
                        method: MethodDef {
                            key,
                            kind,
                            is_static: false,
                            is_async,
                            is_generator,
                            params,
                            body,
                            span: tkey.span.merge(bspan),
                        },
                    });
                } else if accessor.is_some() {
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        tkey.span,
                        "getter/setter must be followed by `(`",
                    ));
                } else if self.eat_punct(LexGoal::Div, Punct::Colon)? {
                    let value = self.parse_assignment()?;
                    let span = key_span(&key).merge(last_expr_span(&value));
                    props.push(ObjectProp::Prop { key, value, span });
                } else if key_is_plain_ident {
                    // Shorthand `{ a }` or cover `{ a = 1 }`.
                    let name = match key {
                        PropKey::Ident(id) => id,
                        _ => unreachable!(),
                    };
                    if self.eat_punct(LexGoal::Div, Punct::Eq)? {
                        let value = self.parse_assignment()?;
                        let span = name.span.merge(last_expr_span(&value));
                        // Cover grammar: legal only if this object is later
                        // reinterpreted as a destructuring pattern.
                        let err = self.error(
                            SyntaxErrorKind::InvalidDestructuring,
                            span,
                            "shorthand property with initializer is only valid in destructuring patterns",
                        );
                        self.deferred.push((span, err));
                        props.push(ObjectProp::ShorthandDefault { name, value, span });
                    } else {
                        let span = name.span;
                        props.push(ObjectProp::Shorthand { name, span });
                    }
                } else {
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        key_span(&key),
                        "expected `:` or `(` after property key",
                    ));
                }
            }
            if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                self.expect_punct(LexGoal::Div, Punct::RBrace)?;
                break;
            }
        }
        Ok(Expr::Object(Box::new(ObjectLit {
            props,
            span: open.span.merge(Span::new(
                self.prev_end().saturating_sub(1),
                self.prev_end(),
            )),
        })))
    }

    // ---- classes ----------------------------------------------------

    fn parse_class(&mut self, is_decl: bool) -> Result<Class, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Class)?.span;
        let t = self.peek(LexGoal::RegExp)?;
        let name = if t.is_identifier() {
            Some(self.parse_binding_ident()?)
        } else {
            if is_decl {
                return Err(self.error(
                    SyntaxErrorKind::UnexpectedToken,
                    t.span,
                    "class declaration requires a name",
                ));
            }
            None
        };
        let super_class = if self.eat_kw(LexGoal::RegExp, Keyword::Extends)? {
            Some(self.parse_new_callee()?)
        } else {
            None
        };
        self.expect_punct(LexGoal::RegExp, Punct::LBrace)?;
        // Class bodies are strict.
        let saved_strict = self.strict;
        self.strict = true;
        let mut members = Vec::new();
        let mut private_names: Vec<(String, Span)> = Vec::new();
        let mut ctor_span: Option<Span> = None;
        loop {
            let t = self.peek(LexGoal::RegExp)?;
            match t.kind {
                TokenKind::Punctuator(Punct::RBrace) => {
                    self.advance(LexGoal::RegExp)?;
                    break;
                }
                TokenKind::Eof => {
                    self.strict = saved_strict;
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedEof,
                        t.span,
                        "unexpected end of input in class body",
                    ));
                }
                TokenKind::Punctuator(Punct::Semi) => {
                    self.advance(LexGoal::RegExp)?;
                    continue;
                }
                _ => {}
            }
            // `static` modifier (not when `static` is the member name).
            let mut is_static = false;
            if t.is_ident_named("static") && !t.newline_before() {
                let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::Div)?;
                let is_modifier = !nxt.newline_before()
                    && !matches!(
                        nxt.kind,
                        TokenKind::Punctuator(
                            Punct::LParen | Punct::Eq | Punct::Semi | Punct::RBrace
                        )
                    );
                if is_modifier {
                    self.advance(LexGoal::RegExp)?;
                    is_static = true;
                }
            }
            // `static { ... }` block.
            if is_static && self.at_punct(LexGoal::RegExp, Punct::LBrace)? {
                let (body, bspan) = self.parse_block_body()?;
                members.push(ClassMember::StaticBlock { body, span: bspan });
                continue;
            }
            // Modifiers: `*`, `async`, `get`, `set`.
            let mut is_async = false;
            let mut is_generator = false;
            let mut accessor: Option<MethodKind> = None;
            let t0 = self.peek(LexGoal::RegExp)?;
            if matches!(t0.kind, TokenKind::Punctuator(Punct::Star)) {
                self.advance(LexGoal::RegExp)?;
                is_generator = true;
            } else if t0.is_ident_named("async") && !t0.newline_before() {
                let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::Div)?;
                let starts_key = matches!(
                    nxt.kind,
                    TokenKind::Identifier(_)
                        | TokenKind::Keyword(_)
                        | TokenKind::StringLit { .. }
                        | TokenKind::Numeric { .. }
                        | TokenKind::PrivateIdentifier(_)
                        | TokenKind::Punctuator(Punct::LBracket | Punct::Star)
                );
                if starts_key && !nxt.newline_before() {
                    self.advance(LexGoal::RegExp)?;
                    is_async = true;
                    if self.eat_punct(LexGoal::RegExp, Punct::Star)? {
                        is_generator = true;
                    }
                }
            } else if t0.is_ident_named("get") || t0.is_ident_named("set") {
                // `get`/`set` accessors have no LineTerminator restriction
                // before the keyword or the key (unlike `async`).
                let is_get = t0.is_ident_named("get");
                let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::Div)?;
                let starts_key = matches!(
                    nxt.kind,
                    TokenKind::Identifier(_)
                        | TokenKind::Keyword(_)
                        | TokenKind::StringLit { .. }
                        | TokenKind::Numeric { .. }
                        | TokenKind::PrivateIdentifier(_)
                        | TokenKind::Punctuator(Punct::LBracket)
                );
                if starts_key {
                    self.advance(LexGoal::RegExp)?;
                    accessor = Some(if is_get {
                        MethodKind::Get
                    } else {
                        MethodKind::Set
                    });
                }
            }

            // Key.
            let tkey = self.peek(LexGoal::RegExp)?;
            let key = match &tkey.kind {
                TokenKind::PrivateIdentifier(name) => {
                    let name = name.to_string();
                    self.advance(LexGoal::RegExp)?;
                    if name == "constructor" {
                        self.strict = saved_strict;
                        return Err(self.error(
                            SyntaxErrorKind::UnexpectedToken,
                            tkey.span,
                            "`#constructor` is a reserved private name",
                        ));
                    }
                    if private_names.iter().any(|(n, _)| *n == name) {
                        self.strict = saved_strict;
                        return Err(self.error(
                            SyntaxErrorKind::Misplaced,
                            tkey.span,
                            format!("duplicate private name #{}", name),
                        ));
                    }
                    private_names.push((name.clone(), tkey.span));
                    PropKey::Private {
                        name,
                        span: tkey.span,
                    }
                }
                _ => self.parse_property_key()?,
            };

            if self.at_punct(LexGoal::Div, Punct::LParen)? {
                // Method.
                let is_ctor =
                    matches!(&key, PropKey::Ident(id) if id.name == "constructor") && !is_static;
                let kind = match accessor {
                    Some(MethodKind::Get) => MethodKind::Get,
                    Some(MethodKind::Set) => MethodKind::Set,
                    None if is_ctor => MethodKind::Constructor,
                    _ => MethodKind::Method,
                };
                if is_ctor {
                    if is_async || is_generator {
                        self.strict = saved_strict;
                        return Err(self.error(
                            SyntaxErrorKind::UnexpectedToken,
                            tkey.span,
                            "constructor cannot be async or a generator",
                        ));
                    }
                    if ctor_span.is_some() {
                        self.strict = saved_strict;
                        return Err(self.error(
                            SyntaxErrorKind::Misplaced,
                            tkey.span,
                            "duplicate constructor",
                        ));
                    }
                    ctor_span = Some(tkey.span);
                }
                if matches!(key, PropKey::Private { .. }) && accessor.is_some() {
                    self.strict = saved_strict;
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        tkey.span,
                        "private names cannot have getters/setters",
                    ));
                }
                let params = self.parse_params()?;
                if kind == MethodKind::Get && !params.is_empty() {
                    self.strict = saved_strict;
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        tkey.span,
                        "getter must not have parameters",
                    ));
                }
                if kind == MethodKind::Set && params.len() != 1 {
                    self.strict = saved_strict;
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        tkey.span,
                        "setter must have exactly one parameter",
                    ));
                }
                let saved_gen = self.in_generator;
                let saved_async = self.in_async;
                self.in_generator = is_generator || self.in_generator;
                self.in_async = is_async || self.in_async;
                let (body, bspan) = self.parse_function_body()?;
                self.in_generator = saved_gen;
                self.in_async = saved_async;
                members.push(ClassMember::Method(MethodDef {
                    key,
                    kind,
                    is_static,
                    is_async,
                    is_generator,
                    params,
                    body,
                    span: tkey.span.merge(bspan),
                }));
            } else {
                // Field.
                if accessor.is_some() || is_async || is_generator {
                    self.strict = saved_strict;
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        tkey.span,
                        "field cannot have modifiers",
                    ));
                }
                if matches!(&key, PropKey::Ident(id) if id.name == "constructor") && !is_static {
                    self.strict = saved_strict;
                    return Err(self.error(
                        SyntaxErrorKind::UnexpectedToken,
                        tkey.span,
                        "class field cannot be named `constructor`",
                    ));
                }
                let value = if self.eat_punct(LexGoal::Div, Punct::Eq)? {
                    Some(self.parse_assignment()?)
                } else {
                    None
                };
                self.expect_semi()?;
                members.push(ClassMember::Field {
                    key,
                    is_static,
                    value,
                    span: Span::new(tkey.span.start, self.prev_end()),
                });
            }
        }
        self.strict = saved_strict;
        Ok(Class {
            name,
            super_class,
            members,
            span: Span::new(start.start, self.prev_end()),
        })
    }

    // ---- modules ----------------------------------------------------

    fn parse_module_item(&mut self) -> Result<Stmt, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::Keyword(Keyword::Import) => {
                let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::RegExp)?;
                if matches!(nxt.kind, TokenKind::Punctuator(Punct::LParen | Punct::Dot)) {
                    self.parse_expression_statement()
                } else {
                    self.parse_import()
                }
            }
            TokenKind::Keyword(Keyword::Export) => self.parse_export(),
            _ => self.parse_statement(),
        }
    }

    fn parse_import(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Import)?.span;
        if !self.in_module {
            return Err(self.error(
                SyntaxErrorKind::Misplaced,
                start,
                "`import` declarations are only allowed in modules",
            ));
        }
        let mut specifiers = Vec::new();
        let t = self.peek(LexGoal::RegExp)?;
        let source;
        match &t.kind {
            TokenKind::StringLit { cooked, .. } => {
                source = cooked.clone();
                self.advance(LexGoal::RegExp)?;
            }
            _ => {
                // Default binding first.
                if t.is_identifier() {
                    let local = self.expect_ident(LexGoal::RegExp)?;
                    let span = local.span;
                    specifiers.push(ImportSpecifier::Default { local, span });
                    if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                        return self.finish_import(specifiers, start);
                    }
                }
                let t2 = self.peek(LexGoal::RegExp)?;
                match &t2.kind {
                    TokenKind::Punctuator(Punct::Star) => {
                        self.advance(LexGoal::RegExp)?;
                        self.expect_contextual("as")?;
                        let local = self.expect_ident(LexGoal::RegExp)?;
                        let span = t2.span.merge(local.span);
                        specifiers.push(ImportSpecifier::Namespace { local, span });
                    }
                    TokenKind::Punctuator(Punct::LBrace) => {
                        self.advance(LexGoal::RegExp)?;
                        loop {
                            if self.eat_punct(LexGoal::Div, Punct::RBrace)? {
                                break;
                            }
                            let imported = self.parse_module_name()?;
                            let local = if self.eat_ident(LexGoal::Div, "as")? {
                                self.expect_ident(LexGoal::RegExp)?
                            } else {
                                match &imported {
                                    ModuleName::Ident(id) => {
                                        self.check_binding_name(&id.name, id.span)?;
                                        id.clone()
                                    }
                                    ModuleName::Str { span, .. } => {
                                        return Err(self.error(
                                            SyntaxErrorKind::UnexpectedToken,
                                            *span,
                                            "string import name requires `as` binding",
                                        ))
                                    }
                                }
                            };
                            let span = local.span;
                            specifiers.push(ImportSpecifier::Named {
                                imported,
                                local,
                                span,
                            });
                            if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                                self.expect_punct(LexGoal::Div, Punct::RBrace)?;
                                break;
                            }
                        }
                    }
                    _ => {
                        return Err(self.error(
                            SyntaxErrorKind::UnexpectedToken,
                            t2.span,
                            "expected `*` or `{` in import declaration",
                        ))
                    }
                }
                return self.finish_import(specifiers, start);
            }
        }
        self.expect_semi()?;
        Ok(Stmt::Import(ImportDecl {
            specifiers,
            source,
            span: Span::new(start.start, self.prev_end()),
        }))
    }

    /// `from "source"` tail of an import with specifiers.
    fn finish_import(
        &mut self,
        specifiers: Vec<ImportSpecifier>,
        start: Span,
    ) -> Result<Stmt, SyntaxError> {
        if !self.eat_ident(LexGoal::Div, "from")? {
            let t = self.peek(LexGoal::Div)?;
            return Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                "expected `from` in import declaration",
            ));
        }
        let t = self.peek(LexGoal::RegExp)?;
        let source = match &t.kind {
            TokenKind::StringLit { cooked, .. } => {
                let s = cooked.clone();
                self.advance(LexGoal::RegExp)?;
                s
            }
            _ => {
                return Err(self.error(
                    SyntaxErrorKind::UnexpectedToken,
                    t.span,
                    "expected a module source string",
                ))
            }
        };
        self.expect_semi()?;
        Ok(Stmt::Import(ImportDecl {
            specifiers,
            source,
            span: Span::new(start.start, self.prev_end()),
        }))
    }

    fn parse_export(&mut self) -> Result<Stmt, SyntaxError> {
        let start = self.expect_kw_token(Keyword::Export)?.span;
        if !self.in_module {
            return Err(self.error(
                SyntaxErrorKind::Misplaced,
                start,
                "`export` declarations are only allowed in modules",
            ));
        }
        let t = self.peek(LexGoal::RegExp)?;
        // `export default ...`
        if matches!(t.kind, TokenKind::Keyword(Keyword::Default)) {
            self.advance(LexGoal::RegExp)?;
            let t2 = self.peek(LexGoal::RegExp)?;
            let decl = match &t2.kind {
                TokenKind::Keyword(Keyword::Function) => {
                    ExportDefaultDecl::Function(self.parse_function(false, false)?)
                }
                TokenKind::Keyword(Keyword::Class) => {
                    ExportDefaultDecl::Class(self.parse_class(false)?)
                }
                TokenKind::Identifier(name) if name == "async" => {
                    let nxt = self.lookahead2(LexGoal::RegExp, LexGoal::RegExp)?;
                    if matches!(nxt.kind, TokenKind::Keyword(Keyword::Function))
                        && !nxt.newline_before()
                    {
                        self.advance(LexGoal::RegExp)?;
                        ExportDefaultDecl::Function(self.parse_function(true, false)?)
                    } else {
                        let e = self.parse_assignment()?;
                        self.expect_semi()?;
                        ExportDefaultDecl::Expr(e)
                    }
                }
                _ => {
                    let e = self.parse_assignment()?;
                    self.expect_semi()?;
                    ExportDefaultDecl::Expr(e)
                }
            };
            return Ok(Stmt::Export(ExportDecl::Default {
                decl,
                span: Span::new(start.start, self.prev_end()),
            }));
        }
        // `export * [as ns] from "m"`
        if matches!(t.kind, TokenKind::Punctuator(Punct::Star)) {
            self.advance(LexGoal::RegExp)?;
            let namespace = if self.eat_ident(LexGoal::Div, "as")? {
                Some(self.expect_ident(LexGoal::RegExp)?)
            } else {
                None
            };
            self.expect_ident(LexGoal::Div)?; // `from`
            let source = self.expect_string_source()?;
            self.expect_semi()?;
            return Ok(Stmt::Export(ExportDecl::All {
                namespace,
                source,
                span: Span::new(start.start, self.prev_end()),
            }));
        }
        // `export { a as b } [from "m"]`
        if matches!(t.kind, TokenKind::Punctuator(Punct::LBrace)) {
            self.advance(LexGoal::RegExp)?;
            let mut specifiers = Vec::new();
            loop {
                if self.eat_punct(LexGoal::Div, Punct::RBrace)? {
                    break;
                }
                let local = self.parse_module_name()?;
                let exported = if self.eat_ident(LexGoal::Div, "as")? {
                    self.parse_module_name()?
                } else {
                    local.clone()
                };
                let span = local_span(&local).merge(local_span(&exported));
                specifiers.push(ExportSpecifier {
                    local,
                    exported,
                    span,
                });
                if !self.eat_punct(LexGoal::Div, Punct::Comma)? {
                    self.expect_punct(LexGoal::Div, Punct::RBrace)?;
                    break;
                }
            }
            let source = if self.at_ident(LexGoal::Div, "from")? {
                self.advance(LexGoal::Div)?;
                Some(self.expect_string_source()?)
            } else {
                None
            };
            self.expect_semi()?;
            return Ok(Stmt::Export(ExportDecl::Named {
                specifiers,
                source,
                span: Span::new(start.start, self.prev_end()),
            }));
        }
        // `export <declaration>`
        let decl = match &t.kind {
            TokenKind::Keyword(Keyword::Var | Keyword::Const) => self.parse_statement()?,
            TokenKind::Keyword(Keyword::Function | Keyword::Class) => self.parse_statement()?,
            TokenKind::Identifier(name) if name == "let" || name == "async" => {
                self.parse_statement()?
            }
            _ => {
                return Err(self.error(
                    SyntaxErrorKind::UnexpectedToken,
                    t.span,
                    "unexpected token in export declaration",
                ))
            }
        };
        let span = stmt_span(&decl);
        Ok(Stmt::Export(ExportDecl::Decl {
            decl: Box::new(decl),
            span: start.merge(span),
        }))
    }

    /// Module specifier name: identifier, keyword, or string.
    fn parse_module_name(&mut self) -> Result<ModuleName, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::Identifier(name) => {
                let id = Ident {
                    name: name.to_string(),
                    span: t.span,
                };
                self.advance(LexGoal::RegExp)?;
                Ok(ModuleName::Ident(id))
            }
            TokenKind::Keyword(k) => {
                let id = Ident {
                    name: k.as_str().to_string(),
                    span: t.span,
                };
                self.advance(LexGoal::RegExp)?;
                Ok(ModuleName::Ident(id))
            }
            TokenKind::StringLit { cooked, .. } => {
                let cooked = cooked.clone();
                self.advance(LexGoal::RegExp)?;
                Ok(ModuleName::Str {
                    cooked,
                    span: t.span,
                })
            }
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                "expected a module export/import name",
            )),
        }
    }

    fn expect_contextual(&mut self, name: &str) -> Result<(), SyntaxError> {
        if self.eat_ident(LexGoal::Div, name)? {
            Ok(())
        } else {
            let t = self.peek(LexGoal::Div)?;
            Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                format!("expected `{}`", name),
            ))
        }
    }

    fn expect_string_source(&mut self) -> Result<String, SyntaxError> {
        let t = self.peek(LexGoal::RegExp)?;
        match &t.kind {
            TokenKind::StringLit { cooked, .. } => {
                let s = cooked.clone();
                self.advance(LexGoal::RegExp)?;
                Ok(s)
            }
            _ => Err(self.error(
                SyntaxErrorKind::UnexpectedToken,
                t.span,
                "expected a module source string",
            )),
        }
    }

    /// Byte offset just past the last consumed token (for span ends).
    fn prev_end(&self) -> u32 {
        self.last_end
    }
}

/// Span of a statement (first token through last token).
fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Expr { span, .. }
        | Stmt::Block { span, .. }
        | Stmt::Empty { span }
        | Stmt::VarDecl { span, .. }
        | Stmt::If { span, .. }
        | Stmt::For { span, .. }
        | Stmt::ForIn { span, .. }
        | Stmt::ForOf { span, .. }
        | Stmt::While { span, .. }
        | Stmt::DoWhile { span, .. }
        | Stmt::Switch { span, .. }
        | Stmt::Try { span, .. }
        | Stmt::Throw { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Break { span, .. }
        | Stmt::Continue { span, .. }
        | Stmt::Labeled { span, .. }
        | Stmt::With { span, .. }
        | Stmt::Debugger { span } => *span,
        Stmt::FunctionDecl(f) => f.span,
        Stmt::ClassDecl(c) => c.span,
        Stmt::Import(d) => d.span,
        Stmt::Export(d) => export_span(d),
    }
}

fn export_span(d: &ExportDecl) -> Span {
    match d {
        ExportDecl::Named { span, .. }
        | ExportDecl::All { span, .. }
        | ExportDecl::Default { span, .. }
        | ExportDecl::Decl { span, .. } => *span,
    }
}

fn pat_span(p: &Pattern) -> Span {
    match p {
        Pattern::Ident(id) => id.span,
        Pattern::Array { span, .. }
        | Pattern::Object { span, .. }
        | Pattern::Assign { span, .. }
        | Pattern::Rest { span, .. }
        | Pattern::Member { span, .. } => *span,
    }
}

fn last_expr_span(e: &Expr) -> Span {
    match e {
        Expr::Ident(id) => id.span,
        Expr::Num { span, .. }
        | Expr::Str { span, .. }
        | Expr::Bool { span, .. }
        | Expr::Null { span }
        | Expr::This { span }
        | Expr::Super { span }
        | Expr::NewTarget { span }
        | Expr::ImportMeta { span }
        | Expr::ImportCall { span, .. }
        | Expr::Regex { span, .. }
        | Expr::Paren { span, .. }
        | Expr::Unary { span, .. }
        | Expr::Update { span, .. }
        | Expr::Binary { span, .. }
        | Expr::Logical { span, .. }
        | Expr::Assign { span, .. }
        | Expr::Cond { span, .. }
        | Expr::Sequence { span, .. }
        | Expr::Call { span, .. }
        | Expr::New { span, .. }
        | Expr::Member { span, .. }
        | Expr::TaggedTemplate { span, .. }
        | Expr::Yield { span, .. }
        | Expr::Await { span, .. } => *span,
        Expr::Template(t) => t.span,
        Expr::Array(a) => a.span,
        Expr::Object(o) => o.span,
        Expr::Function(f) => f.span,
        Expr::Arrow(a) => a.span,
        Expr::Class(c) => c.span,
        Expr::Spread(s) => s.span,
    }
}

/// Core cover-grammar conversion. Records the spans of converted pattern
/// nodes in `forgiven` so the parser can drop pending cover errors inside
/// them. `paren_ok` distinguishes assignment targets (parens transparent)
/// from arrow parameters (nested parens rejected).
fn expr_to_pattern_inner(
    e: Expr,
    allow_member: bool,
    paren_ok: bool,
    forgiven: &mut Vec<Span>,
) -> Result<Pattern, SyntaxError> {
    let bad = |span: Span, msg: &str| {
        SyntaxError::new(
            SyntaxErrorKind::InvalidAssignmentTarget,
            span,
            msg.to_string(),
        )
    };
    match e {
        Expr::Ident(id) => {
            forgiven.push(id.span);
            Ok(Pattern::Ident(id))
        }
        Expr::Paren { inner, span } => {
            if !paren_ok {
                return Err(bad(
                    span,
                    "nested parentheses are not valid in an arrow parameter list",
                ));
            }
            expr_to_pattern_inner(*inner, allow_member, paren_ok, forgiven)
        }
        Expr::Array(a) => {
            let span = a.span;
            let n = a.elements.len();
            let mut elements = Vec::new();
            for (i, el) in a.elements.into_iter().enumerate() {
                match el {
                    None => elements.push(None),
                    Some(Expr::Spread(s)) => {
                        let rest_span = s.span;
                        let target =
                            expr_to_pattern_inner(s.argument, allow_member, paren_ok, forgiven)?;
                        if i + 1 != n {
                            return Err(bad(rest_span, "rest element must be last"));
                        }
                        elements.push(Some(Pattern::Rest {
                            target: Box::new(target),
                            span: rest_span,
                        }));
                    }
                    Some(other) => {
                        elements.push(Some(expr_to_pattern_inner(
                            other,
                            allow_member,
                            paren_ok,
                            forgiven,
                        )?));
                    }
                }
            }
            forgiven.push(span);
            Ok(Pattern::Array { elements, span })
        }
        Expr::Object(o) => {
            let span = o.span;
            let mut props = Vec::new();
            let mut rest = None;
            let n = o.props.len();
            for (i, prop) in o.props.into_iter().enumerate() {
                match prop {
                    ObjectProp::Prop {
                        key,
                        value,
                        span: psp,
                    } => {
                        let v = expr_to_pattern_inner(value, allow_member, paren_ok, forgiven)?;
                        props.push(ObjectPatProp::Prop {
                            key,
                            value: v,
                            span: psp,
                        });
                    }
                    ObjectProp::Shorthand { name, span: psp } => {
                        let sp = name.span;
                        forgiven.push(sp);
                        props.push(ObjectPatProp::Prop {
                            key: PropKey::Ident(name.clone()),
                            value: Pattern::Ident(name),
                            span: psp,
                        });
                    }
                    ObjectProp::ShorthandDefault {
                        name,
                        value,
                        span: psp,
                    } => {
                        if contains_shorthand_default(&value) {
                            return Err(bad(
                                last_expr_span(&value),
                                "invalid shorthand property initializer in nested literal",
                            ));
                        }
                        let sp = name.span;
                        forgiven.push(sp);
                        let target = Pattern::Ident(name.clone());
                        props.push(ObjectPatProp::Prop {
                            key: PropKey::Ident(name),
                            value: Pattern::Assign {
                                target: Box::new(target),
                                value,
                                span: psp,
                            },
                            span: psp,
                        });
                    }
                    ObjectProp::Method { method } => {
                        return Err(bad(
                            method.span,
                            "methods/getters/setters are not valid destructuring patterns",
                        ));
                    }
                    ObjectProp::Spread { spread } => {
                        let rest_span = spread.span;
                        let target = expr_to_pattern_inner(
                            spread.argument,
                            allow_member,
                            paren_ok,
                            forgiven,
                        )?;
                        if i + 1 != n {
                            return Err(bad(rest_span, "rest element must be last"));
                        }
                        rest = Some(Box::new(target));
                    }
                }
            }
            forgiven.push(span);
            Ok(Pattern::Object { props, rest, span })
        }
        Expr::Assign {
            op,
            target,
            value,
            span,
        } => {
            if op != AssignOp::Assign {
                return Err(bad(
                    span,
                    "invalid destructuring target (compound assignment)",
                ));
            }
            if contains_shorthand_default(&value) {
                return Err(bad(
                    last_expr_span(&value),
                    "invalid shorthand property initializer in nested literal",
                ));
            }
            // The target was already pattern-resolved at parse time.
            Ok(Pattern::Assign {
                target,
                value: *value,
                span,
            })
        }
        Expr::Member {
            object,
            property,
            optional,
            span,
        } => {
            if !allow_member {
                return Err(bad(
                    span,
                    "member expressions are not valid in binding patterns",
                ));
            }
            if optional {
                return Err(bad(span, "optional chain cannot be an assignment target"));
            }
            forgiven.push(span);
            Ok(Pattern::Member {
                object: *object,
                property,
                optional,
                span,
            })
        }
        other => Err(bad(last_expr_span(&other), "invalid assignment target")),
    }
}

/// True when `e` contains an object literal with a shorthand-with-default
/// property (`{ a = 1 }`) in value position. Known imprecision: arrow
/// bodies in blocks and function/class bodies are not scanned (documented
/// in the module docs).
fn contains_shorthand_default(e: &Expr) -> bool {
    match e {
        Expr::Object(o) => {
            for p in &o.props {
                match p {
                    ObjectProp::ShorthandDefault { .. } => return true,
                    ObjectProp::Prop { value, .. } => {
                        if contains_shorthand_default(value) {
                            return true;
                        }
                    }
                    ObjectProp::Spread { spread }
                        if contains_shorthand_default(&spread.argument) =>
                    {
                        return true;
                    }
                    _ => {}
                }
            }
            false
        }
        Expr::Array(a) => a
            .elements
            .iter()
            .any(|e| e.as_ref().map(contains_shorthand_default).unwrap_or(false)),
        Expr::Template(t) => t.substitutions.iter().any(contains_shorthand_default),
        Expr::Paren { inner, .. } => contains_shorthand_default(inner),
        Expr::Spread(s) => contains_shorthand_default(&s.argument),
        Expr::Unary { argument, .. }
        | Expr::Update { argument, .. }
        | Expr::Await { argument, .. } => contains_shorthand_default(argument),
        Expr::Yield { argument, .. } => argument
            .as_ref()
            .map(|a| contains_shorthand_default(a))
            .unwrap_or(false),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            contains_shorthand_default(left) || contains_shorthand_default(right)
        }
        Expr::Assign { value, .. } => contains_shorthand_default(value),
        Expr::Cond {
            test,
            consequent,
            alternate,
            ..
        } => {
            contains_shorthand_default(test)
                || contains_shorthand_default(consequent)
                || contains_shorthand_default(alternate)
        }
        Expr::Sequence { exprs, .. } => exprs.iter().any(contains_shorthand_default),
        Expr::Call { callee, args, .. } | Expr::New { callee, args, .. } => {
            contains_shorthand_default(callee) || args.iter().any(contains_shorthand_default)
        }
        Expr::Member {
            object,
            property: PropKey::Computed { expr, .. },
            ..
        } => contains_shorthand_default(object) || contains_shorthand_default(expr),
        Expr::Member { object, .. } => contains_shorthand_default(object),
        Expr::TaggedTemplate { tag, template, .. } => {
            contains_shorthand_default(tag)
                || template
                    .substitutions
                    .iter()
                    .any(contains_shorthand_default)
        }
        Expr::Arrow(a) => match &a.body {
            ArrowBody::Expr(e) => contains_shorthand_default(e),
            ArrowBody::Block(_) => false, // documented imprecision
        },
        Expr::ImportCall { source, .. } => contains_shorthand_default(source),
        Expr::Function(_)
        | Expr::Class(_)
        | Expr::Ident(_)
        | Expr::Num { .. }
        | Expr::Str { .. }
        | Expr::Bool { .. }
        | Expr::Null { .. }
        | Expr::This { .. }
        | Expr::Super { .. }
        | Expr::NewTarget { .. }
        | Expr::ImportMeta { .. }
        | Expr::Regex { .. } => false,
    }
}

/// Update operators need a simple assignment target.
fn check_update_target(e: &Expr) -> Result<(), &'static str> {
    match e {
        Expr::Ident(_) => Ok(()),
        Expr::Member { optional: true, .. } => Err("optional chain cannot be an assignment target"),
        Expr::Member { .. } => Ok(()),
        _ => Err("invalid target for ++/--"),
    }
}

/// Binary/logical operator precedence table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOp {
    Bin(BinaryOp),
    Log(LogicalOp),
}

/// Operator, precedence, right-associative (only `**`).
fn bin_op_of(t: &Token<'_>, no_in: bool) -> Option<(BinOp, u8, bool)> {
    Some(match &t.kind {
        TokenKind::Punctuator(p) => match p {
            Punct::QuestionQuestion => (BinOp::Log(LogicalOp::Coalesce), 3, false),
            Punct::PipePipe => (BinOp::Log(LogicalOp::Or), 3, false),
            Punct::AmpAmp => (BinOp::Log(LogicalOp::And), 4, false),
            Punct::Pipe => (BinOp::Bin(BinaryOp::BitOr), 5, false),
            Punct::Caret => (BinOp::Bin(BinaryOp::BitXor), 6, false),
            Punct::Amp => (BinOp::Bin(BinaryOp::BitAnd), 7, false),
            Punct::EqEq => (BinOp::Bin(BinaryOp::Eq), 8, false),
            Punct::NotEq => (BinOp::Bin(BinaryOp::NotEq), 8, false),
            Punct::EqEqEq => (BinOp::Bin(BinaryOp::StrictEq), 8, false),
            Punct::NotEqEq => (BinOp::Bin(BinaryOp::StrictNotEq), 8, false),
            Punct::Lt => (BinOp::Bin(BinaryOp::Lt), 9, false),
            Punct::Gt => (BinOp::Bin(BinaryOp::Gt), 9, false),
            Punct::Le => (BinOp::Bin(BinaryOp::Le), 9, false),
            Punct::Ge => (BinOp::Bin(BinaryOp::Ge), 9, false),
            Punct::Shl => (BinOp::Bin(BinaryOp::Shl), 10, false),
            Punct::Shr => (BinOp::Bin(BinaryOp::Shr), 10, false),
            Punct::Ushr => (BinOp::Bin(BinaryOp::Ushr), 10, false),
            Punct::Plus => (BinOp::Bin(BinaryOp::Add), 11, false),
            Punct::Minus => (BinOp::Bin(BinaryOp::Sub), 11, false),
            Punct::Star => (BinOp::Bin(BinaryOp::Mul), 12, false),
            Punct::Slash => (BinOp::Bin(BinaryOp::Div), 12, false),
            Punct::Percent => (BinOp::Bin(BinaryOp::Mod), 12, false),
            Punct::StarStar => (BinOp::Bin(BinaryOp::Pow), 13, true),
            _ => return None,
        },
        TokenKind::Keyword(Keyword::In) => {
            if no_in {
                return None;
            }
            (BinOp::Bin(BinaryOp::In), 9, false)
        }
        TokenKind::Keyword(Keyword::Instanceof) => (BinOp::Bin(BinaryOp::Instanceof), 9, false),
        _ => return None,
    })
}

/// `??` may not mix with `||`/`&&` without parentheses.
fn check_nullish_mix(op: BinOp, left: &Expr, right: &Expr, span: Span) -> Result<(), SyntaxError> {
    let op_coalesce = matches!(op, BinOp::Log(LogicalOp::Coalesce));
    for side in [left, right] {
        if let Expr::Logical { op: o2, .. } = side {
            if (*o2 == LogicalOp::Coalesce) != op_coalesce {
                return Err(SyntaxError::new(
                    SyntaxErrorKind::MixingNullishLogical,
                    span,
                    "?? cannot be mixed with || or && without parentheses",
                ));
            }
        }
    }
    Ok(())
}

/// One entry of a parenthesized cover list: `(...a)` keeps its spread shape
/// until the parser knows whether this is grouping, call args, or params.
enum CoverItem {
    Expr(Expr),
    Spread(Expr, Span),
}

/// Cover items → call arguments (spread stays spread).
fn cover_items_to_args(items: Vec<CoverItem>) -> Result<Vec<Expr>, SyntaxError> {
    Ok(items
        .into_iter()
        .map(|item| match item {
            CoverItem::Expr(e) => e,
            CoverItem::Spread(arg, span) => Expr::Spread(Box::new(Spread {
                argument: arg,
                span,
            })),
        })
        .collect())
}

fn key_span(k: &PropKey) -> Span {
    match k {
        PropKey::Ident(id) => id.span,
        PropKey::Str { span, .. }
        | PropKey::Num { span, .. }
        | PropKey::Computed { span, .. }
        | PropKey::Private { span, .. } => *span,
    }
}

fn local_span(n: &ModuleName) -> Span {
    match n {
        ModuleName::Ident(id) => id.span,
        ModuleName::Str { span, .. } => *span,
    }
}
