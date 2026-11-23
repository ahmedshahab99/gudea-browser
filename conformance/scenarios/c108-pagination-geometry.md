# c108 — Pagination geometry

Scenario kind: pagination-geometry

A pagination geometry oracle needs real fragmentation: page boxes, forced
`break-before`/`break-after` cuts and page-local positions of box fragments.
`gudea_layout::paginate` has just landed, but its observable geometry digest
has not been reconciled with a stable expected value yet. It is not simulated
here.

## Page-break fragment placement

### Forced and avoid breaks across a paged flow

Verification: pending gudea-layout/src/pagination.rs is newly landed; a machine-checked page-band/geometry oracle is not yet reconciled, so no expected value is asserted.

Status: pending — not counted as verified
