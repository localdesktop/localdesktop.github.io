---
title: Working with agents
description: Let an AI agent use the desktop, decide what it may do, and stop it.
---

## Connect one

![The Agents page](/img/agents-settings.webp#boxed)

**Settings** > **Agents** lists the agents you have installed. Press **Add**, then restart the agent.

- **It works with** Claude Code, Claude Desktop, Codex, OpenCode and Antigravity.
- **Others with MCP:** give them the command `localdesktop-mcp`.

Then ask for something like "Open my app, click through its settings and tell me what looks wrong."

## What it may do

<Clip src="/img/agents-screen.mp4">

![An agent writes in Kate](/img/agents-screen.webp)

</Clip>

| Where | What happens |
|---|---|
| A screen of its own | It opens, clicks and types there without asking. You go on working. |
| Your screen | It asks first. **Allow** lasts until the agent closes. |

![An agent asks for your screen](/img/agents-ask.webp#boxed)

![An agent has started](/img/agents-notice.webp#boxed)

- **Watch its screen:** **Show** in the notification, or the arrow in the bar, then **Show screen**. Clicks do nothing there.
- **On your screen**, its pointer has a color and its name. It lets go when you use the mouse, the keyboard or the screen, and goes on after five quiet seconds.
- **It can't use** Settings, the Terminal, password fields and the window it runs in.
- **Never ask me:** turn off **Agents may ask to use your screen**.

:::warning

An agent that you allow sees everything on your screen, and what you copied. These limits stop mistakes, not a hostile program: it could read your files without any screen.

:::

## Stop it

![Stop, in the menu of the arrow](/img/agents-stop.webp#boxed)

- **While it has the mouse:** press `Esc`, or use Android's back gesture.
- **At any time:** the arrow in the bar, then **Stop**. The apps on its own screen close.

After **Stop** or **Don't allow**, no agent asks again until you tap the gray arrow in the bar, then **Let agents ask again**. The agent itself keeps running, without the screen.

## What doesn't work

- **Apps that run only once** may open on your screen instead of the agent's.
- **Apps on the agent's screen** have no sound.
- **Password fields of X11 apps** aren't recognized.
