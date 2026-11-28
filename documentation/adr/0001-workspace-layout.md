# ADR 0001: Workspace layout — crate boundaries and dependency direction

- **Status:** Accepted
- **Date:** 2026
- **Deciders:** GUDEA Browser engineering team

## Context

GUDEA is a from-scratch browser engine ([README](../../README.md)). A browser
is a federation of subsystems (HTML, DOM, CSS, layout, rendering, JS,
networking, security, UI) whose interactions must stay comprehensible over a
multi-year effort ([feasibility-report](../feasibility-report.md)). Without
explicit boundaries, engine code grows a tangle of bidirectional dependencies
that blocks independent testing and review. The current workspace has four
crates (`gudea-dom`, `gudea-html`, `gudea-css`, `gudea-browser`); roughly a
dozen more are planned ([roadmap](../roadmap.md)).

## Decision

1. **One Cargo workspace, one crate per subsystem**, with namespaced names
   (`gudea-*`) and shared workspace metadata (edition 2021,
   `rust-version = "1.88"`, MIT).
2. **A strict downward-only dependency direction** (elaborated in
   [architecture.md §1.3](../architecture.md)):
   - `gudea-dom` is the leaf: it depends on nothing but `std`.
   - `gudea-html` → `gudea-dom` only; the tokenizer is DOM-free and the tree
     builder writes into the DOM.
   - `gudea-css` is DOM-free; selector *matching* will live in the
     integration layer (`gudea-engine`), never in `gudea-dom`.
   - `gudea-javascript` will be DOM-free; DOM/Web API bindings live in
     `gudea-webapi`.
   - Application/UI crates sit at the top and are never dependencies of
     engine crates.
3. **Cross-subsystem coupling goes through data contracts** (tokens, display
   lists, computed styles) or the integration layer, not ad-hoc imports.
4. The CLI front end (`gudea-browser`) is a thin driver over engine crates;
   it owns no engine logic.

## Consequences

- Each crate builds and tests independently (e.g. `cargo test -p gudea-dom`);
  the DOM is testable without an HTML parser, the JS engine will be testable
  against test262 without a DOM.
- Cycle risk is eliminated by construction; violations are caught in review
  because the rules are written down here and in `architecture.md`.
- Some duplication is accepted (e.g. `gudea-html` has its own `Attribute`
  type distinct from the DOM's) to keep boundaries clean; the tree builder
  performs the conversion.
- New crates must be added to the workspace `members` list and to
  `architecture.md`'s crate map in the same change.

## Alternatives considered

- **One monolithic crate:** simpler imports, but no independent testing or
  review boundary per subsystem; rejected.
- **Feature flags within fewer crates:** boundaries become convention-only and
  erode; rejected.

## Related

[architecture.md](../architecture.md),
[ADR 0002](0002-arena-dom.md), [ADR 0004](0004-std-only-first-party.md).
