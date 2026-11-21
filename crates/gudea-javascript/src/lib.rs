//! # gudea-javascript
//!
//! GUDEA's independent ECMAScript engine. No existing JavaScript engine
//! (V8, SpiderMonkey, JavaScriptCore, QuickJS, Boa, ...) is used, wrapped,
//! or copied from. std-only, zero `unsafe`.
//!
//! Implementation blueprints for this crate live in
//! `documentation/blueprints/` (b01-js-tokenizer, b02-js-parser, b03-js-ast,
//! b04-js-bytecode, b05-js-interpreter, ...).

pub mod ast;
pub mod error;
pub mod parser;
pub mod span;
pub mod token;
pub mod tokenizer;

pub use crate::ast::{to_debug_string, Program, ProgramKind};
pub use crate::error::{SyntaxError, SyntaxErrorKind};
pub use crate::parser::{parse_module, parse_script};
pub use crate::span::Span;
