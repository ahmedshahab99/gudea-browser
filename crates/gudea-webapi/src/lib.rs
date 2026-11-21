//! # gudea-webapi
//!
//! JavaScript ↔ DOM host bindings for the GUDEA browser. This crate makes a
//! [`gudea_javascript`] interpreter operate on a real [`gudea_dom::Document`]:
//! scripts can find elements, read and mutate text/attributes, write to a
//! captured console, schedule deterministic timers and register DOM event
//! listeners.
//!
//! Everything is built from the public host-binding surface of
//! `gudea-javascript` (`Interp::new_with_hosts` / `eval_with_host`) using
//! ordinary `Rc<RefCell<_>>`-backed native functions. The crate is std-only
//! and `#![forbid(unsafe_code)]`.
//!
//! ## What is implemented (and tested)
//!
//! - `document.getElementById`, `document.querySelector` (via
//!   [`gudea_css::parse_selectors`] + [`gudea_engine::matching`]), `document.body`,
//!   `document.title` (get/set).
//! - Element objects: `textContent` (get/set), `getAttribute`, `setAttribute`,
//!   `id`, `className`, `tagName`, `innerHTML` (get/set),
//!   `appendChild`/`removeChild`/`insertBefore`, `classList`
//!   (`add`/`remove`/`toggle`/`contains`), `addEventListener` and
//!   `removeEventListener`.
//! - `document.createElement(tag)`: creates a detached element (tag names are
//!   ASCII-lowercased, as in HTML documents).
//! - `innerHTML` parsing reuses `gudea_html::parse` on a wrapper document and
//!   deep-adopts the wrapper's children into the host document. This is a
//!   documented subset (see the non-goals below), not the HTML fragment
//!   parsing algorithm.
//! - `console.log` (and `info`/`warn`/`error` aliases) captured into a
//!   Rust-retrievable `Vec<String>`.
//! - Deterministic `setTimeout`/`clearTimeout`: callbacks fire **only** when
//!   [`Runtime::pump_timers`] is called with an explicit time value.
//! - `window` exposing the installed host globals; `dispatchEvent` bridging
//!   to [`gudea_dom::EventRegistry`] (capture/bubble ordering, `once`).
//! - Deterministic synchronous network bindings: `fetchText(url)`,
//!   `fetchStatus(url)` over [`gudea_network::fetch::FetchSession`], plus
//!   first-party `encodeURIComponent`/`decodeURIComponent`.
//! - `localStorage` / `sessionStorage` bound to
//!   [`gudea_storage::webstorage::WebStorage`], scoped to the Runtime's
//!   document URL origin; quota failures surface as JS `TypeError`s.
//!
//! ## Non-goals (honest limitations)
//!
//! - No Promise/async `fetch`, no response-header API, no `XMLHttpRequest`, no
//!   `fetchJson` (no first-party JSON parser), no cookies visible to scripts,
//!   no `IndexedDB`, no CSS cascade or layout. The only HTML parser invocation
//!   is the `innerHTML` setter's wrapper-document subset (below).
//! - `innerHTML` uses a **documented subset**: the source is wrapped in
//!   `<div data-gudea-fragment="1">…</div>` and parsed with
//!   `gudea_html::parse`; the wrapper's children are then deep-adopted into
//!   the host document. There is no HTML fragment parsing algorithm, no
//!   context-aware `<table>`/`<tr>` foster parenting, no `<template>` content
//!   handling and no inert-document script flag. Content containing an
//!   unescaped `</div>` closes the wrapper early.
//! - No full DOM binding coverage: no `style`, `NodeList`, `Event`
//!   constructor, `CustomEvent.detail`, `createTextNode`, `attributes`, or
//!   mutation observers. Events passed to listeners expose `type`, `target`,
//!   `currentTarget`, `bubbles` and `phase`; listener `capture`/`once`
//!   options are not exposed to JavaScript (`removeEventListener` matches on
//!   node, type and callback identity only).
//! - `window` mirrors the host globals installed at construction; top-level
//!   `var`/`function` declarations from a script are not retroactively added
//!   to it (the engine's globals live in an environment, not an object).
//! - DOM mutations performed *directly from inside a listener callback during
//!   dispatch* are supported because JS callbacks replay after the arena
//!   borrow is released; however a JS listener calling
//!   `stopPropagation`/`preventDefault` cannot influence the already-finished
//!   dispatch (documented simplification).
//! - Reference cycles between host objects and listener closures are not
//!   collected (the engine's GC milestone is Planned).

#![forbid(unsafe_code)]

mod runtime;

pub use runtime::{
    Runtime, StorageHandle, WebApiError, DEFAULT_DOCUMENT_URL, DEFAULT_STORAGE_QUOTA,
};
