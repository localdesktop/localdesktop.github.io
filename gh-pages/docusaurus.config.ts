import { themes as prismThemes } from "prism-react-renderer";
import type { Config } from "@docusaurus/types";
import type * as Preset from "@docusaurus/preset-classic";

// This runs in Node.js - Don't use client-side code here (browser APIs, JSX...)

const downloadUrl = "https://github.com/localdesktop/localdesktop.github.io/releases";
const repositoryUrl = "https://github.com/localdesktop/localdesktop.github.io";
const isProd = process.env.NODE_ENV === "production";

const config: Config = {
  title: "Local Desktop | Linux on Android",
  tagline:
    "Local Desktop helps you run a desktop Linux environment on your Android device.",
  favicon: "img/favicon.ico",

  // Set the production url of your site here
  url: "https://localdesktop.github.io",
  // Set the /<baseUrl>/ pathname under which your site is served
  // For GitHub pages deployment, it is often '/<projectName>/'
  baseUrl: "/",
  trailingSlash: true,

  // GitHub pages deployment config.
  // If you aren't using GitHub pages, you don't need these.
  organizationName: "localdesktop",
  projectName: "localdesktop.github.io",

  onBrokenLinks: "throw",
  onBrokenMarkdownLinks: "warn",

  // Even if you don't use internationalization, you can use this field to set
  // useful metadata like html lang. For example, if your site is Chinese, you
  // may want to replace "en" with "zh-Hans".
  i18n: {
    defaultLocale: "en",
    locales: ["en"],
  },

  presets: [
    [
      "classic",
      {
        docs: {
          sidebarPath: "./sidebars.ts",
          // Please change this to your repo.
          // Remove this to remove the "edit this page" links.
          editUrl:
            "https://github.com/localdesktop/localdesktop.github.io/tree/main/gh-pages/",
        },
        blog: {
          showReadingTime: true,
          feedOptions: {
            type: ["rss", "atom", "json"],
            xslt: true,
          },
          // Please change this to your repo.
          // Remove this to remove the "edit this page" links.
          editUrl:
            "https://github.com/localdesktop/localdesktop.github.io/tree/main/gh-pages/",
          // Useful options to enforce blogging best practices
          onInlineTags: "warn",
          onInlineAuthors: "warn",
          onUntruncatedBlogPosts: "warn",
        },
        theme: {
          customCss: "./src/css/custom.css",
        },
        sitemap: {
          changefreq: "always",
          priority: 0.5,
          ignorePatterns: [
            "/blog/archive",
            "/blog/archive/**",
            "/blog/authors",
            "/blog/authors/**",
            "/blog/tags",
            "/blog/tags/**",
            "/blog/2025/07/08/thank-you-for-100-github-stars/**",
            "/blog/2026/04/07/thank-you-new-contributors/**",
            "/docs/developer/bug-cheat-sheet/android-debug/**",
            "/docs/developer/bug-cheat-sheet/pacman-progress/**",
          ],
          filename: "sitemap.xml",
        },
      } satisfies Preset.Options,
    ],
  ],

  scripts: [],
  clientModules: ["./src/client/embedded.ts"],

  themeConfig: {
    // Replace with your project's social card
    image: "img/logo.png",
    metadata: [
      {
        name: "keywords",
        content:
          "linux on android, android desktop environment, mobile linux, android virtualization, linux desktop mobile, android linux app, desktop environment android, run linux android, mobile desktop, android terminal, linux mobile app",
      },
    ],
    navbar: {
      title: "Local Desktop",
      logo: {
        alt: "Local Desktop Logo",
        src: "img/logo.png",
      },
      items: [
        {
          type: "docSidebar",
          sidebarId: "userSidebar",
          position: "left",
          label: "User Manual",
          className: "ld-nav-icon ld-nav-manual",
        },
        {
          type: "docSidebar",
          sidebarId: "developerSidebar",
          position: "left",
          label: "Developer Manual",
          className: "ld-nav-icon ld-nav-code",
        },
        { to: "/blog", label: "News", position: "left", className: "ld-nav-icon ld-nav-news" },
        { to: "/support-us", label: "Support us", position: "left", className: "ld-nav-icon ld-nav-heart" },
        {
          href: repositoryUrl,
          label: "GitHub",
          position: "right",
          className: "ld-nav-icon ld-nav-github",
        },
        {
          href: downloadUrl,
          label: "Download",
          position: "right",
          className: "ld-nav-download",
        },
      ],
    },
    footer: {
      links: [
        {
          title: "Get started",
          items: [
            { label: "Download the APK", href: downloadUrl },
            { label: "Getting started", to: "/docs/user/getting-started" },
            { label: "Installing apps", to: "/docs/user/installing-apps" },
            { label: "Troubleshooting", to: "/docs/user/troubleshooting" },
          ],
        },
        {
          title: "Learn",
          items: [
            { label: "User manual", to: "/docs/user/getting-started" },
            { label: "Developer manual", to: "/docs/developer/building-the-app" },
            { label: "How it works", to: "/docs/developer/understanding-the-architecture" },
            { label: "News", to: "/blog" },
          ],
        },
        {
          title: "Project",
          items: [
            { label: "GitHub", href: repositoryUrl },
            { label: "Report a bug", href: `${repositoryUrl}/issues` },
            { label: "Support us", to: "/support-us" },
            { label: "About", to: "/about" },
            { label: "Privacy", to: "/privacy" },
          ],
        },
      ],
      copyright: `Copyright © ${new Date().getFullYear()} Local Desktop. Free and open source.`,
    },
    colorMode: {
      defaultMode: "dark",
      disableSwitch: true,
      respectPrefersColorScheme: false,
    },
    prism: {
      theme: prismThemes.nightOwl,
    },
    mermaid: {
      theme: { light: "neutral", dark: "dark" },
    },
  } satisfies Preset.ThemeConfig,

  plugins: [
    ...(isProd
      ? [
          [
            "@docusaurus/plugin-google-gtag",
            { trackingID: "G-0NQ9P761VB" },
          ] as const,
        ]
      : []),
    [
      "@gracefullight/docusaurus-plugin-microsoft-clarity",
      { projectId: "r0gcnlvoyw" },
    ],
    [
      "@docusaurus/plugin-client-redirects",
      {
        redirects: [
          { from: "/docs/user/1-getting-started", to: "/docs/user/getting-started" },
          { from: "/docs/user/2-creating-a-non-root-user", to: "/docs/user/changing-settings#account" },
          { from: "/docs/user/creating-a-non-root-user", to: "/docs/user/changing-settings#account" },
          { from: "/docs/user/3-custom-de", to: "/docs/user/changing-settings#choose-another-desktop" },
          { from: "/docs/user/custom-de", to: "/docs/user/changing-settings#choose-another-desktop" },
          { from: "/docs/user/creating-a-normal-user", to: "/docs/user/changing-settings#account" },
          { from: "/docs/user/changing-the-desktop-environment", to: "/docs/user/changing-settings#choose-another-desktop" },
          { from: "/docs/user/4-configurations", to: "/docs/user/changing-settings" },
          { from: "/docs/user/configurations", to: "/docs/user/changing-settings" },
          { from: "/docs/user/5-android-storage", to: "/docs/user/sharing-files-with-android" },
          { from: "/docs/user/android-storage", to: "/docs/user/sharing-files-with-android" },
          { from: "/docs/user/6-physical-keyboard-shortcuts", to: "/docs/user/using-a-physical-keyboard" },
          { from: "/docs/user/physical-keyboard-shortcuts", to: "/docs/user/using-a-physical-keyboard" },
          { from: "/docs/user/7-gpu-acceleration", to: "/docs/user/using-the-gpu" },
          { from: "/docs/user/gpu-acceleration", to: "/docs/user/using-the-gpu" },
          { from: "/docs/user/8-external-display", to: "/docs/user/using-an-external-display" },
          { from: "/docs/user/external-display", to: "/docs/user/using-an-external-display" },
          { from: "/docs/developer/1-how-to-build", to: "/docs/developer/building-the-app" },
          { from: "/docs/developer/how-to-build", to: "/docs/developer/building-the-app" },
          { from: "/docs/developer/2-build-for-unofficially-supported-platform", to: "/docs/developer/porting-to-other-platforms" },
          { from: "/docs/developer/build-for-unofficially-supported-platform", to: "/docs/developer/porting-to-other-platforms" },
          { from: "/docs/developer/3-how-to-logcat", to: "/docs/developer/reading-the-logs" },
          { from: "/docs/developer/how-to-logcat", to: "/docs/developer/reading-the-logs" },
          { from: "/docs/developer/4-how-to-dev", to: "/docs/developer/running-and-debugging" },
          { from: "/docs/developer/how-to-dev", to: "/docs/developer/running-and-debugging" },
          { from: "/docs/developer/5-how-it-works", to: "/docs/developer/understanding-the-architecture" },
          { from: "/docs/developer/how-it-works", to: "/docs/developer/understanding-the-architecture" },
          { from: "/docs/developer/6-how-to-read-the-code", to: "/docs/developer/reading-the-code" },
          { from: "/docs/developer/how-to-read-the-code", to: "/docs/developer/reading-the-code" },
          { from: "/docs/developer/7-patches", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/patches", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/patching-dependencies", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/8-pipewire-standalone-aaudio-poc", to: "/docs/developer/bridging-sound-to-android" },
          { from: "/docs/developer/pipewire-standalone-aaudio-poc", to: "/docs/developer/bridging-sound-to-android" },
          { from: "/docs/developer/bug-cheat-sheet/egl-context", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/bug-cheat-sheet/xkb-error", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/9-offline-documentation", to: "/docs/developer/building-the-offline-manuals" },
          { from: "/docs/developer/offline-documentation", to: "/docs/developer/building-the-offline-manuals" },
          { from: "/docs/developer/maintainer-tools", to: "/docs/developer/using-the-maintainer-tools" },
        ],
      },
    ],
  ],

  markdown: {
    mermaid: true,
  },

  themes: ["@docusaurus/theme-mermaid"],

  customFields: {
    downloadUrl,
    repositoryUrl,
    emailCollectForm: "https://forms.gle/UDrYH9xwhznT2u8Y9",
  },
};

export default config;
