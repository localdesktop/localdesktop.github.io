import React from "react";

// A small isometric voxel island: a tablet showing a Linux desktop, the polar bear, and pacman's packages.

type Voxel = { x: number; y: number; z: number; color: string; faceX?: string; faceY?: string; float?: number };

const S = 12;

const PALETTE: Record<string, string> = {
  B: "#3d7dff",
  b: "#2f63d6",
  K: "#16181f",
  W: "#f5eedb",
  w: "#cfc7b2",
  R: "#ec3b30",
  T: "#08080a",
  G: "#3fd052",
  Y: "#ffcb21",
  C: "#2fd2ec",
};

const SCREEN = [
  "KCKKKKKKKKYK",
  "BBBBBBBBBBBB",
  "BRRRRRBTTTTB",
  "BWWWWWBTGGTB",
  "BWwwWWBTGTTB",
  "BWWWWWBTGGGB",
  "BWwwwWBBBBBb",
  "bbbbbbbbbbbb",
];

function build(): Voxel[] {
  const voxels = new Map<string, Voxel>();
  const put = (x: number, y: number, z: number, color: string, extra: Partial<Voxel> = {}) =>
    voxels.set(`${x},${y},${z}`, { x, y, z, color, ...extra });

  // The island: grass on top, two layers of soil, and a few hanging blocks underneath
  const W = 16;
  const D = 12;
  for (let x = 0; x < W; x++) {
    for (let y = 0; y < D; y++) {
      const edge = Math.min(x + y, W - 1 - x + y, x + D - 1 - y, W - 1 - x + D - 1 - y);
      if (edge < 2) continue;
      put(x, y, 0, (x + y) % 2 ? "#3fd052" : "#37c049");
      put(x, y, -1, "#8a5a35");
      put(x, y, -2, "#74482b");
    }
  }
  for (let x = 4; x <= 12; x++) for (let y = 4; y <= 10; y++) if ((x + y) % 5) put(x, y, -3, "#634026");
  for (let x = 6; x <= 10; x++) for (let y = 6; y <= 9; y++) put(x, y, -4, "#55371f");
  put(8, 8, -5, "#55371f");
  put(9, 8, -5, "#55371f");

  // A tablet on a dock, its screen facing +y
  for (let x = 1; x <= 14; x++) for (let y = 3; y <= 4; y++) put(x, y, 1, "#2c303c");
  for (let x = 1; x <= 14; x++) {
    for (let z = 2; z <= 11; z++) {
      const row = 10 - z;
      const column = x - 2;
      const pixel = SCREEN[row]?.[column];
      if (pixel) put(x, 3, z, "#1b1d24", { faceY: PALETTE[pixel] });
      else put(x, 3, z, "#1b1d24");
    }
  }

  // The polar bear, facing +x
  const bear = "#f3f0e6";
  const bx = 9;
  const by = 7;
  for (const [x, y] of [[0, 0], [0, 2], [3, 0], [3, 2]]) put(bx + x, by + y, 1, bear);
  for (let x = 0; x <= 3; x++) for (let y = 0; y <= 2; y++) for (let z = 2; z <= 3; z++) put(bx + x, by + y, z, bear);
  for (let x = 4; x <= 5; x++)
    for (let y = 0; y <= 2; y++)
      for (let z = 3; z <= 5; z++) put(bx + x, by + y, z, bear, x === 5 && z === 5 && y !== 1 ? { faceX: "#08080a" } : {});
  put(bx + 6, by + 1, 3, bear, { faceX: "#08080a" });
  put(bx + 4, by, 6, bear);
  put(bx + 4, by + 2, 6, bear);
  put(bx - 1, by + 1, 3, bear);

  // pacman's packages
  put(2, 8, 1, "#ffcb21");
  put(3, 8, 1, "#9d5fff");
  put(2, 9, 1, "#ec3b30");
  put(2, 8, 2, "#2fd2ec");

  // Floating blocks
  put(-3, 5, 7, "#ffcb21", { float: 0 });
  put(18, 7, 6, "#9d5fff", { float: 1 });
  put(12, -4, 12, "#ec3b30", { float: 2 });

  return [...voxels.values()];
}

function shade(hex: string, amount: number): string {
  const n = parseInt(hex.slice(1), 16);
  const channel = (c: number) => Math.max(0, Math.min(255, Math.round(amount > 0 ? c + (255 - c) * amount : c * (1 + amount))));
  const r = channel(n >> 16);
  const g = channel((n >> 8) & 255);
  const b = channel(n & 255);
  return `#${((r << 16) | (g << 8) | b).toString(16).padStart(6, "0")}`;
}

const project = (x: number, y: number, z: number) => [(x - y) * S, ((x + y) * S) / 2 - z * S];

function faces(voxels: Voxel[]) {
  const occupied = new Set(voxels.map((v) => `${v.x},${v.y},${v.z}`));
  const has = (x: number, y: number, z: number) => occupied.has(`${x},${y},${z}`);
  const out: { d: string; fill: string; float?: number; key: string }[] = [];
  const half = S / 2;
  for (const v of [...voxels].sort((a, b) => a.x + a.y + a.z - (b.x + b.y + b.z) || a.z - b.z)) {
    const { x, y, z } = v;
    const solo = v.float !== undefined;
    if (solo || !has(x, y, z + 1)) {
      const [px, py] = project(x, y, z + 1);
      out.push({ key: `${x},${y},${z}t`, d: `M${px} ${py}l${S} ${half}l${-S} ${half}l${-S} ${-half}z`, fill: shade(v.color, 0.14), float: v.float });
    }
    if (solo || !has(x + 1, y, z)) {
      const [px, py] = project(x + 1, y, z + 1);
      out.push({ key: `${x},${y},${z}x`, d: `M${px} ${py}l${-S} ${half}v${S}l${S} ${-half}z`, fill: v.faceX ?? shade(v.color, -0.26), float: v.float });
    }
    if (solo || !has(x, y + 1, z)) {
      const [px, py] = project(x, y + 1, z + 1);
      out.push({ key: `${x},${y},${z}y`, d: `M${px} ${py}l${S} ${half}v${S}l${-S} ${-half}z`, fill: v.faceY ?? v.color, float: v.float });
    }
  }
  return out;
}

const FACES = faces(build());

const BOUNDS = (() => {
  const xs: number[] = [];
  const ys: number[] = [];
  for (const f of FACES) {
    const [, x, y] = /^M(-?[\d.]+) (-?[\d.]+)/.exec(f.d)!.map(Number);
    xs.push(x - S, x + S);
    ys.push(y - S, y + 2 * S);
  }
  const pad = S;
  return [Math.min(...xs) - pad, Math.min(...ys) - pad, Math.max(...xs) - Math.min(...xs) + 2 * pad, Math.max(...ys) - Math.min(...ys) + 2 * pad];
})();

export default function VoxelScene({ className }: { className?: string }) {
  const still = FACES.filter((f) => f.float === undefined);
  const floating = [0, 1, 2].map((i) => FACES.filter((f) => f.float === i));
  return (
    <svg className={className} viewBox={BOUNDS.join(" ")} role="img" aria-label="A tablet showing a Linux desktop, next to a polar bear, on a floating voxel island">
      {still.map((f) => (
        <path key={f.key} d={f.d} fill={f.fill} stroke={f.fill} strokeWidth={0.6} strokeLinejoin="round" />
      ))}
      {floating.map((group, i) => (
        <g key={i} className={`ld-float ld-float--${i}`}>
          {group.map((f) => (
            <path key={f.key} d={f.d} fill={f.fill} stroke={f.fill} strokeWidth={0.6} strokeLinejoin="round" />
          ))}
        </g>
      ))}
    </svg>
  );
}
