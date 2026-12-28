---
title: Writing the manuals
description: Rules, interactive parts and pictures for the pages of this website, and how they become PDFs.
---

The pages are in `gh-pages/docs/`. A broken link stops the build.

```sh
cd gh-pages
pnpm install
pnpm start    # shows every change at once
pnpm build
```

## Rules

<Filter label="Find a rule">

| Rule | Bad | Good |
|---|---|---|
| Say what works, not how to do the obvious | "Copy something, switch back, press Ctrl+V." | "**Text and images:** work both ways." |
| Don't describe a picture | "The bear on the left has..." | The picture |
| No introduction | "This page explains..." | The first fact |
| Say it once | A warning on eight pages | A link |
| No history | "Older versions...", "new", "now" | Delete it |
| Nothing about one version or phone only | "Skips 33,000 icons" | "Skips icons that a library has too" |
| Gestures, shortcuts and settings are tables | A paragraph for each | A few words in each cell |
| Headings name the thing, task or problem | "Glass without blur" | "I forgot my password" |
| Say what doesn't work | Silence | "x86 programs don't start." |
| Measure "faster" | "Much faster" | "115 MB, the middle of three starts" |

</Filter>

Sentences stay below 20 words. No em dashes, no emoji. Names on the screen are bold.

## Interactive parts

They wrap ordinary Markdown, which the PDF and readers without JavaScript get. The code is in `gh-pages/src/components/docs/`.

- A tag stands alone on its line, between empty lines.
- No `import` and no `{...}`: the PDF prints them.

### Filter

The table above. Lists work too.

```md
<Filter label="Find a rule">
```

### Talk

One code block at a time, with the text below it. ` -> ` at the start of a line means left to right. The objects come from `WAYLAND_DEBUG`.

```md
<Talk left="the app" right="the compositor">
```

<Talk left="the app" right="the compositor">

```text
 -> wl_compositor#4.create_surface(new id wl_surface#3)
 -> xdg_wm_base#6.get_xdg_surface(new id xdg_surface#9, wl_surface#3)
 -> xdg_surface#9.get_toplevel(new id xdg_toplevel#10)
 -> xdg_toplevel#10.set_title("simple-shm")
 -> xdg_toplevel#10.set_app_id("org.freedesktop.weston.simple-shm")
 -> wl_surface#3.commit()
```

A window, still empty.

```text
xdg_toplevel#10.configure(0, 0, array[0])
xdg_surface#9.configure(5)
 -> xdg_surface#9.ack_configure(5)
```

"Choose your own size."

```text
 -> wl_shm#5.create_pool(new id wl_shm_pool#11, fd 5, 262144)
 -> wl_shm_pool#11.create_buffer(new id wl_buffer#12, 0, 256, 256, 1024, 1)
 -> wl_shm_pool#11.destroy()
 -> wl_surface#3.attach(wl_buffer#12, 0, 0)
 -> wl_surface#3.damage(20, 20, 216, 216)
 -> wl_surface#3.frame(new id wl_callback#13)
 -> wl_surface#3.commit()
wl_display#1.delete_id(11)
```

[The whole log](/docs/developer/wayland/reading-protocols-and-logs#listening-in)

</Talk>

### Keys

Around tables with keys in the first column.

```md
<Keys>
```

<Keys>

| Keys | What they do |
|---|---|
| `Super+Tab` | Show all windows |
| `Super+Left`, `Super+Right` | Put the window on the left or right half |
| `Super+Q` or `Alt+F4` | Close the window |

</Keys>

### Clip

At most 8 seconds and 600 KB, silent. The picture is the first frame.

```md
<Clip src="/img/manuals-clip.mp4">

![The home page comes apart](/img/manuals-clip.webp)

</Clip>
```

<Clip src="/img/manuals-clip.mp4">

![The home page comes apart](/img/manuals-clip.webp)

</Clip>

### Place

```md
<Place>
```

<Place>

![Where the compositor puts a menu](/img/wayland/positioner.svg)

</Place>

### Setup

The app shows **Getting started** while it sets up. There, a text in `setup.tsx` about what it is doing takes the place of how to install it.

![Getting started, during the setup](/img/setup-manual.webp#step)

## Pictures

WebP below 150 KB, or SVG, in `gh-pages/static/img/`.

- **Alt text:** 2 to 8 words, the caption in the PDF.
- **Phone:** `#step` behind the address. Pictures on one line stand side by side.
- **Tablet or monitor:** `#boxed` behind the address.
- **On the screen:** light mode, green accent, our wallpaper, real content. No names, addresses or notifications.
- **Text in an SVG:** Saira, Michroma or DejaVu Sans Mono.

## The PDF

Each release has the User Manual, in three sizes. The setup puts it into **Documents**.

```sh
# both manuals, into manuals/
cargo run --release --bin build_docs
# only one: user, developer, or callgraph for the one with the code
cargo run --release --bin build_docs -- user
```

Mermaid diagrams become a link to the website. Colors and fonts are in `STYLE` in `src/bin/build_docs.rs`.
