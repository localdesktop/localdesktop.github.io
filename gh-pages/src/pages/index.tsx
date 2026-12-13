import React, { type ReactNode } from "react";
import Head from "@docusaurus/Head";
import Link from "@docusaurus/Link";
import Layout from "@theme/Layout";
import Heading from "@theme/Heading";
import config from "@site/docusaurus.config";
import NewsTicker from "@site/src/components/news-ticker";
import PixelIcon, { type PixelIconName } from "@site/src/components/pixel-icon";
import VoxelScene from "@site/src/components/voxel-scene";
import styles from "./index.module.css";

const DESCRIPTION =
  "Local Desktop is a free, open-source Android app that runs a full Arch Linux desktop on phones and tablets, without root.";

const FEATURES = [
  {
    title: "No root required",
    icon: "lock" as PixelIconName,
    color: "green",
    body: "Local Desktop runs Linux inside the app's own storage with proot, so your phone keeps its warranty, its banking apps and its security updates. Nothing on the Android side is modified.",
  },
  {
    title: "One app, one tap",
    icon: "download" as PixelIconName,
    color: "blue",
    body: "There is no second app to install, no VNC viewer and no X server to configure. The first launch downloads Arch Linux ARM, installs the Xfce desktop and opens it, all from a single APK.",
  },
  {
    title: "Native Wayland compositor",
    icon: "window" as PixelIconName,
    color: "yellow",
    body: "The desktop is drawn by a Wayland compositor written in Rust with Smithay and running inside the Android activity. Windows reach the screen without a network protocol in between, which keeps input latency low.",
  },
  {
    title: "GPU acceleration",
    icon: "chip" as PixelIconName,
    color: "purple",
    body: "On Snapdragon devices, Vulkan runs on Mesa's Turnip driver and OpenGL runs on Zink, so Firefox, WebGL, games and 3D tools use the real GPU instead of software rendering.",
  },
  {
    title: "External display and trackpad",
    icon: "monitor" as PixelIconName,
    color: "red",
    body: "Plug the phone into a monitor or TV and the Linux desktop moves to the big screen while the phone becomes a trackpad, much like a desktop mode, on any Android device.",
  },
  {
    title: "Sound, keyboards and mice",
    icon: "keyboard" as PixelIconName,
    color: "cyan",
    body: "PipeWire plays audio through Android's AAudio, physical keyboards and mice work with the usual shortcuts, and the Android keyboard can type straight into Linux apps.",
  },
];

const FACTS = [
  { value: "0", label: "root access needed" },
  { value: "1", label: "APK, nothing else to install" },
  { value: "arm64", label: "Android 7 or newer" },
  { value: "Free", label: "and open source" },
];

const STEP_COLORS = ["green", "blue", "yellow", "purple"];

const STEPS = [
  {
    title: "Arch Linux ARM in app storage",
    body: "On first launch the app extracts an Arch Linux ARM64 filesystem into its private data folder. It is a regular Arch system: pacman, the official repositories and the AUR all work.",
  },
  {
    title: "proot instead of chroot",
    body: "A real chroot needs root. proot gives the same view of the filesystem by intercepting system calls with ptrace, so Linux programs see /usr, /etc and /home as if they ran on a normal PC, while Android's own Linux kernel does the actual work.",
  },
  {
    title: "A compositor in the Android activity",
    body: "Linux desktops need a display server. Local Desktop ships its own Wayland compositor inside the Android app, and Xfce (or KDE, or any other Wayland desktop) connects to it as a normal Wayland client.",
  },
  {
    title: "Android input and audio bridged in",
    body: "Touch, mouse and keyboard events are translated into Wayland input, and a small PipeWire sink sends Linux audio to AAudio, so the desktop behaves like an ordinary Android app.",
  },
];

const USES = [
  "Write and run code with Visual Studio Code, Neovim, Python, Node.js, Rust or Go, directly on a tablet.",
  "Use full desktop Firefox or Chromium with extensions and developer tools, instead of a mobile browser.",
  "Edit images in GIMP, write documents in LibreOffice, or manage files with a real desktop file manager.",
  "Run local web servers, databases and command line tools to test projects without a laptop.",
  "Turn an old phone and a monitor into a small Linux computer for learning or light work.",
];

const FAQ = [
  {
    q: "Is Local Desktop free?",
    a: "Yes. The app is free, and its source code is published on GitHub under an open-source license. You can build the APK yourself.",
  },
  {
    q: "Which devices are supported?",
    a: "Any 64-bit ARM (arm64) Android device running Android 7.0 or newer. The Linux system and its apps need a few gigabytes of free storage. GPU acceleration currently needs a Qualcomm Adreno 6xx or newer GPU.",
  },
  {
    q: "Is it a virtual machine?",
    a: "No. There is no emulator and no second kernel. Linux programs run as normal Android processes on the phone's own kernel, which is why they start quickly and use little memory compared with a virtual machine.",
  },
  {
    q: "How is it different from Termux with a VNC or X11 viewer?",
    a: "Those setups combine several apps and send the screen through VNC or X11. Local Desktop is a single app with a built-in Wayland compositor, so setup is one tap and the desktop draws directly to the screen.",
  },
  {
    q: "Can it break my phone?",
    a: "No. Everything lives inside the app's private storage and runs with normal app permissions. Uninstalling the app removes the Linux system completely.",
  },
  {
    q: "Why does the app close in the background on Android 12 and newer?",
    a: "Android's phantom process killer stops apps that start many child processes. The Getting started guide explains how to turn it off on Samsung and other devices.",
  },
];

const GUIDES = [
  { to: "/docs/user/getting-started", title: "Getting started", body: "What you need, the first install, and how to keep Android from closing the desktop." },
  { to: "/docs/user/installing-apps", title: "Installing apps", body: "Find, install, update and remove apps with pacman, and build community packages from the AUR." },
  { to: "/docs/user/creating-a-normal-user", title: "Creating a normal user", body: "Set up your own account with sudo instead of working as root." },
  { to: "/docs/user/changing-the-desktop-environment", title: "Changing the desktop environment", body: "Replace Xfce with KDE Plasma or another Wayland desktop environment." },
  { to: "/docs/user/using-an-external-display", title: "Using an external display", body: "Use a monitor with the phone as a trackpad, and every gesture it supports." },
  { to: "/docs/developer/understanding-the-architecture", title: "Understanding the architecture", body: "A deeper tour of proot, Wayland and the Rust code behind the app." },
];

export default function Home(): ReactNode {
  const downloadUrl = config.customFields.downloadUrl as string;
  const repositoryUrl = config.customFields.repositoryUrl as string;

  return (
    <Layout title="Linux desktop on Android, without root" description={DESCRIPTION}>
      <Head>
        <meta property="og:type" content="website" />
        <meta property="og:url" content="https://localdesktop.github.io/" />
        <script type="application/ld+json">
          {JSON.stringify({
            "@context": "https://schema.org",
            "@type": "SoftwareApplication",
            name: "Local Desktop",
            applicationCategory: "DeveloperApplication",
            operatingSystem: "Android",
            description: DESCRIPTION,
            url: "https://localdesktop.github.io/",
            downloadUrl,
            codeRepository: repositoryUrl,
            license: "https://github.com/localdesktop/localdesktop.github.io/blob/main/LICENSE",
            offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
          })}
        </script>
        <script type="application/ld+json">
          {JSON.stringify({
            "@context": "https://schema.org",
            "@type": "FAQPage",
            mainEntity: FAQ.map(({ q, a }) => ({
              "@type": "Question",
              name: q,
              acceptedAnswer: { "@type": "Answer", text: a },
            })),
          })}
        </script>
      </Head>

      <header className={styles.hero}>
        <div className={`container ${styles.heroGrid}`}>
          <div className={styles.heroText}>
            <p className={styles.chip}>Free &middot; Open source &middot; No root</p>
            <Heading as="h1" className={styles.headline}>
              Run a real Linux desktop on <span className={styles.accent}>Android.</span>
            </Heading>
            <p className={styles.lead}>
              Local Desktop turns an Android phone or tablet into a Linux computer. It installs Arch Linux ARM
              with the Xfce desktop and shows it on your screen through its own Wayland compositor. You get
              desktop Firefox, VS Code, GIMP, LibreOffice and the whole Arch package collection. It needs no root,
              no extra apps and no computer to set up.
            </p>
            <div className={styles.actions}>
              <Link className="button button--primary button--lg" to={downloadUrl}>
                <PixelIcon name="download" size={2} />
                Download the APK
              </Link>
              <Link className="button button--secondary button--lg" to="/docs/user/getting-started">
                <PixelIcon name="book" size={2} />
                Read the manual
              </Link>
            </div>
          </div>
          <div className={styles.stage}>
            <span className={`${styles.cloud} ${styles.cloudOne}`} />
            <span className={`${styles.cloud} ${styles.cloudTwo}`} />
            <VoxelScene className={styles.scene} />
          </div>
        </div>
      </header>

      <NewsTicker />

      <main className={styles.home}>
        <div className="container">
          <ul className={styles.facts}>
            {FACTS.map((f) => (
              <li key={f.label}>
                <strong>{f.value}</strong>
                <span>{f.label}</span>
              </li>
            ))}
          </ul>

          <section className={styles.section}>
            <p className="ld-label">Why Local Desktop</p>
            <Heading as="h2">A desktop in your pocket</Heading>
            <p className={styles.intro}>
              Phones and tablets now have more memory and faster processors than many laptops from a few years
              ago, and more of them connect to keyboards and monitors. What they lack is desktop software. Local
              Desktop fills that gap with an ordinary Linux distribution, so the tools you already know work the
              same way they do on a PC.
            </p>
            <div className={styles.features}>
              {FEATURES.map((f) => (
                <article key={f.title} className={`ld-panel ld-${f.color} ${styles.feature}`}>
                  <span className="ld-tile">
                    <PixelIcon name={f.icon} color="#08080a" />
                  </span>
                  <Heading as="h3">{f.title}</Heading>
                  <p>{f.body}</p>
                </article>
              ))}
            </div>
          </section>

          <section className={styles.section}>
            <p className="ld-label">Under the hood</p>
            <Heading as="h2">How it works</Heading>
            <p className={styles.intro}>
              Android already runs on the Linux kernel, but it has a different filesystem, different libraries and
              a different graphics stack. Local Desktop adds the missing pieces in four steps.
            </p>
            <ol className={styles.steps}>
              {STEPS.map((s, i) => (
                <li key={s.title} className={`ld-panel ld-${STEP_COLORS[i]}`}>
                  <span className={`ld-tile ${styles.stepNumber}`}>{i + 1}</span>
                  <Heading as="h3">{s.title}</Heading>
                  <p>{s.body}</p>
                </li>
              ))}
            </ol>
            <p className={styles.note}>
              The app itself is written in Rust and runs as native code. The{" "}
              <Link to="/docs/developer/understanding-the-architecture">developer manual</Link> covers each part in
              detail, and the code is on <Link to={repositoryUrl}>GitHub</Link>.
            </p>
          </section>

          <section className={`${styles.section} ${styles.split}`}>
            <div>
              <p className="ld-label">Use cases</p>
              <Heading as="h2">What you can do with it</Heading>
              <ul className={styles.uses}>
                {USES.map((u) => (
                  <li key={u}>
                    <PixelIcon name="arrow" size={2} color="var(--ld-green)" />
                    <span>{u}</span>
                  </li>
                ))}
              </ul>
            </div>
            <div className={`ld-panel ${styles.terminal}`}>
              <div className={styles.terminalBar}>
                <span />
                <span />
                <span />
                <b>root@localdesktop</b>
              </div>
              <pre>
                <span className={styles.prompt}>#</span> pacman -Syu libreoffice-fresh{"\n"}
                <span className={styles.dim}>resolving dependencies...</span>
                {"\n"}
                <span className={styles.dim}>:: Proceed with installation? [Y/n]</span> y{"\n"}
                <span className={styles.ok}>installing libreoffice-fresh...</span>
                {"\n"}
                <span className={styles.prompt}>#</span> yay -S visual-studio-code-bin{"\n"}
                <span className={styles.prompt}>#</span> <span className={styles.cursor} />
              </pre>
              <p>
                Installing software works like on any Arch system. See{" "}
                <Link to="/docs/user/installing-apps">Installing apps</Link>, and the{" "}
                <Link to="/docs/user/app-compatibility/firefox">app guides</Link> for tested apps and the tweaks
                they need.
              </p>
            </div>
          </section>

          <section className={styles.section}>
            <p className="ld-label">Read next</p>
            <Heading as="h2">Guides</Heading>
            <div className={styles.guides}>
              {GUIDES.map((g) => (
                <Link key={g.to} to={g.to} className={`ld-panel ${styles.guide}`}>
                  <Heading as="h3">{g.title}</Heading>
                  <p>{g.body}</p>
                  <span className={styles.more}>Read &rarr;</span>
                </Link>
              ))}
            </div>
          </section>

          <section className={styles.section}>
            <p className="ld-label">FAQ</p>
            <Heading as="h2">Frequently asked questions</Heading>
            <div className={styles.faq}>
              {FAQ.map(({ q, a }) => (
                <details key={q} className="ld-panel">
                  <summary>{q}</summary>
                  <p>{a}</p>
                </details>
              ))}
            </div>
          </section>

          <section className={`ld-panel ${styles.follow}`}>
            <span className={`ld-tile ld-red ${styles.followTile}`}>
              <PixelIcon name="bear" color="#08080a" />
            </span>
            <div>
              <Heading as="h2">Follow the project</Heading>
              <p>
                Local Desktop is built in the open by <Link to="/about">a small team of volunteers</Link>. Release
                notes, deep dives and community milestones are published in the <Link to="/blog">news</Link>. Bug
                reports and feature requests go to <Link to={`${repositoryUrl}/issues`}>GitHub issues</Link>, and
                other questions can be sent through the <Link to="/contact">contact page</Link>.
              </p>
              <p>
                Want a break? <a href="/bear-war/">Bear War</a> is a small real-time strategy game made by the same
                team. It runs in the browser and works offline.
              </p>
            </div>
            <div className={styles.followActions}>
              <Link className="button button--secondary" to={repositoryUrl}>
                <PixelIcon name="star" size={2} />
                Star on GitHub
              </Link>
              <Link className="button button--outline" to="/support-us">
                <PixelIcon name="heart" size={2} />
                Support us
              </Link>
            </div>
          </section>
        </div>
      </main>
    </Layout>
  );
}
