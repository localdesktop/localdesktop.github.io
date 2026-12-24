---
title: Firefox
description: Firefox comes with Local Desktop. What works, which settings Local Desktop changes and why, and what that means for security.
---

Firefox comes with Local Desktop. It's the real desktop Firefox, not the Android one, so you get the full developer tools, desktop extensions and desktop websites.

![A website in Firefox, with the developer tools open](/img/firefox.webp)

Open it from the dock. It gets its updates with the rest of the system:

```bash
sudo pacman -Syu
```

## What works

- Websites, extensions, developer tools and responsive design mode.
- Video and audio, including YouTube. Sound goes to your phone's speaker or headphones.
- WebGL and drawing with the GPU, on phones with [GPU acceleration](/docs/user/using-the-gpu). On other phones, Firefox draws with the CPU, which is fine for most websites but slower for 3D.
- Files you download go to `~/Downloads`. To save them to your phone instead, choose a folder in your [Android storage](/docs/user/sharing-files-with-android), for example `~/Android/Download`.

## Compatibility note

Firefox runs each website in a separate, locked-down process (a "sandbox"), and plays audio in another one. Both sandboxes use Linux kernel features that Android doesn't give to apps. With the sandboxes on, tabs crash and there's no sound (see [termux/proot#139](https://github.com/termux/proot/issues/139)).

So, following [@ZhymabekRoman's solution](https://github.com/termux/proot/issues/139#issuecomment-751988264), Local Desktop sets these defaults:

| Setting | Value | Why |
|---|---|---|
| `security.sandbox.content.level` | `0` | Turns off the content sandbox, so tabs don't crash |
| `media.cubeb.sandbox` | `false` | Plays audio outside of the sandbox, so you get sound |
| `media.allow-audio-non-utility` | `true` | Lets audio play outside of Firefox's utility process, so you get sound |
| `media.rdd-process.enabled` | `false` | Decodes video without the separate media process, which can't start here, so videos play |

You can change them in `about:config`, though tabs may crash if you do. They are in `/usr/lib/firefox/localdesktop.cfg`, which Local Desktop writes again each time it starts, so Firefox updates don't undo them.

Local Desktop also sets `MOZ_SHM_NO_SEALS=1`. Without it, every tab crashes, because Android blocks a way of sharing memory that Firefox checks for.

## What this means for security

A sandbox is a second wall. If a malicious website found a bug in Firefox, the sandbox would stop it from reaching the rest of the system. Without it, that bug could reach everything Firefox can reach.

In Local Desktop, "everything" is still limited. It's your Linux files, and your Android storage if you gave Local Desktop [access to it](/docs/user/sharing-files-with-android), but not your other Android apps, which Android keeps separate. Still, a few habits are a good idea:

- Keep Firefox up to date with `sudo pacman -Syu`. Security fixes matter more without a sandbox.
- Use Local Desktop's Firefox for development and normal browsing, and your Android browser for banking and other sensitive accounts.
- Install extensions only from [addons.mozilla.org](https://addons.mozilla.org/).
