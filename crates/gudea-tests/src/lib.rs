//! Cross-crate integration tests for the GUDEA engine.
//!
//! The tests in `tests/` exercise `gudea-html` + `gudea-dom` together over
//! real fixture documents from `tests/fixtures/`. This crate intentionally
//! has no library surface: it exists to hold integration tests.

#![forbid(unsafe_code)]

// Integration tests live in tests/*.rs.
