import { BEAR } from "../bear";

export const SEARCH = "M10.500 5a5.500 5.500 0 1 0 .1 0zM15 15l5 5";
const APPS: [name: string, fill: string, d: string][] = [
  ["Phone", "#1c9a55", "M7 4h3l1.500 4l-2 1.500a11 11 0 0 0 5 5l1.500 -2l4 1.500v3a2 2 0 0 1 -2 2a15 15 0 0 1 -13 -13a2 2 0 0 1 2 -2z"],
  ["Messages", "#2c6be0", "M4 5h16v11h-9l-5 4v-4h-2z"],
  ["Browser", "#e2851b", "M12 4a8 8 0 1 0 .1 0zM4 12h16M12 4q-7 8 0 16M12 4q7 8 0 16"],
  ["Camera", "#3f4856", "M4 8h4l1.500 -2.500h5l1.500 2.500h4v11h-16zM12 10a3.500 3.500 0 1 0 .1 0z"],
  ["Mail", "#d9443a", "M3.500 6h17v12h-17zM3.500 7l8.500 6l8.500 -6"],
  ["Calendar", "#2c6be0", "M5 6h14v14h-14zM5 10h14M9 4v4M15 4v4"],
  ["Photos", "#b9358a", "M4 5h16v14h-16zM4 16l5 -5l4 4l3 -3l4 4"],
  ["Maps", "#1c9a55", "M12 21c-4 -5 -6 -8 -6 -11a6 6 0 0 1 12 0c0 3 -2 6 -6 11zM12 8a2 2 0 1 0 .1 0z"],
  ["Clock", "#26386b", "M12 4a8 8 0 1 0 .1 0zM12 8v4.500l3 2"],
  ["Contacts", "#0f8f98", "M12 5a3.500 3.500 0 1 0 .1 0zM5 20q0 -6 7 -6t7 6"],
  ["Music", "#7447d8", "M9 17.500v-11.500l9 -2v11.500M6.500 15.500a2.300 2.300 0 1 0 .1 0zM15.500 13.500a2.300 2.300 0 1 0 .1 0z"],
  ["Videos", "#d9443a", "M9 6l9 6l-9 6z"],
  ["Files", "#e2851b", "M3 6h6l2 2h10v11h-18z"],
  ["Weather", "#2c8fd6", "M12 8a4 4 0 1 0 .1 0zM12 3v2M12 19v2M3 12h2M19 12h2M5.600 5.600l1.400 1.400M17 17l1.400 1.400M18.400 5.600l-1.400 1.400M7 17l-1.400 1.400"],
  ["Notes", "#c99a06", "M6 4h12v16h-12zM9 8.500h6M9 12h6M9 15.500h3"],
  ["Calculator", "#3f4856", "M6 4h12v16h-12zM6 9h12M10 13v.1M14 13v.1M10 16.500v.1M14 16.500v.1"],
  ["Recorder", "#d9443a", "M12 4q2.500 0 2.500 2.500v5q0 2.500 -2.500 2.500t-2.500 -2.500v-5q0 -2.500 2.500 -2.500zM6.500 11a5.500 5.500 0 0 0 11 0M12 16.500v3.500"],
  ["Home", "#0f8f98", "M4 11l8 -7l8 7v9h-16zM10 20v-6h4v6"],
  ["Settings", "#667085", "M4 8h10M18 8h2M16 6v4M4 16h2M10 16h10M8 14v4"],
];
const LOCAL_DESKTOP: (typeof APPS)[number] = ["Local Desktop", "#14201a", BEAR];
const ROUTES = [
  ["/", "files/arch"],
  ["/etc", "files/arch/etc"],
  ["/home", "files/arch/home"],
  ["/usr", "files/arch/usr"],
  ["/tmp", "files/arch/tmp"],
  ["uid 0", "uid 10234"],
];

export const FOLDER = "M4 9h14l5 6h19v23h-38z";
export const PACKAGE = "M5 14l18 -9l18 9v19l-18 9l-18 -9zM5 14l18 9l18 -9M23 23v19";

const DIRS: [name: string, height: number][] = [
  ["/usr", 60],
  ["/home", 44],
  ["/var", 36],
  ["/etc", 20],
  ["/opt", 28],
  ["/root", 14],
  ["/tmp", 10],
  ["/bin", 30],
  ["/lib", 40],
  ["/dev", 12],
  ["/proc", 12],
  ["/run", 12],
  ["/sys", 12],
  ["/boot", 18],
  ["/mnt", 8],
  ["/srv", 8],
  ["/sbin", 20],
];
const PKGS = ["glibc", "bash", "pacman", "mesa", "pipewire", "xfce4", "firefox", "libreoffice", "vscode"];
const FEW_PKGS = ["bash", "pacman", "xfce4", "firefox", "libreoffice", "vscode"];

export function phone(w: number, h: number) {
  const turned = w > h;
  const tall = (360 * Math.max(w, h)) / Math.min(w, h);
  const rows = Math.min(4, Math.floor((tall - 250) / 78));
  const icon = (i: number, y: number, [name, fill, d]: (typeof APPS)[number], label = "") => ({
    at: `translate(${57 + 82 * (i % 4)} ${y})`,
    name,
    label,
    fill,
    d,
    fit: d === BEAR ? "scale(0.066) translate(-520 -406)" : "scale(1.32) translate(-12 -12)",
  });
  const grid = [...APPS.slice(4, 3 + rows * 4), LOCAL_DESKTOP];
  return {
    turned,
    tall,
    clock: (tall - 131 - 78 * rows) / 2 + 24,
    hills: [0.36, 0.52, 0.7].map((y, i) => `M0 ${y * tall}q90 ${40 * i - 60} 180 0t180 -30V${tall}H0z`),
    icons: [
      ...APPS.slice(0, 4).map((app, i) => icon(i, tall - 48, app)),
      ...grid.map((app, i) => icon(i, tall - 184 - 78 * (rows - 1 - Math.floor(i / 4)), app, app[0])),
    ],
  };
}

export function board(w: number, h: number, narrow: boolean) {
  const routes = narrow ? [ROUTES[0], ROUTES[2], ROUTES[3], ROUTES[5]] : ROUTES;
  const [text, high, left, right, edge, dot] = narrow ? [13, 34, 66, 134, 14, 5] : [24, 54, 140, 300, 44, 9];
  const chip = narrow
    ? { left: 0.38 * w, width: 78, height: 120, fontSize: 13 }
    : { left: 0.43 * w, width: 230, height: 250, fontSize: 34 };
  const last = routes.length - 1;
  const y = (i: number) => h * 0.1 + ((h * 0.8) / last) * i;
  const pin = (i: number) => h / 2 + (i - last / 2) * ((chip.height * 0.8) / last);
  const lane = (x0: number, y0: number, x1: number, y1: number) => {
    const bend = Math.min(Math.abs(y1 - y0), Math.abs(x1 - x0) - 4);
    return `M${x0} ${y0}H${x1 - bend - (bend ? 2 : 0)}L${x1 - 2} ${y1}H${x1}`;
  };
  return {
    text,
    chip: { ...chip, top: h / 2 - chip.height / 2 },
    lanes: routes
      .map((_, i) => lane(edge + left, y(i), chip.left, pin(i)) + lane(chip.left + chip.width, pin(i), w - edge - right, y(i)))
      .join(""),
    ends: routes.flatMap(([from, to], i) => [
      { label: from, x: edge, y: y(i), w: left, h: high, dot, pin: left },
      { label: to, x: w - edge - right, y: y(i), w: right, h: high, dot, pin: 0 },
    ]),
  };
}

export function blocks(added: string[], narrow: boolean) {
  return [
    ...DIRS.slice(0, narrow ? 12 : 17).map(([name, h]) => ({ kind: "dir", name, h: narrow ? h * 0.6 : h })),
    ...(narrow ? FEW_PKGS : PKGS).map((name) => ({ kind: "pkg", name, h: narrow ? 16 : 28 })),
    ...[0, 1].map((i) =>
      added[i] ? { kind: "new", name: added[i], h: narrow ? 28 : 54 } : { kind: "slot", name: "", h: 0 },
    ),
  ];
}
