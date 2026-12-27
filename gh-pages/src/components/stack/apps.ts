import type { CSSProperties } from "react";

type App = {
  name: string;
  title?: string;
  menus: string[];
  alt?: string;
  at?: string;
  look?: CSSProperties;
};

export const APPS: Record<string, App> = {
  files: {
    name: "Files",
    menus: ["File", "Edit", "View", "Go"],
    alt: "The home folder in Files",
  },
  firefox: {
    name: "Firefox",
    title: "Polar bear - Wikipedia",
    menus: ["File", "Edit", "View", "History", "Bookmarks", "Profiles", "Tools", "Help"],
    alt: "The Wikipedia article about polar bears in Firefox",
    look: { background: "#dddad6" },
  },
  gimp: {
    name: "GIMP",
    title: "Mountains.jpg - GIMP",
    menus: ["File", "Edit", "Select", "View", "Image", "Layer", "Colors", "Tools", "Filters", "Help"],
    alt: "GIMP editing a picture of mountains",
    at: "50% 46%",
  },
  office: {
    name: "LibreOffice Writer",
    title: "Trip.odt - LibreOffice Writer",
    menus: ["File", "Edit", "View", "Insert", "Format", "Styles", "Table", "Form", "Tools", "Help"],
    alt: "A travel plan open in LibreOffice Writer",
  },
  mpv: {
    name: "mpv Media Player",
    title: "Sunrise.mp4 - mpv",
    menus: ["Edit", "View"],
    alt: "mpv playing a sunrise",
    at: "50% 100%",
  },
  code: {
    name: "RS Code",
    title: "File   Edit   Selection   View   Go   Run   …",
    menus: ["Edit", "View"],
    alt: "The source code of Local Desktop in RS Code",
    look: { background: "url(/img/dock/code.svg) 11px 9px / 18px no-repeat #191a1b", color: "#ccc" },
  },
  settings: {
    name: "Settings",
    menus: [],
    alt: "The settings of Local Desktop",
  },
  terminal: {
    name: "Terminal",
    title: "you@localhost:~",
    menus: ["Tab", "Edit", "View"],
    look: { background: "#18191b", color: "#fff" },
  },
};

export const PACKAGES: Record<string, string> = {
  firefox: "firefox",
  gimp: "gimp",
  "libreoffice-fresh": "office",
  mpv: "mpv",
  rscode: "code",
};

export const FETCH = [
  "      /\\        \tyou@localhost",
  "     /  \\       \tOS\t: Arch Linux ARM aarch64",
  "    /    \\      \tHost\t: Google Pixel 9",
  "   /      \\     \tKernel\t: Linux 6.1.99-android14",
  "  /   ,,   \\    \tPackages\t: 536 (pacman)",
  " /   |  |   \\   \tDE\t: LocalDesktop",
  "/_-''    ''-_\\  \tMemory\t: 3.10 GiB / 11.28 GiB",
];

export const ANSWERS: Record<string, string> = {
  "uname -m": "aarch64",
  uname: "Linux",
  whoami: "you",
  ls: "Desktop  Documents  Downloads  Music  Pictures  Public  Templates  Videos",
};
