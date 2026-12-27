import { themes as prismThemes } from "prism-react-renderer";
import type { Config, PluginModule } from "@docusaurus/types";
import type * as Preset from "@docusaurus/preset-classic";
import type { LoadedContent, PropSidebarItem } from "@docusaurus/plugin-content-docs";
import type { BlogContent } from "@docusaurus/plugin-content-blog";

// This runs in Node.js - Don't use client-side code here (browser APIs, JSX...)

const downloadUrl = "https://github.com/localdesktop/localdesktop.github.io/releases";
const repositoryUrl = "https://github.com/localdesktop/localdesktop.github.io";
const isProd = process.env.NODE_ENV === "production";

const homeData: PluginModule = () => ({
  name: "home-data",
  async allContentLoaded({ allContent, actions }) {
    const docs = allContent["docusaurus-plugin-content-docs"]!.default as LoadedContent;
    const blog = allContent["docusaurus-plugin-content-blog"]!.default as BlogContent;
    const { docs: pages, sidebars } = docs.loadedVersions[0];
    const items = (list: (typeof sidebars)[string]): PropSidebarItem[] =>
      list.flatMap((item): PropSidebarItem[] => {
        if (item.type === "category")
          return [{ type: "category", label: item.label, items: items(item.items), collapsible: false, collapsed: false }];
        const page = item.type === "doc" && pages.find(({ id }) => id === item.id);
        return page ? [{ type: "link", label: page.title, href: page.permalink }] : [];
      });
    actions.setGlobalData({
      user: items(sidebars.userSidebar),
      developer: items(sidebars.developerSidebar),
      posts: blog.blogPosts
        .slice(0, 4)
        .map(({ metadata: { title, date, permalink, description } }) => ({ title, date, permalink, description })),
    });
  },
});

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
  onBrokenAnchors: "throw",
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
          sidebarCollapsible: false,
          breadcrumbs: false,
          // Please change this to your repo.
          // Remove this to remove the "edit this page" links.
          editUrl:
            "https://github.com/localdesktop/localdesktop.github.io/tree/main/gh-pages/",
        },
        blog: {
          blogTitle: "News",
          blogDescription: "Releases, new features and stories from the people who build Local Desktop.",
          blogSidebarCount: 0,
          postsPerPage: "ALL",
          archiveBasePath: null,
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
          ],
          filename: "sitemap.xml",
        },
      } satisfies Preset.Options,
    ],
  ],

  scripts: [],
  clientModules: [
    "@fontsource/michroma/latin-400.css",
    "@fontsource-variable/saira/wght.css",
    "./src/client/embedded.ts",
  ].map((path) => require.resolve(path)),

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
    colorMode: {
      defaultMode: "light",
      disableSwitch: true,
      respectPrefersColorScheme: false,
    },
    prism: {
      theme: prismThemes.nightOwl,
    },
    mermaid: {
      theme: { light: "neutral" },
    },
  } satisfies Preset.ThemeConfig,

  plugins: [
    homeData,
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
          { from: ["/blog/page/2", "/blog/archive"], to: "/blog" },
          { from: "/docs/user/1-getting-started", to: "/docs/user/getting-started" },
          { from: "/docs/user/2-creating-a-non-root-user", to: "/docs/user/changing-settings#account" },
          { from: "/docs/user/creating-a-non-root-user", to: "/docs/user/changing-settings#account" },
          { from: "/docs/user/3-custom-de", to: "/docs/user/choosing-a-desktop" },
          { from: "/docs/user/custom-de", to: "/docs/user/choosing-a-desktop" },
          { from: "/docs/user/creating-a-normal-user", to: "/docs/user/changing-settings#account" },
          { from: "/docs/user/changing-the-desktop-environment", to: "/docs/user/choosing-a-desktop" },
          { from: "/docs/user/4-configurations", to: "/docs/user/changing-settings" },
          { from: "/docs/user/configurations", to: "/docs/user/changing-settings" },
          { from: "/docs/user/5-android-storage", to: "/docs/user/sharing-files-with-android" },
          { from: "/docs/user/android-storage", to: "/docs/user/sharing-files-with-android" },
          { from: "/docs/user/6-physical-keyboard-shortcuts", to: "/docs/user/using-a-physical-keyboard" },
          { from: "/docs/user/physical-keyboard-shortcuts", to: "/docs/user/using-a-physical-keyboard" },
          { from: "/docs/user/7-gpu-acceleration", to: "/docs/user/using-the-hardware#gpu" },
          { from: "/docs/user/gpu-acceleration", to: "/docs/user/using-the-hardware#gpu" },
          { from: "/docs/user/8-external-display", to: "/docs/user/using-an-external-display" },
          { from: "/docs/user/external-display", to: "/docs/user/using-an-external-display" },
          { from: "/docs/developer/1-how-to-build", to: "/docs/developer/building-the-app" },
          { from: "/docs/developer/how-to-build", to: "/docs/developer/building-the-app" },
          { from: "/docs/developer/2-build-for-unofficially-supported-platform", to: "/docs/developer/building-the-app#other-platforms" },
          { from: "/docs/developer/build-for-unofficially-supported-platform", to: "/docs/developer/building-the-app#other-platforms" },
          { from: "/docs/developer/3-how-to-logcat", to: "/docs/developer/reading-the-logs" },
          { from: "/docs/developer/how-to-logcat", to: "/docs/developer/reading-the-logs" },
          { from: "/docs/developer/4-how-to-dev", to: "/docs/developer/running-and-debugging" },
          { from: "/docs/developer/how-to-dev", to: "/docs/developer/running-and-debugging" },
          { from: "/docs/developer/5-how-it-works", to: "/docs/developer/understanding-the-architecture" },
          { from: "/docs/developer/how-it-works", to: "/docs/developer/understanding-the-architecture" },
          { from: "/docs/developer/6-how-to-read-the-code", to: "/docs/developer/understanding-the-architecture#where-to-look" },
          { from: "/docs/developer/how-to-read-the-code", to: "/docs/developer/understanding-the-architecture#where-to-look" },
          { from: "/docs/developer/7-patches", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/patches", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/patching-dependencies", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/8-pipewire-standalone-aaudio-poc", to: "/docs/developer/inside/bridging-sound-and-camera" },
          { from: "/docs/developer/pipewire-standalone-aaudio-poc", to: "/docs/developer/inside/bridging-sound-and-camera" },
          { from: "/docs/developer/bug-cheat-sheet/egl-context", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/bug-cheat-sheet/xkb-error", to: "/docs/developer/inside/drawing-the-desktop" },
          { from: "/docs/developer/9-offline-documentation", to: "/docs/developer/writing-the-manuals" },
          { from: "/docs/developer/offline-documentation", to: "/docs/developer/writing-the-manuals" },
          { from: "/docs/developer/maintainer-tools", to: "/docs/developer/running-and-debugging#device-tools" },
          { from: "/docs/user/app-compatibility/vs-code-in-rust", to: "/docs/user/choosing-apps#rs-code" },
          { from: "/docs/user/app-compatibility/media-players", to: "/docs/user/choosing-apps#mpv-and-vlc" },
          { from: "/docs/user/app-compatibility/developer-tools", to: "/docs/user/choosing-apps#programming-languages" },
          { from: "/docs/user/app-compatibility/firefox", to: "/docs/user/choosing-apps#firefox" },
          { from: "/docs/user/app-compatibility/chromium", to: "/docs/user/choosing-apps#chromium" },
          { from: "/docs/user/app-compatibility/visual-studio-code", to: "/docs/user/choosing-apps#visual-studio-code" },
          { from: "/docs/user/app-compatibility/antigravity", to: "/docs/user/choosing-apps#antigravity" },
          { from: "/docs/user/app-compatibility/artcraft", to: "/docs/user/choosing-apps#artcraft" },
          { from: "/docs/user/app-compatibility/gimp", to: "/docs/user/choosing-apps#gimp" },
          { from: "/docs/user/app-compatibility/libreoffice", to: "/docs/user/choosing-apps#libreoffice" },
          { from: "/docs/user/using-the-gpu", to: "/docs/user/using-the-hardware#gpu" },
          { from: "/docs/user/local-desktop-pantheon", to: "/docs/user/choosing-a-desktop#elementary-os" },
          { from: "/docs/developer", to: "/docs/developer/building-the-app" },
          { from: "/docs/developer/porting-to-other-platforms", to: "/docs/developer/building-the-app#other-platforms" },
          { from: "/docs/developer/using-the-maintainer-tools", to: "/docs/developer/running-and-debugging#device-tools" },
          { from: "/docs/developer/reading-the-code", to: "/docs/developer/understanding-the-architecture#where-to-look" },
          { from: "/docs/developer/bridging-sound-to-android", to: "/docs/developer/inside/bridging-sound-and-camera" },
          { from: "/docs/developer/building-the-offline-manuals", to: "/docs/developer/writing-the-manuals" },
          { from: "/docs/developer/bug-cheat-sheet/android-debug", to: "/docs/developer/running-and-debugging#when-f5-fails" },
          { from: "/docs/developer/bug-cheat-sheet/random-crashes", to: "/docs/developer/reading-the-logs#when-the-app-closes-by-itself" },
          { from: "/docs/developer/bug-cheat-sheet/device-unsupported", to: "/docs/user/troubleshooting#this-device-cant-run-linux" },
          { from: "/docs/developer/bug-cheat-sheet/pacman-progress", to: "/docs/developer/inside/setting-up-linux" },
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
