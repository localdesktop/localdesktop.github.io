---
title: Working with agents
description: Let an AI agent use the desktop, decide what it may do, and stop it.
---

## Connect one

**Settings** > **Agents** lists the agents you have installed. Press **Add**, then restart the agent.

- **It works with** Claude Code, Claude Desktop, Codex, OpenCode and Antigravity.
- **Others with MCP:** give them the command `localdesktop-mcp`.

Then ask for something like "Open my app, click through its settings and tell me what looks wrong."

## What it may do

<!-- picture: agents-screen.webp, first frame of the clip agents-screen.mp4: an agent uses Kate on a screen of its own -->

| Where | What happens |
|---|---|
| A screen of its own | It opens, clicks and types there without asking. You go on working. |
| Your screen | It asks first. **Allow** lasts until the agent closes. |

- **Watch its screen:** the arrow in the bar, then **Show screen**. Clicks do nothing there.
- **On your screen**, its pointer has a color and its name. It lets go when you use the mouse, the keyboard or the screen, and goes on after five quiet seconds.
- **It can't use** Settings, the Terminal, password fields and the window it runs in.
- **Never ask me:** turn off **Agents may ask to use your screen**.

:::warning

An agent that you allow sees everything on your screen, and what you copied. These limits stop mistakes, not a hostile program: it could read your files without any screen.

:::

## Stop it

- **While it has the mouse:** press `Esc`, or use Android's back gesture.
- **At any time:** the arrow in the bar, then **Stop**. The apps on its own screen close.

After **Stop** or **Don't allow**, no agent asks again until you tap the gray arrow in the bar, then **Let agents ask again**. The agent itself keeps running, without the screen.

## What doesn't work

- **Apps that run only once** may open on your screen instead of the agent's.
- **Apps on the agent's screen** have no sound.
- **Password fields of X11 apps** aren't recognized.
