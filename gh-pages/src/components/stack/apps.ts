type App = {
  title: string;
  src?: string;
  alt?: string;
  at?: string;
  shape: string;
  fill: string;
  mark: string;
  stroke: string;
};

const SQUARE = "M4 6h38v34h-38z";

export const APPS: Record<string, App> = {
  terminal: { title: "Terminal", shape: SQUARE, fill: "#1b2226", mark: "M12 17l7 6l-7 6M24 30h9", stroke: "#fff" },
  firefox: {
    title: "Firefox",
    src: "/img/windows/firefox.webp",
    alt: "The Wikipedia article about polar bears in Firefox",
    at: "0 0",
    shape: "M23 3a20 20 0 1 0 .1 0z",
    fill: "#ff9a3d",
    mark: "M33 17a12 12 0 1 1 -17 -3",
    stroke: "#6a1b8f",
  },
  office: {
    title: "LibreOffice",
    src: "/img/windows/office.webp",
    alt: "A travel plan open in LibreOffice Writer",
    at: "50% 0",
    shape: "M8 3h21l9 9v31h-30z",
    fill: "#fff",
    mark: "M15 18h16M15 26h16M15 34h9",
    stroke: "#1f7a3b",
  },
  gimp: {
    title: "GIMP",
    src: "/img/windows/gimp.webp",
    alt: "GIMP editing a photo of a polar bear",
    at: "50% 46%",
    shape: SQUARE,
    fill: "#c9b79a",
    mark: "M12 32l16 -18l6 6l-16 14zM10 13h8",
    stroke: "#4a3818",
  },
  mpv: {
    title: "mpv",
    src: "/img/windows/mpv.webp",
    alt: "mpv playing a Mandelbrot zoom",
    at: "50% 100%",
    shape: "M23 3a20 20 0 1 0 .1 0z",
    fill: "#d9a8f0",
    mark: "M18 14l14 9l-14 9z",
    stroke: "#4b1468",
  },
  code: {
    title: "VS Code",
    src: "/img/windows/code.webp",
    alt: "Visual Studio Code on its welcome page",
    at: "50% 0",
    shape: SQUARE,
    fill: "#8cc8ff",
    mark: "M17 15l-8 8l8 8M29 15l8 8l-8 8",
    stroke: "#0a3f73",
  },
};

export const PACKAGES: Record<string, string> = {
  firefox: "firefox",
  gimp: "gimp",
  "libreoffice-fresh": "office",
  mpv: "mpv",
  "visual-studio-code-bin": "code",
};

export const FETCH = [
  "      /\\        \tyou@localdesktop",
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
  ls: "Desktop  Documents  Downloads  Pictures",
};
