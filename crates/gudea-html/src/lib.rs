//! # gudea-html
//!
//! The independent HTML engine of GUDEA: a tokenizer and a tree-building
//! parser that produce [`gudea_dom::Document`] trees.
//!
//! ## Pipeline
//!
//! ```text
//! source text -> Tokenizer -> Token stream -> tree_builder::parse -> Document
//!                                          \-> tree_builder::parse_fragment -> fragment children
//! ```
//!
//! [`parse_fragment`] parses a fragment as the children of a context element
//! ([`tree_builder::FragmentContext`]) with no implied `html`/`head`/`body`
//! wrappers; the returned document node is the detached fragment container.
//! Template contents are the one place `gudea-dom` uses a real
//! `DocumentFragment` node: a `<template>` element's children live in a
//! detached fragment owned by the element (`Document::template_contents`).
//!
//! ## Status
//!
//! The tokenizer and tree builder implement a clearly documented subset of
//! the WHATWG HTML standard. See `documentation/status.md` and the module
//! docs of [`tokenizer`] and [`tree_builder`] for exact coverage; unsupported
//! areas are documented, never faked.

#![forbid(unsafe_code)]

pub mod entities_data;
pub mod token;
pub mod tokenizer;
pub mod tree_builder;

pub use token::{Attribute, Token, TokenizeError};
pub use tokenizer::Tokenizer;
pub use tree_builder::{
    parse, parse_fragment, parse_traced, FragmentContext, FragmentParseResult, ParseError,
    ParseResult, ParseTrace,
};

/// Tokenizes an entire input string in one pass.
///
/// Convenience wrapper around [`Tokenizer`]: returns every token up to and
/// including `EndOfFile`, plus any tokenization errors that were recorded.
pub fn tokenize(source: &str) -> (Vec<Token>, Vec<TokenizeError>) {
    let mut tokenizer = Tokenizer::new(source);
    let mut tokens = Vec::new();
    loop {
        let token = tokenizer.next_token();
        let is_eof = matches!(token, Token::EndOfFile);
        tokens.push(token);
        if is_eof {
            break;
        }
    }
    (tokens, tokenizer.errors().to_vec())
}
