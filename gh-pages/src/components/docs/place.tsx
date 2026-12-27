import React, { useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { css } from "../shell";
import s from "./docs.module.css";

const SCREEN = { w: 360, h: 220 };
const WINDOW = { w: 180, h: 84 };
const FILE = { x: 8, y: 26, w: 46, h: 24 };
const MENU = { w: 110, h: 96 };

/** Bits of xdg_positioner.constraint_adjustment, for x and y together. */
const RULES = { flip: 4 + 8, slide: 1 + 2, resize: 16 + 32 };
type Rule = keyof typeof RULES;

/** One axis of the rules, in their order: flip if it helps, then slide, then resize. */
function fit(at: number, flipped: number, size: number, max: number, on: Set<Rule>) {
  const fits = (at: number) => at >= 0 && at + size <= max;
  const turn = on.has("flip") && !fits(at) && fits(flipped);
  if (turn) at = flipped;
  if (on.has("slide")) at = Math.max(0, Math.min(at, max - size));
  const [from, to] = on.has("resize") ? [Math.max(0, at), Math.min(max, at + size)] : [at, at + size];
  return { at: from, size: to - from, turn };
}

const box = (x: number, y: number, w: number, h: number) => css({ "--x": x, "--y": y, "--w": w, "--h": h });

export default function Place({ children }: { children: ReactNode }) {
  const screen = useRef<HTMLDivElement>(null);
  const grip = useRef({ x: 0, y: 0 });
  const [at, setAt] = useState({ x: 40, y: 16 });
  const [on, setOn] = useState(new Set<Rule>(["flip", "slide", "resize"]));

  const file = { x: at.x + FILE.x, y: at.y + FILE.y };
  const x = fit(file.x, file.x + FILE.w - MENU.w, MENU.w, SCREEN.w, on);
  const y = fit(file.y + FILE.h, file.y - MENU.h, MENU.h, SCREEN.h, on);

  // The button always stays on the screen.
  const move = (x: number, y: number) =>
    setAt({
      x: Math.round(Math.max(-FILE.x - FILE.w / 2, Math.min(x, SCREEN.w - FILE.x - FILE.w))),
      y: Math.round(Math.max(0, Math.min(y, SCREEN.h - FILE.y - FILE.h - 10))),
    });
  const scale = () => SCREEN.w / screen.current!.clientWidth;
  const press = (e: PointerEvent) => {
    e.currentTarget.setPointerCapture(e.pointerId);
    grip.current = { x: at.x - e.clientX * scale(), y: at.y - e.clientY * scale() };
  };
  const drag = (e: PointerEvent) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId))
      move(grip.current.x + e.clientX * scale(), grip.current.y + e.clientY * scale());
  };
  const step = (e: KeyboardEvent) => {
    const [dx, dy] = { ArrowLeft: [-8, 0], ArrowRight: [8, 0], ArrowUp: [0, -8], ArrowDown: [0, 8] }[e.key] ?? [0, 0];
    if (!dx && !dy) return;
    e.preventDefault();
    move(at.x + dx, at.y + dy);
  };
  const toggle = (rule: Rule) => {
    const next = new Set(on);
    if (!next.delete(rule)) next.add(rule);
    setOn(next);
  };

  return (
    <div className={s.place}>
      <div className={s.plain}>{children}</div>
      <div className={s.box}>
        <div className={s.screen} ref={screen}>
          <div
            className={s.window}
            style={box(at.x, at.y, WINDOW.w, WINDOW.h)}
            tabIndex={0}
            role="group"
            aria-label="Window, moves with the arrow keys"
            onPointerDown={press}
            onPointerMove={drag}
            onKeyDown={step}
          >
            Drag this window
            <span style={box(FILE.x, FILE.y, FILE.w, FILE.h)}>File</span>
          </div>
          <div className={s.menu} style={box(x.at, y.at, x.size, y.size)}>
            the menu
          </div>
          <i style={box(file.x + (x.turn ? FILE.w : 0), file.y + (y.turn ? 0 : FILE.h), 0, 0)} />
        </div>
        <div className={s.rules}>
          {(Object.keys(RULES) as Rule[]).map((rule) => (
            <label key={rule}>
              <input type="checkbox" checked={on.has(rule)} onChange={() => toggle(rule)} />
              {rule}
            </label>
          ))}
        </div>
        <ol role="status">
          <li data-from="left">
            <code>
              xdg_positioner.<b>set_constraint_adjustment</b>({[...on].reduce((sum, rule) => sum + RULES[rule], 0)})
            </code>
          </li>
          <li data-from="right">
            <code>
              xdg_popup.<b>configure</b>({[x.at - at.x, y.at - at.y, x.size, y.size].join(", ")})
            </code>
          </li>
        </ol>
      </div>
    </div>
  );
}
