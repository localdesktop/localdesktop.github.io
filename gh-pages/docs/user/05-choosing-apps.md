---
title: Choosing apps
description: Which apps work in Local Desktop, how to get them, and what doesn't work in Firefox, Chromium, VS Code, GIMP, LibreOffice and others.
---

These are in **Settings** > [**Apps**](/docs/user/installing-apps#the-apps-page), unless the table says otherwise.

<Filter label="Find an app">

| App | What it is |
|---|---|
| Antigravity | AI, code. [A smaller version](#antigravity) runs in the Terminal |
| ArtCraft | AI, pictures. Only [in Firefox](#artcraft) |
| Audacity | Sound |
| Chromium | Browser. No sync with a Google account |
| Claude Desktop | AI |
| Codex | AI, code. Called **ChatGPT** in **Applications** |
| DBeaver | Databases |
| FileZilla | FTP |
| Firefox | Browser. It comes with Local Desktop |
| GIMP | Photos |
| Google Chrome | Browser. In the Terminal: `paru -S google-chrome` |
| Inkscape | Drawings |
| Kdenlive | Video editor |
| KeePassXC | Passwords |
| Krita | Painting |
| LibreOffice | Office |
| Marknote | Notes |
| mpv | Video, music |
| Neovim | Text editor in the Terminal: `nvim` |
| Node.js | JavaScript. Programs that call `os.networkInterfaces()` fail |
| OpenCode | AI, code |
| PDF Arranger | PDF pages |
| Postman | APIs. In the Terminal: `paru -S postman-bin` |
| RS Code | Code editor. Without some extensions of Microsoft |
| Signal | Messages |
| Syncthing | The same files on all devices. Start `syncthing` in the Terminal, then open `http://localhost:8384` in Firefox |
| Thunderbird | Mail |
| tmux | Several programs in one Terminal |
| uv | Python |
| VLC | Video, music. In the Terminal: `sudo pacman -Syu vlc vlc-plugins-all` |
| VS Code | Code editor |
| Xournal++ | Handwriting, PDF. Knows the [pressure of a pen](/docs/user/using-the-hardware#pen) |
| Yaak | APIs |

</Filter>

**Browsers and editors run without their sandbox**, because Android blocks what it is built on. A website that attacks a bug in the browser can reach your Linux files, and your [Android files](/docs/user/sharing-files-with-android) if they are connected. Other Android apps stay out of reach. So update often, and do your banking in Android's browser.

**AI agents have no sandbox either.** What you let them run can change the same files.

## Firefox

![Firefox with its developer tools](/img/firefox.webp)

Local Desktop changes a few settings. Without them, tabs crash and nothing has sound. They are in `/usr/lib/firefox/localdesktop.cfg`, which it writes again at every start. What you set in `about:config` stays.

## Chromium

![Chromium with its warning](/img/chromium.webp#boxed)

The warning is expected: Chromium can't start without `--no-sandbox`. Local Desktop adds it, also for Google Chrome and other apps built on Chromium. In the Terminal, add it to Chrome yourself: `google-chrome-stable --no-sandbox`.

## Visual Studio Code

![Visual Studio Code](/img/vscode.webp)

## RS Code

![RS Code](/img/rs-code.webp)

Visual Studio Code in Rust, without Chromium. Its extensions come from [Open VSX](https://open-vsx.org).

## Antigravity

![Antigravity](/img/antigravity.webp)

On phones with little memory, take the command line version, `agy`:

```bash
curl -fsSL https://antigravity.google/cli/install.sh | bash
```

## ArtCraft

![ArtCraft in Firefox](/img/artcraft-web.webp#boxed)

Open [app.getartcraft.com](https://app.getartcraft.com) in Firefox. The window of the desktop app stays empty.

## GIMP

![GIMP](/img/gimp.webp#boxed)

**Photos of your phone:** [connect Android's files](/docs/user/sharing-files-with-android#connect-your-android-files). Then press `Ctrl+L` in GIMP's **Open** dialog and type `/android/DCIM/Camera/`.

## LibreOffice

![LibreOffice Writer](/img/libreoffice.webp#boxed)

- **From the Apps page**, it speaks Android's language, and has fonts as wide as Calibri and Cambria. It checks the spelling, if Arch has a dictionary for the language.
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
| Python | `python python-pip`, then `python -m venv .venv` in each project |
| Rust | `rustup`, then `rustup default stable` |

**A web server** in Linux is open to Android too: `http://localhost:8000` works in both browsers.

## What doesn't work

- **Apps made only for PCs (x86).** Try their website in Firefox.
- **Docker and Podman.** Android blocks what containers are built on.
- **Services of systemd.** Start servers in the Terminal, such as `postgres -D ~/data`.
- **`gdb` and `strace`.** [PRoot](https://proot-me.github.io) already watches every program the way they would. Debuggers inside a language work, such as Python's `pdb`.
