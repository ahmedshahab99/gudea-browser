# c110 — Accessibility roles from DOM

Scenario kind: a11y-role

The `a11y-role` mode parses the input with the real `gudea_html::parse` and
builds the tree with `gudea_a11y::build_tree` (DOM-only, no layout). The
digest reports one `<role>/<name>/<description>/<state-flags>` entry per AX
node in tree preorder, joined by `;`. Roles use the `AxRole` debug spelling
(`Heading(2)`, `Button`, …); state flags are the set letters `f` focusable,
`c` checked, `d` disabled, `e` expanded, `h` hidden, `r` required, `p`
pressed. Every input parses to `Document/Generic(html)/Generic(head)/
Generic(body)` before the target element(s).

Explicit `role` attributes override the tag-implicit role (first recognized
token wins); unknown role tokens fall back to the tag role. Names come from
`aria-label` first, then `alt` for images, then `title`, then — for
content-named roles — visible descendant text. Hidden subtrees
(`aria-hidden="true"`, `hidden`, `type="hidden"`, inline `display:none`) are
omitted entirely. `<label>` association is not implemented in `gudea-a11y`
(see `crates/gudea-a11y/src/lib.rs` non-goals), so form controls are named
via `aria-label`/`title` or left unnamed.

## Computed role mapping

### Implicit roles from element and ARIA attributes

Status: verified — real `gudea_a11y::build_tree` oracle

Result table:

```
button element has the button role :: a11y-role :: <button>Save</button> :: Document///;Generic///;Generic///;Generic///;Button/Save//f
anchor element has the link role :: a11y-role :: <a href='/x'>Home</a> :: Document///;Generic///;Generic///;Generic///;Link/Home//f
h2 element has heading role level 2 :: a11y-role :: <h2>Title</h2> :: Document///;Generic///;Generic///;Generic///;Heading(2)/Title//
explicit role heading uses aria-level :: a11y-role :: <div role='heading' aria-level='3'>Head</div> :: Document///;Generic///;Generic///;Generic///;Heading(3)/Head//
checked checkbox carries checked state :: a11y-role :: <input type='checkbox' checked aria-label='Agree'> :: Document///;Generic///;Generic///;Generic///;CheckBox/Agree//fc
pressed disabled button carries state flags :: a11y-role :: <button aria-pressed='true' disabled>Toggle</button> :: Document///;Generic///;Generic///;Generic///;Button/Toggle//dp
required text input is focusable and required :: a11y-role :: <input type='text' aria-label='Name' required> :: Document///;Generic///;Generic///;Generic///;TextBox/Name//fr
aria-hidden subtree is omitted :: a11y-role :: <div aria-hidden='true'><button>Hidden</button></div><button>Shown</button> :: Document///;Generic///;Generic///;Generic///;Button/Shown//f
```

## Accessible name computation

### Name from contents, label and aria-label

Status: verified — real `gudea_a11y::build_tree` oracle

Result table:

```
name from contents for a button :: a11y-role :: <button>Save</button> :: Document///;Generic///;Generic///;Generic///;Button/Save//f
aria-label overrides contents :: a11y-role :: <button aria-label='Close'>X</button> :: Document///;Generic///;Generic///;Generic///;Button/Close//f
empty aria-label falls back to contents :: a11y-role :: <button aria-label='' >Fallback</button> :: Document///;Generic///;Generic///;Generic///;Button/Fallback//f
paragraph name collapses descendant text :: a11y-role :: <p>Hello <b>world</b></p> :: Document///;Generic///;Generic///;Generic///;Paragraph/Hello world//;Generic///
img name comes from alt :: a11y-role :: <img alt='Cat' src='x.png'> :: Document///;Generic///;Generic///;Generic///;Image/Cat//
```
