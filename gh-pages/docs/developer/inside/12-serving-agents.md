---
title: Serving agents
description: The MCP server of the desktop, its tools, and what it asks before an agent may use them.
---

An agent starts `localdesktop-mcp`, a shell script. It asks our D-Bus service for two pipes, and `mcp.rs` speaks [MCP](https://modelcontextprotocol.io) over them.

## The tools

| Tool | What it does |
|---|---|
| `look` | A picture, and the list of windows. `region` shows a part in full detail |
| `act` | Mouse and keyboard, in `steps`. Answers with a picture once nothing changes |
| `open` | Runs a command, waits for its window, says where its output goes |
| `clipboard` | Copies or reads text |

All take `screen`: `own` or `user`.

| To add | Change |
|---|---|
| A step of `act` | A variant of `Step` in `tools.rs`, what it does in `step()`, and its line in `list()` |
| Something only the main thread knows | A `Wish`, answered in `Desktop::reply`. If that takes time, return `Later`: it is asked again when something happened |
| An agent in Settings | A row in `PROGRAMS` in `apps/agents.rs` |

Try it without an agent, in the Terminal:

```sh
(echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}'
 echo '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"look"}}'; sleep 5) |
  localdesktop-mcp | cut -c1-300
```

## A screen and a pointer of its own

`OwnScreen` is a second `Server`, not one more `Screen`. Focus, pointer, menus and clipboard exist once per `Server`, so the user keeps theirs.

`Hands` is what both have in common: move, press, scroll, type. On the user's screen it goes through the same functions as a real mouse, so it works in our own windows too.

## What it asks

The user's screen needs a yes for each connection. The name on the card comes from the agent and proves nothing. `refuses` then checks every step, not only the first: a drag can end somewhere else.

The switch is in `data_dir`, because Linux programs can write everything in `arch`.

## Working inside Local Desktop

Installing an app ends it, and the agent in it. So build a second one, with its own Linux:

```sh
cargo apk run --package io.github.localdesktop.dev
scrcpy --new-display=1280x800 --start-app=io.github.localdesktop.dev
```

Without `--package`, `cargo apk run` refuses. With it, it only installs. The [device tools](/docs/developer/running-and-debugging#device-tools) refuse the same, and what would use your screen. For the second app, give them its `package`.

## Traps

- **Send frame callbacks to hidden apps too.** Mesa waits for them without a limit, and the app hangs.
- **Keep pictures below 1,568 pixels per side.** Claude shrinks larger ones, and then clicks miss.
- **Don't answer cancelled calls.** `wait` returns `Cancelled`, pass it on.
- **The user can stop an agent in the middle of a call.** So `reply` checks the permission for every `Wish`, not once per call.
- **The script opens `in` before `out`.** We wait for a reader of `out`, then read `in`. Turned around, a script that dies in between blocks our thread forever.
- **OpenCode's entry goes directly under `mcp`.** Version 1 refuses its whole file with `mcp.servers`, version 2 reads both.
- **Keep the class `sound` on our own sink** in `sound.rs`. Without it, PulseAudio prefers the silent one for agents.

## What doesn't work

- Our own apps on an agent's screen. One egui draws them all, for the user.
- A list of buttons and fields. Agents get pictures.
- Keeping out a hostile program. All Linux programs are one Android user.

## Where to look

| File in `src/android/desktop/` | What |
|---|---|
| `agents/mcp.rs` | Pipes, protocol, waiting |
| `agents/tools.rs` | The tools |
| `agents/mod.rs` | Permission, turns, `Hands` |
| `agents/screen.rs` | An agent's screen |
| `shell/agents.rs`, `apps/agents.rs` | Sign, question and pointer, the page in Settings |
| `dbus/mod.rs` | The script |
