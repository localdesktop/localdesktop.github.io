---
title: Writing a search extension
description: Add a dictionary or a program to the search of Local Desktop, and publish it.
---

An extension is a folder in `~/.local/share/localdesktop/extensions/`. It has data, a program, or both. It is read again each time the search opens, so there is nothing to restart.

## A dictionary

A file with a tab between the columns, and a line for each entry. `team.tsv` alone in the folder is a complete extension. So is a folder with pictures (PNG, JPEG, GIF, WebP, SVG): `party-parrot.png` is found as "party parrot".

```text
name	value	about	icon	words
ship it	Shipped. Thanks, all!			release deploy
standup	https://example.com/standup	Every day at 10
OKR		Objectives and key results
```

- **First line:** the names of the columns, in any order. Without it, they are in this order.
- **`value`:** what `Enter` pastes. An address or the path of a file opens instead.
- **Only `about`:** `Enter` copies the name, `Ctrl+Enter` the explanation.
- **`words`:** more words to find it by.
- `\n` and `\t` are a new line and a tab.

## extension.json

For a name, a keyword or a program, put the files into a folder with an `extension.json`. Every key can be left out.

| Key | What |
|---|---|
| `name`, `about` | Shown to people |
| `icon` | An emoji, a file in the folder, or a name from the icon theme |
| `keyword` | Typed before a space, asks only this one |
| `everywhere` | `true`: also asked without the keyword |
| `data` | The table, or the folder with pictures |
| `run` | The program, started in the folder by a shell |
| `needs` | Packages of Arch Linux. Search offers to install them |
| `options` | What to ask the user for: a list of `name`, `title`, `secret` |
| `author`, `source`, `license` | Shown in **Settings > Search** |

## A program

In any language. It reads lines of JSON and answers with lines of JSON:

<Talk left="Local Desktop" right="your program">

```text
 -> {"options":{}}
```

The first line has what the user filled in.

```text
 -> {"id":1,"search":"fire"}
{"id":1,"items":[{"id":"firefox","title":"firefox","note":"2114","actions":[{"name":"End","run":"kill 2114"}]}]}
```

`id` says which search this answers. Late answers to older ones are dropped.

```text
 -> {"id":2,"search":"fir"}
{"id":2,"items":[],"more":true}
{"id":2,"error":"No network"}
```

`more` announces another part. `error` is shown below the results.

</Talk>

This one finds processes and ends them. Its `extension.json` is `{"keyword":"ps","run":"./target/release/processes"}`, and its only crate is `serde_json`:

```rust
use std::{io::stdin, process::Command};

use serde_json::{json, Value};

fn main() {
    for line in stdin().lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap();
        let Some(search) = request["search"].as_str() else {
            continue;
        };
        let output = Command::new("ps")
            .args(["-eo", "pid=,comm="])
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&output.stdout);
        let all = output.lines().filter_map(|it| it.trim().split_once(' '));
        let fits = all.filter(|(_, name)| name.contains(search));
        let items = fits.map(|(id, name)| {
            json!({
                "id": name, "title": name, "note": id,
                "actions": [{"name": "End", "run": format!("kill {id}")}],
            })
        });
        let items: Vec<_> = items.collect();
        println!("{}", json!({"id": request["id"], "items": items}));
    }
}
```

<!-- picture: search-processes.webp, "ps fire" in search, with firefox, its number and End -->

Try it without Local Desktop:

```sh
echo '{"id":1,"search":"fire"}' | ./target/release/processes
```

### Items

| Key | What |
|---|---|
| `id` | The same every time. What is chosen often comes first |
| `title`, `about`, `note` | The line: left, next to it, at the right |
| `icon`, `words` | As above |
| `detail` | Markdown to read next to the list |
| `actions` | A list. The first is for `Enter` |

### Actions

Each has a `name` and one of these:

| Key | Does |
|---|---|
| `paste`, `copy` | A text, or `{"file": "heart.png"}` |
| `open` | An address or a path |
| `show` | A path, in **Files** |
| `run` | A command. With `"terminal": true`, the user sees it |
| `page` | Asks again, with this as `page` next to `search`. Good for folders |
| `call` | Sends `{"id":3,"call":"..."}`. Answer with `say` for a message |

The program never does anything by itself: it offers actions, and the user chooses.

## Traps

- **Flush after each line.** Python and C keep the output until they end: `print(line, flush=True)`.
- **Filter yourself.** All items of an answer are shown, those whose title fits best first. `"sorted": true` keeps your order.
- **An item without actions** copies its title.
- **Five seconds without an answer**, and the program is restarted for the next search.
- **End when the input ends.** After two more seconds it is killed.
- **A program runs for 30 seconds after the search closes.** Wait for that after a build.
- **stdout is only for JSON.** What goes to stderr is in [the log](/docs/developer/reading-the-logs).

## Publish it

Open a pull request with your folder at [localdesktop/extensions](https://github.com/localdesktop/extensions). It also needs `version`, and programs their source: they are built there. Links and hidden files are refused.

Without the store, **Add from Git** clones any repository with an `extension.json`.

## What doesn't work

- More than 200 items, or 1 MB in a line.
- More than three programs at once. Without a keyword, only the first three by name are asked.
- Forms, and windows of your own in the search. Open an app instead.
- Hiding secrets: they are saved as plain text in the user's settings.
- Extensions of Raycast.

## Where to look

To change the search itself:

| File in `src/android/desktop/` | What |
|---|---|
| `search/mod.rs` | Order, waiting, blocks, actions |
| `search/own.rs` | Apps, windows, settings, commands |
| `search/table.rs`, `program.rs` | Dictionaries, programs |
| `search/store.rs` | The address of the store, checking and unpacking |
| `search/emoji.tsv` | Made from Unicode's `emoji-test.txt` |
| `shell/results.rs`, `apps/extensions.rs` | The results, the page in Settings |
