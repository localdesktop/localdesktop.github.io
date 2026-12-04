<p align="center">
  <a align="center" href="https://androlomiri.sollium.net">
    <img src="assets/logo.png" alt="AndroLomiri" width="420" />
  </a>
</p>

<p align="center">
  <strong>An app that brings Lomiri to... ANDROID?!</strong>
  <br>
  <sub>You wouldn't install Fake Ubuntu Touch on your Android, would you?</sub>
</p>
<p align="center">
  <a href="#disclaimers">Disclaimers</a> •
  <a href="#what-actually-is-this">What actually is this?</a> •
  <a href="#but-why-though">But why though?</a> •
  <a href="#how-do-i-install">How do i install?</a> •
  <a href="#configuration">Configuration</a> •
  <a href="#credits">Credits</a>
</p>

---

## Disclaimers

### 1. This is not actually Ubuntu Touch

If you're on this repo at all, you probably know that [Lomiri](https://lomiri.com) is the shell that goes over top of [Ubuntu Touch](https://ubuntu-touch.io). As funny as it would be running Ubuntu Touch on Android (an OS meant to be independent **from** Android), it's not actually Ubuntu Touch. Ubuntu Touch is different enough to the point where it's not just a simple Ubuntu flavor like on desktop systems (Xubuntu, Kubuntu, Ubuntu Unity, etc).

- AndroLomiri does not include Ubuntu Touch's [OpenStore](https://open-store.io).
- AndroLomiri is not immutable and does not run UT apps normally.
- AndroLomiri does not include proper AppArmor security sandboxing.
- AndroLomiri doesn't have nearly the same library of optimized apps.
- AndroLomiri does not include Libertine, Waydroid (duh), or anything.

This project essentially uses a regular "desktop" Ubuntu or Debian, and loads Lomiri on top of it with a few default settings and a pile of workarounds to make it usable. That is correctly called "Ubuntu Lomiri" (or "Debian Lomiri") and should be referred to as such. This is overall just a silly idea i came up with on a random Thursday afternoon after being impressed with Android Mobile Desktop that i decided to turn into reality.

### 2. Performance depends on your GPU

When i started this, there was no hardware acceleration at all, and on a graphics-heavy shell like Lomiri you felt it INSTANTLY. **That is no longer the case on Snapdragon phones**: LocalDesktop (and by extension, AndroLomiri) ships its own Mesa with the Turnip (Vulkan) and Zink (OpenGL) drivers, and it makes all the difference in the world.

| Your GPU | What you get |
|---|---|
| Qualcomm Adreno (Snapdragon) | Hardware acceleration through Turnip + Zink |
| Anything else (Mali, etc.) | Software rendering. It works, but be patient |

This is not a Qualcomm sponsorship, they are simply the only major chip company that lets Android apps talk directly to the GPU. This should be possible on Mali, PowerVR and others with some effort, but i do not feel the need to spend my time doing it. Feel free to annoy [MisterTeddy](https://github.com/mister-teddy) though because he is the one who actually developed LocalDesktop **/hj**.

### 3. Not a replacement for porting

If you read this far, you probably realize that this isn't a replacement for an actual port of Ubuntu Touch to a new device. This is more of a proof of concept and kind of an unfunny tech joke more than anything.

If you do have some technical knowhow, and own some well-developed devices discontinued on the current version of Halium (Halium 16, as of December 2026), i highly recommend you give [the porting guide](https://docs.ubports.com/en/latest/porting/introduction/index.html) a read. It's a lot scarier than it seems, but it'll be worth it, and if you have some older devices with a lot of reference, it's not THAT hard to get a very well supported port suitable for daily use. Don't be afraid to ask [the porting group](https://t.me/ubports_porting) for help, they WANT to see new ports and will be glad to help if you get stuck.

## What actually is this?

TL;DR: A fork of [Local Desktop](https://localdesktop.github.io), adapted to use [Ubuntu](https://ubuntu.com) or [Debian](https://debian.org) instead of [Arch Linux](https://archlinux.org), and [UBports](https://ubports.com)' [Lomiri](https://lomiri.com) shell instead of [Xfce](https://xfce.org).

[Local Desktop](https://localdesktop.github.io) is a very cool application for Android that loads up a full [Arch Linux](https://archlinux.org) [Xfce](https://en.wikipedia.org/wiki/Xfce) desktop environment on your Android phone in a single tap. One icon and you're instantly on your desktop. This is especially useful for [Mobile Desktop](https://www.youtube.com/watch?v=CwgsGpIwhJo) users, because let's face it, Android on a PC is not very good. I've been following that app since it came out and i figured it was about time i did something with it.

[Lomiri](https://lomiri.com), developed by [UBports](https://ubports.com), is a Linux shell built from scratch to be convergent, aka, it should look good and consistent no matter if you're on the smallest phone, the most average tablet, or the biggest desktop. Its biggest use is in [Ubuntu Touch](https://ubuntu-touch.io), a mobile Linux distro that uses Lomiri as its default and only shell.

I forked Local Desktop, adapted Ubuntu to work with it, spent far too much time trying to get Lomiri working on it, and spent even more time making it actually usable. All to get a little gag joke i came up with after being impressed with [Termux Desktop](https://github.com/sabamdarif/termux-desktop), another Android Linux script.

## But why though?

Because it's fun and silly ~~(Gosh i really am unfunny am i?)~~.

For real though, this has potential for people who wanna try Ubuntu Touch but don't want to commit to a full install, or more likely don't own a compatible device. It's only really useful for the UI, and is not a replacement for a proper port, but those are valid pain points regardless. And with hardware acceleration on a Snapdragon phone, it turned out to be a surprisingly good experience.

## How do i install?

You need an **arm64** Android phone or tablet, ~8GB of free space, and a decent internet connection.

1. Disable the Phantom Process Killer ([learn how here](https://github.com/sabamdarif/termux-desktop/blob/main/docs/disable-phantom-process-killing.md)), or Android will happily kill your desktop mid-use.
2. Go to the [releases page](https://github.com/RaySollium99/AndroLomiri/releases) and download your flavor's APK.
3. Install it, open it, and wait until installation finishes.
4. Close and reopen the app, and you'll be dropped on a Lomiri desktop. **Complete!**

Be prepared to wait A WHILE. It takes me about an hour on my **200Mbps average** internet from Brazil with **slow eMMC storage**. Mirrors may be far from your region, so your mileage may vary.

### Which APK?

Each one has its own package name, so you can install more than one side by side.

| Flavor | Base | Get this if |
|---|---|---|
| **AndroLomiri** | Ubuntu Resolute (26.04) | You want the main one. Start here |
| **AndroLomiri Debian** | Debian Trixie (13) | You prefer Debian stable |
| **AndroLomiri Canary** | Debian Testing | You like new things and breakage |

On some non-Snapdragon devices the Ubuntu flavor can crash apps in the software renderer. If that's you, try the Debian one.

## Configuration

Most things can be changed from the **Lomiri Tweak Tool** in your app drawer. The rest lives in `/etc/androlomiri/androlomiri.toml` inside the guest:

```toml
[session]
sound = true      # forward audio to Android
gpu = true        # Turnip + Zink on supported Snapdragon phones
mode = "auto"     # auto, phone, tablet or desktop
grid_unit = 0     # UI size in pixels per grid unit, 0 = from your screen density
```

Restart the app to apply. Prefix a key with `try_` (e.g. `try_grid_unit = 30`) to apply it for one launch only, in case you break something.

Not sure your GPU is actually being used? Run [`scripts/check-turnip.sh`](scripts/check-turnip.sh) in the Terminal app. It changes nothing and tells you.

## Credits

- [Local Desktop](https://github.com/localdesktop/localdesktop.github.io) by [MisterTeddy](https://github.com/mister-teddy), which does all the heavy lifting. Go give it a star.
- [Lomiri](https://lomiri.com) and the [UBports Team](https://ubports.com).
- [Mesa](https://mesa3d.org), [PRoot](https://proot-me.github.io) and [Smithay](https://github.com/Smithay/smithay).

Licensed under [GPL-3.0](LICENSE).

---

A project brought to you by the autism of [RaySollium99](https://raysollium99.com).

(ɔ) [The Sollium Network](https://sollium.net) // 2026