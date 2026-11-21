# ADR 0003: Subset strategy — implement documented subsets first, expand with tests, never fake

- **Status:** Accepted
- **Date:** 2026
- **Deciders:** GUDEA Browser engineering team

## Context

Web standards (WHATWG HTML, CSS, ECMAScript) are enormous; full conformance is
a multi-year program even for large teams
([feasibility-report](../feasibility-report.md)). Two failure modes threaten a
young engine: (a) claiming more than is implemented — fake coverage that
collapses on real pages; (b) attempting the hardest algorithms first (e.g. the
HTML adoption agency algorithm) and stalling. The project's credibility rests
on documentation that matches the code exactly.

## Decision

1. **Implement a clearly documented subset of each standard first.** Every
   module documents which states/algorithms/rules it covers and which it does
   not; the boundary is explicit in module docs and in
   [status.md](../status.md).
2. **Expand toward full conformance incrementally, each expansion with tests**
   before the next (tokenizer tests, tree-construction cases, CSS round-trips,
   later WPT/spec suites per [roadmap](../roadmap.md) Phase 10).
3. **Never fake functionality.** Unimplemented paths either return honest
   errors (`DomError`, `ParseError`, `TokenizeError`) or are documented as
   unsupported. No placeholder masquerades as working code; no test asserts
   behavior the code does not have.
4. **Status labels are mandatory** in docs (*Implemented and tested*,
   *Implemented but not fully tested*, *Partially implemented*, *Planned*,
   *Blocked*).
5. **Measured claims only.** Where a benchmark or compatibility number would
   go and none exists, docs say "not yet measured".

Concrete application in this milestone: `gudea-html` covers tags, attributes,
comments, doctypes, character references, raw text, implied `html`/`head`/
`body`, void elements, implied end tags, and error recovery — and explicitly
does **not** include the adoption agency algorithm, SVG/MathML foreign
content, foster parenting, `frameset`, `template`, fragment parsing, or
incremental parsing.

## Consequences

- The engine can be honest in README/docs at every commit; review checks
  docs-vs-code instead of trusting marketing.
- Some real pages will not parse correctly until subsets grow — accepted and
  reported honestly, rather than papered over.
- Hardest algorithms are sequenced deliberately (deferred, then implemented
  with dedicated test batteries), reducing stall risk.
- Test corpora become the currency of progress: a subset expansion is only
  "done" when its tests pass ([feasibility-report §4](../feasibility-report.md)).

## Alternatives considered

- **"Implement the whole spec or nothing":** stalls before anything works;
  rejected.
- **Silent best-effort parsing without documented boundaries:** users cannot
  tell what works; produces fake-coverage culture; rejected.

## Related

[status.md](../status.md), [feasibility-report](../feasibility-report.md),
[roadmap.md](../roadmap.md), [ADR 0004](0004-std-only-first-party.md).
