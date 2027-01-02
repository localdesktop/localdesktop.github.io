---
title: Choosing apps
description: Which apps work in Local Desktop, how to get them, and what doesn't work in Firefox, Chromium, VS Code, GIMP, LibreOffice and others.
---

These are in **Settings** > [**Apps**](/docs/user/installing-apps#the-apps-page), unless the table says otherwise.

<Filter label="Find an app">

| App | What it is |
|---|---|
| Antigravity | AI, code. [A smaller version](#antigravity) runs in the Terminal |
| ArtCraft | 17 apps, [listed below](#artcraft) |
| Audacity | Sound |
| Blender | [3D](#blender). A large download, from Nix |
| Chromium | Browser. No sync with a Google account |
| Claude Desktop | AI |
| Codex | AI, code. Called **ChatGPT** in **Applications** |
| DBeaver | Databases |
| FileZilla | FTP |
| Firefox | Browser |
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
| Nix | [Another package manager](/docs/user/installing-apps#nix) |
| Node.js | JavaScript |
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
| Zsh | [A shell](#zsh) with colors, suggestions and a prompt that knows Git |

</Filter>

**The sandbox of browsers is weaker than on a PC**, even if they say otherwise. Android blocks a part of what it is built on, and Local Desktop only imitates that. A website that breaks out can reach your Linux files, and your [Android files](/docs/user/sharing-files-with-android) if they are connected. Other Android apps stay out of reach. So update often, and do your banking in Android's browser.

**`bwrap`, which AI agents use to protect your files, stops mistakes, not attacks.** Building software in it takes several times longer.

## Firefox

![Firefox with its developer tools](/img/firefox.webp)

## Chromium

![Chromium](/img/chromium.webp#boxed)

One tab takes about 15 processes, so turn off [Android's limit](/docs/user/getting-started#read-this-if-you-use-android-12-or-newer) first.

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

All of them are new, so save often.

| For | Apps |
|---|---|
| Photos | PhotoCraft, LightCraft |
| Drawings, interfaces | VectorCraft, FigCraft |
| Video, animation | FilmCraft, EffectCraft, AniCraft |
| Music | SoundCraft |
| 3D | TextureCraft, MaterialCraft, CADCraft |
| Office | WordCraft, GridCraft, DeckCraft, PdfCraft, DesignCraft |
| Building apps | Craft Anything |

![FilmCraft, with its demo project](/img/artcraft-filmcraft.webp#boxed)

![DeckCraft](/img/artcraft-deckcraft.webp#boxed)

**ArtCraft itself**, for AI pictures: open [app.getartcraft.com](https://app.getartcraft.com) in Firefox. The window of the desktop app stays empty.

![ArtCraft in Firefox](/img/artcraft-web.webp#boxed)

## GIMP

![GIMP](/img/gimp.webp#boxed)

**Photos of your phone:** [connect Android's files](/docs/user/sharing-files-with-android#connect-your-android-files). Then press `Ctrl+L` in GIMP's **Open** dialog and type `/android/DCIM/Camera/`.

## Blender

It comes from [Nix](/docs/user/installing-apps#nix), which is installed with it. Together they download 1 GB and take 5 GB.

- **Cycles renders with the processor.** Everything else uses the [GPU](/docs/user/using-the-hardware#gpu), if Linux apps can.
- **Keep Vulkan,** in **Edit** > **Preferences** > **System**. With OpenGL, Blender doesn't start on some phones.
- **Messages about `vdrm`** in the Terminal are from drivers for other chips, and mean nothing.
- **Without a mouse with three buttons:** turn on **Emulate 3 Button Mouse** in **Edit** > **Preferences** > **Input**.
- **Remove** keeps Nix.

## LibreOffice

![LibreOffice Writer](/img/libreoffice.webp#boxed)

- **From the Apps page**, it speaks Android's language, and has fonts as wide as Calibri and Cambria. It checks the spelling, if Arch has a dictionary for the language.
- **To PDF, without opening it:** `libreoffice --headless --convert-to pdf report.docx`

## mpv and VLC

![A video in mpv](/img/mpv.webp#boxed)

In mpv, `Space` pauses, `←` and `→` jump 5 seconds, `f` fills the screen and `q` quits.

## Zsh

It becomes the shell of every new Terminal. **Remove** brings the one from before back.

| Key | What it does |
|---|---|
| `→` | Takes the gray suggestion |
| `Tab` | Completes, with a list to choose from |
| `↑` | The last command that starts with what you typed |
| `Ctrl+R` | Searches all commands from before |
| `Ctrl+T`, `Alt+C` | Finds a file, goes to a folder |

- **Colors while you type:** a command in red doesn't exist.
- **Your own settings** go into `~/.zshrc`. If you already had that file, it stays as it is. Add this line to use the setup:

  ```bash
  . /usr/share/localdesktop/zsh/zshrc
  ```

- **Another prompt:** copy `/usr/share/localdesktop/zsh/starship.toml` to `~/.config/`, or take another [preset of Starship](https://starship.rs/presets). This one is **Nerd Font Symbols**.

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
