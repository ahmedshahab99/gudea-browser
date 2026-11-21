# ADR 0005: MIT license

- **Status:** Accepted
- **Date:** 2026
- **Deciders:** GUDEA Browser engineering team

## Context

GUDEA needs a license that (a) maximizes adoption and contribution for a
from-scratch engine aiming at "Firefox-class user freedom"
([README](../../README.md)), (b) is compatible with the approved
infrastructure crates in [dependencies.md](../dependencies.md) §3 (which are
MIT/Apache-2.0/BSD-class), (c) is simple enough that contributors understand
it without a lawyer, and (d) allows shipping a commercial-quality product
without reciprocity surprises. The workspace metadata pins
`license = "MIT"` and the copyright line is "Copyright (c) 2026 GUDEA Browser
contributors".

## Decision

License the entire workspace under the **MIT License** (see
[LICENSE](../../LICENSE)). All first-party crates inherit
`license.workspace = "MIT"`. Contributions are accepted under MIT.

## Consequences

- Maximum permissiveness: anyone can use, modify, and ship GUDEA code,
  including in proprietary products — consistent with user freedom.
- Simple, universally understood text; low contribution friction.
- Compatible with every approved dependency category; no license conflicts
  with MIT/Apache-2.0/BSD/ISC infrastructure crates.
- **Trade-off:** MIT does not require publishing modifications; forks may
  close their changes. Accepted: the upstream project remains the reference,
  and copyleft was considered and rejected for adoption reasons (below).
- Dependency license checks (`cargo-deny` license policy) enforce the
  allow-list MIT/Apache-2.0/BSD/ISC.

## Alternatives considered

- **Apache-2.0:** adds an explicit patent grant (attractive for a large
  codebase) but is longer and slightly more friction for casual reuse;
  patent risk in a from-scratch engine is low today; not chosen. (A
  dual MIT/Apache-2.0 remains possible later for patent-grant purposes.)
- **Dual MIT/Apache-2.0:** common in the Rust ecosystem; adds choice and a
  patent grant without much cost; deferred — a single license keeps notices
  simple while the project is young; revisit if patent concerns rise.
- **MPL-2.0 (weak copyleft):** would require publishing modifications to
  MPL-covered files, protecting against closed forks; but adds file-level
  reciprocity complexity and deters some adopters; rejected in favor of
  adoption.
- **GPL/AGPL:** strong copyleft would deter embedding and commercial
  adoption contrary to the usability/adoption mission; rejected.

## Related

[LICENSE](../../LICENSE), [dependencies.md](../dependencies.md),
[ADR 0004](0004-std-only-first-party.md).
