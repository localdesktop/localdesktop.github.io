---
title: Building the offline manuals
description: How the build_docs binary turns this website into the PDF User Manual and Developer Manual with Typst.
---

Not everyone reads docs online. Each release ships the User Manual as a PDF, and the app downloads it into the Documents folder of the Linux user. This page explains how it's made.

The `build_docs` binary writes the manuals into `manuals/` (gitignored). It's all Rust: [Typst](https://typst.app) renders the PDF as a library, so there's nothing else to install, and it works offline.

```bash
cargo run --release --bin build_docs                 # Both manuals
cargo run --release --bin build_docs -- user         # User Manual
cargo run --release --bin build_docs -- developer    # Developer Manual
cargo run --release --bin build_docs -- callgraph    # Developer Manual, with a generated call graph
```

- **User Manual**: the user guide and the blog.
  → `manuals/Local-Desktop-v<version>-User-Manual.pdf`
- **Developer Manual**: the README, the developer guide with [Inside Local Desktop](/docs/developer/inside/starting-up) and the [Wayland guide](/docs/developer/wayland/from-a-key-press-to-a-pixel), the user guide and the blog, on A4.
  → `manuals/Local-Desktop-v<version>-Developer-Manual.pdf`

The User Manual holds the same text three times, one after the other: A4 for desktops and tablets, then a nearly square page with bigger text for foldables, then a tall one with even bigger text for phones. All pages are equally wide, because many PDF readers use one zoom for the whole document. Each size has its own bookmark, and the pictures are stored only once.

Both look like the website and the setup screen: same colors, and the same fonts from `assets/ui/`. The style is the `STYLE` constant at the top of `src/bin/build_docs.rs`.

## Writing pages that also work in the PDF

- Pictures can be WebP, PNG, JPEG or SVG, from `gh-pages/static/` or next to the page. Text in an SVG can use Saira, Michroma and DejaVu Sans Mono.
- Mermaid diagrams become a link to the page on the website. Use an SVG if the diagram should be in the PDF.
- Emoji are removed.

## The call graph

With `callgraph`, the Developer Manual gets one more part: the code of the app, in the order in which it calls itself, starting from the functions in `SEEDS` in `src/bin/build_docs.rs`. It's mechanical: it stops after 60 functions, can't see calls through traits, and guesses between methods with the same name.
