# c109 — SVG / MathML tree shape

Scenario kind: foreign-tree

A foreign-content tree oracle needs namespace-aware insertion: SVG/MathML
integration points, integration-breakout rules, tag-name adjustment and the
foreign insertion mode. The APIs landed in `gudea-html` / `gudea-dom`, but the
observable namespace/adjusment digest was not reconciled against a stable
expected value before the verification window closed. It is not simulated.

## Foreign-content insertion modes

### SVG integration point and breakout

Verification: pending gudea-html foreign content and `Document::namespace` are newly landed; a machine-checked `depth:tag:namespace` oracle is not yet reconciled, so no expected value is asserted.

Status: pending — not counted as verified

## MathML text integration points

### MathML `<mi>` / `<mo>` character tokens

Verification: pending the MathML namespace/tag-adjustment oracle needs the same reconciliation; no expected value is asserted.

Status: pending — not counted as verified
