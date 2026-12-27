import { shown, type Desk } from "./desktop";

const TURN = (40 * Math.PI) / 180;
const LEAN = (58 * Math.PI) / 180;
const RISE = Math.sin(LEAN);
const SHUT = 24;
const PHONE = 46;
const BAR = 36;
const DOCK = 66;

export const FULL = { narrow: 460, wide: 600 };

const LABELS = [
  { id: "compositor", name: "Wayland compositor", way: 1, from: 0.25 },
  { id: "desktop", name: "Built-in desktop", way: -1, from: 0.29 },
  { id: "arch", name: "Arch Linux ARM", way: 1, from: 0.41 },
  { id: "proot", name: "PRoot: no root, no Termux", way: -1, from: 0.56 },
  { id: "android", name: "Android", way: 1, from: 0.71 },
] as const;

type Layer = (typeof LABELS)[number]["id"];

export const mix = (a: number, b: number, t: number) => a + (b - a) * t;
export const ease = (p: number, from: number, to: number) => {
  const t = Math.max(0, Math.min(1, (p - from) / (to - from)));
  return t * t * (3 - 2 * t);
};

export type Slot = { W: number; narrow: boolean; y: number; room: number; k: number; w: number; h: number };

export function fit(W: number, narrow: boolean, y: number, width: number, room: number): Slot {
  const [w, h] = narrow ? [374, 358] : [1216, 420];
  const fill = Math.min(width / w, room / h);
  const k = narrow && fill > 1 ? fill ** 0.6 : fill;
  const most = narrow ? [Infinity, Infinity] : [1900, 900];
  return { W, narrow, y, room, k, w: Math.min(width / k, most[0]), h: Math.min(room / k, most[1]) };
}

export function scene(p: number, { W, narrow, y, room: below, k, w, h: flat }: Slot, desk: Desk) {
  const full = narrow ? FULL.narrow : FULL.wide;
  const tilt = ease(p, 0.02, 0.2);
  const h = Math.round(mix(flat, full, ease(p, 0.02, 0.16)));
  const turn = TURN * tilt;
  const lean = LEAN * tilt;

  const low = y + below;
  const u = Math.max(1, k);
  const high = narrow ? 56 : 20;
  const room = low - high;
  const wide = w * Math.cos(TURN) + full * Math.sin(TURN);
  const tall = (w * Math.sin(TURN) + full * Math.cos(TURN)) * Math.cos(LEAN);
  const end = Math.min((W - 2 * (narrow ? 8 : 205 * u)) / wide, (room * 0.62) / tall);
  const mid = narrow ? end : end * 1.13;
  const gap = (room - tall * end) / (end * RISE) - PHONE;
  const one = narrow ? gap * 0.84 : gap;

  let now = [k, SHUT, SHUT, SHUT, SHUT];
  const keys = [
    [0.02, 0.2, Math.min((W - (narrow ? 16 : 60)) / wide, (room * 0.82) / tall), SHUT, SHUT, SHUT, SHUT],
    [0.21, 0.31, mid, 0.52 * gap, SHUT, SHUT, SHUT],
    [0.36, 0.46, mid, 0.24 * one, 0.8 * one, SHUT, SHUT],
    [0.51, 0.61, mid, 0.17 * one, 0.17 * one, 0.8 * one, SHUT],
    [0.66, 0.76, mid, 0.16 * one, 0.16 * one, 0.16 * one, 0.76 * one],
    [0.82, 0.94, end, 0.22 * gap, 0.22 * gap, 0.22 * gap, 0.34 * gap],
  ];
  for (const [from, to, ...goal] of keys) now = now.map((v, i) => mix(v, goal[i], ease(p, from, to)));
  const [size, glass, arch, proot, android] = now;
  const z: Record<Layer, number> = {
    compositor: glass,
    desktop: 0,
    arch: -arch,
    proot: -arch - proot,
    android: -arch - proot - android,
  };

  const deep = (glass - z.android + PHONE) * RISE * size + tall * size;
  const floor = Math.min(low, (low + high) / 2 + deep / 2);
  const cy = mix(y + below / 2, floor - (PHONE - z.android) * RISE * size - (tall * size) / 2, tilt);
  const at = (x: number, y: number, up: number) =>
    [
      W / 2 + size * (x * Math.cos(turn) + y * Math.sin(turn)),
      cy + size * ((-x * Math.sin(turn) + y * Math.cos(turn)) * Math.cos(lean) - up * Math.sin(lean)),
    ].map((n) => Math.round(n * 10) / 10);

  const seen = shown(desk);
  const air = glass / (seen.length + 1.2);
  const lift = ease(p, 0.23, 0.31);

  const touch = narrow ? [0.3, 0.55] : [0.56, 0.53];
  const hits = seen.map((id) => {
    const [left, top, bw, bh] = narrow || desk.big.includes(id) ? [0, 0, 100, 100] : desk.box[id];
    const [tx, ty] = [touch[0] * 100, ((touch[1] * h - BAR) / (h - BAR - DOCK)) * 100];
    return tx > left && tx < left + bw && ty > top && ty < top + bh;
  });
  const [tx, ty] = [(touch[0] - 0.5) * w, (touch[1] - 0.5) * h];
  const finger = at(tx, ty, glass);
  const pointer = at(tx, ty, (hits.lastIndexOf(true) + 1) * air);

  const order = LABELS.map(({ id }) => id);
  const guides = order.slice(1).flatMap((id, i) =>
    [
      [-0.5, -0.5],
      [-0.5, 0.5],
      [0.5, 0.5],
    ].map(([cx, cy]) => {
      const a = at(cx * w, cy * h, z[order[i]] - (i ? 22 : 12));
      const b = at(cx * w, cy * h, z[id]);
      return b[1] > a[1] ? `M${a[0]} ${a[1]}V${b[1]}` : "";
    }),
  );

  const free = { [-1]: 50 + 20 * u, 1: 26 * u };
  const labels = LABELS.map(({ id, name, way, from }) => {
    const on = ease(p, from, from + 0.06);
    const side = narrow ? 1 : way;
    const [lx, ly] = at(side * w * (narrow ? 0.46 : 0.482), side * h * (id === "compositor" ? 0.24 : 0.42), z[id]);
    const long = (name.length * 8.9 + 24) * u;
    const edge = narrow ? W - 8 : side > 0 ? Math.min(lx + 44 * u, W - 8 - long) : Math.max(lx - 44 * u, 8 + long);
    const mid = Math.max(narrow ? ly + 16 : ly - 20 * u, free[side]);
    free[side] = mid + (narrow ? 29 : 40) * u;
    return {
      name,
      on,
      x: lx,
      y: ly,
      wire: narrow ? `M${lx} ${ly}V${mid}` : `M${lx} ${ly}h${side * 14 * u}V${mid}H${edge}`,
      at: `translate(${edge}px, ${mid - (narrow ? 0 : 16 * u)}px) scale(${u})${side < 0 || narrow ? " translateX(-100%)" : ""}`,
    };
  });

  const shade = (g: number) => 0.5 * (1 - Math.min(1, g / (0.42 * gap)));
  const open = (g: number) => Math.max(0, Math.min(1, (g - 30) / 62));
  return {
    u,
    tilt,
    lift,
    air,
    z,
    labels,
    space: {
      width: w,
      height: h,
      marginInline: `calc(50% - ${w / 2}px)`,
      transform: `translateY(${cy - h / 2 - y}px) scale(${size}) rotateX(${58 * tilt}deg) rotateZ(${-40 * tilt}deg)`,
    },
    ground: z.android - PHONE,
    shade: { arch: shade(arch), proot: shade(proot), android: shade(android) },
    open: { arch: open(arch), proot: open(proot) },
    touch: { left: `${touch[0] * 100}%`, top: `${touch[1] * 100}%` },
    ray: `M${finger[0]} ${finger[1]}V${pointer[1]}`,
    arrow: `translate(${pointer.join(" ")}) scale(${u})`,
    guides: guides.join(""),
  };
}
