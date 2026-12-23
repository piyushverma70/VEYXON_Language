# VEYXON Playground

A static online playground for VEYXON: write code, press Run, see output.
No login, no server, no external CDN — everything runs in the browser.

## Files

- `index.html` — the page (editor, Run button, output pane, examples).
- `veyxon.js` — the interpreter: a dependency-free learning subset of
  VEYXON (UMD, so it also loads in Node via `require()`).
- `test.mjs` — interpreter tests. Run with `node playground/test.mjs`.

## Try it locally

Open `index.html` in a browser, or serve the folder with any static host
(for example GitHub Pages or Cloudflare Pages) — `index.html` and
`veyxon.js` just need to sit next to each other.

## Supported subset

`show`, `var` / immutable declarations (type annotations are accepted),
arithmetic / comparison / `and` / `or` / `not`, `if` / `else if` / `else`,
`repeat N times`, `while`, `for x in a..b` and `a..=b` (and over lists),
`break` / `continue`, `function` / `return`, lists with indexing and
`length`, string interpolation `"{x}"`, `#` and `#= =#` comments,
`use math` / `import math` (`abs`, `min`, `max`, `sqrt`, `pow`),
`use list` (`length`, `push`, `pop`, `remove`, `reverse`, `contains`),
`use string` (`trim`, `reverse`, `starts_with`, `ends_with`, `replace`),
structs with fields and
methods, and error values (`return error "msg"`, `if r is error`,
`r.message`). Errors report the line number. Whole-number division gives a
whole number, like `i32` in VEYXON.

Not included: file/network access, maps, tensors, and multi-file imports.
