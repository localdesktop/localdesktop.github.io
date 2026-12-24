---
title: Choosing apps
description: Which apps work in Local Desktop, how to get them, and what doesn't work in Firefox, Chromium, VS Code, GIMP, LibreOffice and others.
---

<Filter label="Find an app">

| App | Get it | What doesn't work |
|---|---|---|
| Antigravity | `paru -S antigravity` | The sandbox of its agent |
| ArtCraft | [In Firefox](#artcraft) | The desktop app |
| Chromium | `sudo pacman -Syu chromium` | Sync with a Google account |
| Claude Desktop | `paru -S claude-desktop` | |
| Codex | [Its installer](#codex) | |
| Firefox | Comes with Local Desktop | |
| GIMP | `sudo pacman -Syu gimp` | |
| Google Chrome | `paru -S google-chrome` | |
| LibreOffice | `sudo pacman -Syu libreoffice-fresh` | |
| mpv | `sudo pacman -Syu mpv` | |
| OpenCode | `paru -S opencode-desktop-bin` | |
| RS Code | [Its file](#rs-code) | Some extensions of Microsoft |
| Visual Studio Code | `paru -S visual-studio-code-bin` | |
| VLC | `sudo pacman -Syu vlc vlc-plugins-all` | |

</Filter>

<!-- part: applist -->

`paru` is for apps from the [AUR](/docs/user/installing-apps#the-aur).

**Browsers and editors run without their sandbox**, because Android blocks what it is built on. A website that attacks a bug in the browser can reach your Linux files, and your [Android files](/docs/user/sharing-files-with-android) if they are connected. Other Android apps stay out of reach. So update often, and do your banking in Android's browser.

## Firefox

![Firefox with its developer tools](/img/firefox.webp)

Local Desktop changes a few settings. Without them, tabs crash and nothing has sound. They are in `/usr/lib/firefox/localdesktop.cfg`, which it writes again at every start. What you set in `about:config` stays.

## Chromium

![Chromium with its warning](/img/chromium.webp#boxed)

The warning is expected: Chromium can't start without `--no-sandbox`. Local Desktop adds it, also for Google Chrome and other apps built on Chromium. In the Terminal, add it to Chrome yourself: `google-chrome-stable --no-sandbox`.

## Visual Studio Code

![Visual Studio Code](/img/vscode.webp)

Take the package with `-bin`. The others build it on your phone, which takes hours.

## RS Code

![RS Code](/img/rs-code.webp)

Visual Studio Code in Rust, without Chromium. Its extensions come from [Open VSX](https://open-vsx.org).

Download the file that ends in `linux-arm64.pacman` from its [latest release](https://github.com/rokartur/rscode/releases/latest). Updates work the same way.

```bash
sudo pacman -Syu git
sudo pacman -U ~/Downloads/RSCode-*-linux-arm64.pacman
```

## Antigravity

![Antigravity](/img/antigravity.webp)

Its agent can change everything in your home folder. On phones with little memory, take the command line version, `agy`:

```bash
curl -fsSL https://antigravity.google/cli/install.sh | bash
```

## Codex

It is part of the ChatGPT app, and called **ChatGPT** in **Applications**. `sudo pacman -Syu` updates it.

```bash
curl -fLO https://persistent.oaistatic.com/codex-app-prod/linux/install-arch.sh
sudo bash install-arch.sh
```

## ArtCraft

![ArtCraft in Firefox](/img/artcraft-web.webp#boxed)

Open [app.getartcraft.com](https://app.getartcraft.com) in Firefox. The window of the desktop app stays empty.

## GIMP

![GIMP](/img/gimp.webp#boxed)

**Photos of your phone:** press `Ctrl+L` in GIMP's **Open** dialog and type `/android/DCIM/Camera/`.

## LibreOffice

![LibreOffice Writer](/img/libreoffice.webp#boxed)

- **A Word file looks different:** it may use Calibri or Cambria. These fonts have the same widths:

  ```bash
  sudo pacman -Syu ttf-carlito ttf-caladea
  ```

- **To PDF, without opening it:** `libreoffice --headless --convert-to pdf report.docx`

## mpv and VLC

![A video in mpv](/img/mpv.webp#boxed)

In mpv, `Space` pauses, `←` and `→` jump 5 seconds, `f` fills the screen and `q` quits.

## Programming languages

| Language | Packages |
|---|---|
| C, C++ | `base-devel` |
| Go | `go` |
| Java | `jdk-openjdk` |
| Node.js | `nodejs npm` |
| Python | `python python-pip`, then `python -m venv .venv` in each project |
| Rust | `rustup`, then `rustup default stable` |

**A web server** in Linux is open to Android too: `http://localhost:8000` works in both browsers.

## What doesn't work

- **Apps made only for PCs (x86).** Try their website in Firefox.
- **Docker and Podman.** Android blocks what containers are built on.
- **Services of systemd.** Start servers in the Terminal, such as `postgres -D ~/data`.
- **`gdb` and `strace`.** [PRoot](https://proot-me.github.io) already watches every program the way they would. Debuggers inside a language work, such as Python's `pdb`.
