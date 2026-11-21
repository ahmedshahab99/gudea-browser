# C33 — Tree: the full block-level close list for `p`

Conformance oracle for rule 5's complete block-level close list applied to an open
`p`. All forty start tags in that list — `address article aside blockquote center
details dialog dir div dl dt dd fieldset figcaption figure footer form h1 h2 h3 h4
h5 h6 header hgroup hr li listing main menu nav ol p plaintext pre section summary
table ul xmp` — must close an open `p`, and content after the block tag must land in
the new element (or, for void `hr`, at the parent level). Inputs contain no
whitespace, so no incidental text nodes appear. Every expected tree carries the
implied `html`/`head`/`body` skeleton (rule 2: body creation implies an empty head
first, so `<head></head>` appears in every serialization), and every serialization
is the fixed point of parse∘serialize under rules 1–9. The same list also closes an
open `dt` or `dd`; that variant is covered by c28.

Conventions: token streams list one token per line (`Doctype html`, `StartTag …`,
`Character "…"`); each group uses single-character text ("1" in the `p`, "a" in the
block element) to keep streams compact; no attributes are used, so outlines show
structure only. Note that `listing`, `pre` and `plaintext` are ordinary elements in
this subset — rule 4 names only `script style xmp iframe noembed noframes` as
RAWTEXT — so their end tags match normally.

| Scenario | Block start tags exercised | Rules |
| --- | --- | --- |
| close-list-address-through-figcaption | address article aside blockquote center details dialog dir div dl dt dd fieldset figcaption | 5 |
| close-list-figure-through-li | figure footer form h1 h2 h3 h4 h5 h6 header hgroup hr li | 3, 5 |
| close-list-listing-through-xmp | listing main menu nav ol p plaintext pre section summary table ul xmp | 4, 5; table text is foster-parented |
| close-p-truncates-inline-then-stray-p-end-tag | div again, with an open inline inside p and a stray `</p>` | 5, 6 |

### close-list-address-through-figcaption

Input (HTML):
```html
<!DOCTYPE html><p>1<address>a</address><p>2<article>b</article><p>3<aside>c</aside><p>4<blockquote>d</blockquote><p>5<center>e</center><p>6<details>f</details><p>7<dialog>g</dialog><p>8<dir>h</dir><p>9<div>i</div><p>10<dl>j</dl><p>11<dt>k</dt><p>12<dd>l</dd><p>13<fieldset>m</fieldset><p>14<figcaption>n</figcaption>
```
Expected token stream summary:
Doctype html
StartTag p
Character "1"
StartTag address
Character "a"
EndTag address
StartTag p
Character "2"
StartTag article
Character "b"
EndTag article
StartTag p
Character "3"
StartTag aside
Character "c"
EndTag aside
StartTag p
Character "4"
StartTag blockquote
Character "d"
EndTag blockquote
StartTag p
Character "5"
StartTag center
Character "e"
EndTag center
StartTag p
Character "6"
StartTag details
Character "f"
EndTag details
StartTag p
Character "7"
StartTag dialog
Character "g"
EndTag dialog
StartTag p
Character "8"
StartTag dir
Character "h"
EndTag dir
StartTag p
Character "9"
StartTag div
Character "i"
EndTag div
StartTag p
Character "10"
StartTag dl
Character "j"
EndTag dl
StartTag p
Character "11"
StartTag dt
Character "k"
EndTag dt
StartTag p
Character "12"
StartTag dd
Character "l"
EndTag dd
StartTag p
Character "13"
StartTag fieldset
Character "m"
EndTag fieldset
StartTag p
Character "14"
StartTag figcaption
Character "n"
EndTag figcaption
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "1"
      address
        "a"
      p
        "2"
      article
        "b"
      p
        "3"
      aside
        "c"
      p
        "4"
      blockquote
        "d"
      p
        "5"
      center
        "e"
      p
        "6"
      details
        "f"
      p
        "7"
      dialog
        "g"
      p
        "8"
      dir
        "h"
      p
        "9"
      div
        "i"
      p
        "10"
      dl
        "j"
      p
        "11"
      dt
        "k"
      p
        "12"
      dd
        "l"
      p
        "13"
      fieldset
        "m"
      p
        "14"
      figcaption
        "n"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>1</p><address>a</address><p>2</p><article>b</article><p>3</p><aside>c</aside><p>4</p><blockquote>d</blockquote><p>5</p><center>e</center><p>6</p><details>f</details><p>7</p><dialog>g</dialog><p>8</p><dir>h</dir><p>9</p><div>i</div><p>10</p><dl>j</dl><p>11</p><dt>k</dt><p>12</p><dd>l</dd><p>13</p><fieldset>m</fieldset><p>14</p><figcaption>n</figcaption></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 5 (each of these fourteen block-level start tags closes the open `p`; text before the tag stays in `p`, text after it becomes the block element's child; the next group's `p` start tag opens a fresh `p` because none is open), 9 (each closed `p` serializes with its end tag)

### close-list-figure-through-li

Input (HTML):
```html
<!DOCTYPE html><p>1<figure>a</figure><p>2<footer>b</footer><p>3<form>c</form><p>4<h1>d</h1><p>5<h2>e</h2><p>6<h3>f</h3><p>7<h4>g</h4><p>8<h5>h</h5><p>9<h6>i</h6><p>10<header>j</header><p>11<hgroup>k</hgroup><p>12<hr>l<p>13<li>m</li>
```
Expected token stream summary:
Doctype html
StartTag p
Character "1"
StartTag figure
Character "a"
EndTag figure
StartTag p
Character "2"
StartTag footer
Character "b"
EndTag footer
StartTag p
Character "3"
StartTag form
Character "c"
EndTag form
StartTag p
Character "4"
StartTag h1
Character "d"
EndTag h1
StartTag p
Character "5"
StartTag h2
Character "e"
EndTag h2
StartTag p
Character "6"
StartTag h3
Character "f"
EndTag h3
StartTag p
Character "7"
StartTag h4
Character "g"
EndTag h4
StartTag p
Character "8"
StartTag h5
Character "h"
EndTag h5
StartTag p
Character "9"
StartTag h6
Character "i"
EndTag h6
StartTag p
Character "10"
StartTag header
Character "j"
EndTag header
StartTag p
Character "11"
StartTag hgroup
Character "k"
EndTag hgroup
StartTag p
Character "12"
StartTag hr
Character "l"
StartTag p
Character "13"
StartTag li
Character "m"
EndTag li
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "1"
      figure
        "a"
      p
        "2"
      footer
        "b"
      p
        "3"
      form
        "c"
      p
        "4"
      h1
        "d"
      p
        "5"
      h2
        "e"
      p
        "6"
      h3
        "f"
      p
        "7"
      h4
        "g"
      p
        "8"
      h5
        "h"
      p
        "9"
      h6
        "i"
      p
        "10"
      header
        "j"
      p
        "11"
      hgroup
        "k"
      p
        "12"
      hr
      "l"
      p
        "13"
      li
        "m"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>1</p><figure>a</figure><p>2</p><footer>b</footer><p>3</p><form>c</form><p>4</p><h1>d</h1><p>5</p><h2>e</h2><p>6</p><h3>f</h3><p>7</p><h4>g</h4><p>8</p><h5>h</h5><p>9</p><h6>i</h6><p>10</p><header>j</header><p>11</p><hgroup>k</hgroup><p>12</p><hr>l<p>13</p><li>m</li></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 3 (`hr` is void: it closes the `p` and never takes children, so `l` becomes a body-level text sibling and `hr` serializes without an end tag), 5 (figure footer form h1 h2 h3 h4 h5 h6 header hgroup hr li each close the open `p`; `li` would also close an open `li`, none is open here), 9

### close-list-listing-through-xmp

Input (HTML):
```html
<!DOCTYPE html><p>1<listing>a</listing><p>2<main>b</main><p>3<menu>c</menu><p>4<nav>d</nav><p>5<ol>e</ol><p>6<p>f</p><p>7<plaintext>g</plaintext><p>8<pre>h</pre><p>9<section>i</section><p>10<summary>j</summary><p>11<table>k</table><p>12<ul>l</ul><p>13<xmp>m</xmp>
```
Expected token stream summary:
Doctype html
StartTag p
Character "1"
StartTag listing
Character "a"
EndTag listing
StartTag p
Character "2"
StartTag main
Character "b"
EndTag main
StartTag p
Character "3"
StartTag menu
Character "c"
EndTag menu
StartTag p
Character "4"
StartTag nav
Character "d"
EndTag nav
StartTag p
Character "5"
StartTag ol
Character "e"
EndTag ol
StartTag p
Character "6"
StartTag p
Character "f"
EndTag p
StartTag p
Character "7"
StartTag plaintext
Character "g"
EndTag plaintext
StartTag p
Character "8"
StartTag pre
Character "h"
EndTag pre
StartTag p
Character "9"
StartTag section
Character "i"
EndTag section
StartTag p
Character "10"
StartTag summary
Character "j"
EndTag summary
StartTag p
Character "11"
StartTag table
Character "k"
EndTag table
StartTag p
Character "12"
StartTag ul
Character "l"
EndTag ul
StartTag p
Character "13"
StartTag xmp
Character "m"
EndTag xmp
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      p
        "1"
      listing
        "a"
      p
        "2"
      main
        "b"
      p
        "3"
      menu
        "c"
      p
        "4"
      nav
        "d"
      p
        "5"
      ol
        "e"
      p
        "6"
      p
        "f"
      p
        "7"
      plaintext
        "g"
      p
        "8"
      pre
        "h"
      p
        "9"
      section
        "i"
      p
        "10"
      summary
        "j"
      p
        "11"
      "k"
      table
      p
        "12"
      ul
        "l"
      p
        "13"
      xmp
        "m"
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><p>1</p><listing>a</listing><p>2</p><main>b</main><p>3</p><menu>c</menu><p>4</p><nav>d</nav><p>5</p><ol>e</ol><p>6</p><p>f</p><p>7</p><plaintext>g</plaintext><p>8</p><pre>h</pre><p>9</p><section>i</section><p>10</p><summary>j</summary><p>11</p>k<table></table><p>12</p><ul>l</ul><p>13</p><xmp>m</xmp></body></html>
```
Expected parse errors: none
Rules applied: 1, 2, 4 (`xmp` is RAWTEXT: `m` is kept verbatim and `</xmp>` terminates it; `listing`, `pre` and `plaintext` are not RAWTEXT in this subset, so their end tags match normally), 5 (listing main menu nav ol p plaintext pre section summary table ul xmp each close the open `p`; the `p` start tag is itself in the list, so the second `<p>` closes the `p` holding "6" and opens a sibling `p`), 9; the non-whitespace text `k` directly inside `<table>` goes through the transient `in table text` mode and is foster-parented before the table in its parent (the `body`), so the table is left empty and `k` serializes between `</p>` and `<table>`

### close-p-truncates-inline-then-stray-p-end-tag

Input (HTML):
```html
<!DOCTYPE html><div><p>a<b>bold<div>c</div></p></div>
```
Expected token stream summary:
Doctype html
StartTag div
StartTag p
Character "a"
StartTag b
Character "bold"
StartTag div
Character "c"
EndTag div
EndTag p
EndTag div
Expected DOM outline (indented, one node per line, text in double quotes, attributes as name=value):
```text
#document
  <!DOCTYPE html>
  html
    head
    body
      div
        p
          "a"
          b
            "bold"
        div
          b
            "c"
        p
```
Expected serialization (the fixed point):
```html
<!DOCTYPE html><html><head></head><body><div><p>a<b>bold</b></p><div><b>c</b></div><p></p></div></body></html>
```
Expected parse errors: 1 stray `</p>` end tag (parse error); an empty `<p></p>` is inserted (strict WHATWG; html5lib/parse5 agree)
Rules applied: 1, 2, 5 (the second `div` start tag closes the open `p` even though `b` sits above it, and is inserted into the enclosing `div`, the element below the closed `p`), 6 (closing `p` truncates the stack through `p`, but `b` stays active; the `div` start tag has no reconstruction step, so the character token "c" reconstructs `b` inside that `div`; the trailing `</p>` finds no open `p` in button scope, so the strict rule inserts an empty `p` and immediately closes it — one parse error, not a dropped token), 9 (the implicitly closed `b` serializes with its end tag; the empty `p` serializes as `<p></p>`)

Status: Design complete
