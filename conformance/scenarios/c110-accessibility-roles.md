# c110 — Accessibility roles from DOM

Scenario kind: a11y-role

An accessibility-role oracle needs a real computed-accessibility-tree API that
maps DOM elements and ARIA attributes to roles, names and properties. No such
API exists in the engine crates yet.

## Computed role mapping

### Implicit roles from element and ARIA attributes

Verification: pending no accessibility module or role-computation API exists in any engine crate (documentation/status.md lists platform accessibility as Planned; gudea-platform is Planned). A map from `<button>`/`role=button` to an observable role value cannot be called.

Status: pending — not counted as verified

## Accessible name computation

### Name from contents, label and aria-label

Verification: pending gudea-dom exposes DOM mutation and serialization but no `accessible_name` / accessibility-tree computation; there is no real API to verify a name-from-contents or labelling rule.

Status: pending — not counted as verified
