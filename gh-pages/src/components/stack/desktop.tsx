import React, { memo, useEffect, useRef, useState, type Dispatch, type PointerEvent, type SetStateAction } from "react";
import { css } from "../shell";
import { APPS } from "./apps";
import Terminal from "./terminal";
import s from "./stack.module.css";

export type Box = [x: number, y: number, w: number, h: number];
export type Desk = {
  installed: string[];
  order: string[];
  hidden: string[];
  big: string[];
  box: Record<string, Box>;
};

export const DESK: Desk = {
  installed: ["firefox", "office", "code"],
  order: ["office", "code", "firefox", "terminal"],
  hidden: [],
  big: [],
  box: {
    firefox: [62, 2, 37, 94],
    office: [45, 2, 24, 60],
    terminal: [32, 16, 40, 82],
    gimp: [38, 3, 48, 92],
    mpv: [36, 6, 54, 66],
    code: [11, 2, 34, 86],
  },
};

export const shown = ({ order, hidden }: Desk) => order.filter((id) => !hidden.includes(id));

const without = (list: string[], id: string) => list.filter((other) => other !== id);

export const TIME = { hour: "2-digit", minute: "2-digit" } as const;

export function Now({ show }: { show: Intl.DateTimeFormatOptions }) {
  const [text, setText] = useState("");
  useEffect(() => {
    const tick = () => setText(new Date().toLocaleString([], show));
    tick();
    const timer = setInterval(tick, 5000);
    return () => clearInterval(timer);
  }, [show]);
  return text;
}

export default memo(function Desktop({ desk, setDesk }: { desk: Desk; setDesk: Dispatch<SetStateAction<Desk>> }) {
  const held = useRef<{ x: number; y: number; box: Box; area: DOMRect }>(null);
  const seen = shown(desk);
  const top = seen.at(-1);

  const open = (id: string) =>
    setDesk((d) => ({ ...d, order: [...without(d.order, id), id], hidden: without(d.hidden, id) }));
  const close = (id: string) => setDesk((d) => ({ ...d, order: without(d.order, id), big: without(d.big, id) }));
  const hide = (id: string) => setDesk((d) => ({ ...d, hidden: [...d.hidden, id] }));
  const grow = (id: string) =>
    setDesk((d) => ({ ...d, big: d.big.includes(id) ? without(d.big, id) : [...d.big, id] }));
  const install = (id: string) => {
    setDesk((d) => ({ ...d, installed: [...without(d.installed, id), id] }));
    open(id);
  };
  const remove = (id: string) => {
    close(id);
    setDesk((d) => ({ ...d, installed: without(d.installed, id) }));
  };

  const grab = (id: string) => (e: PointerEvent<HTMLElement>) => {
    if ((e.target as Element).closest("button") || desk.big.includes(id)) return;
    const area = e.currentTarget.closest(`.${s.desk}`)!.getBoundingClientRect();
    e.currentTarget.setPointerCapture(e.pointerId);
    held.current = { x: e.clientX, y: e.clientY, box: desk.box[id], area };
  };
  const drag = (id: string) => (e: PointerEvent) => {
    if (!held.current) return;
    const { x, y, box, area } = held.current;
    const [left, up, w, h] = box;
    const nx = Math.max(8 - w, Math.min(left + ((e.clientX - x) / area.width) * 100, 92));
    const ny = Math.max(0, Math.min(up + ((e.clientY - y) / area.height) * 100, 92));
    setDesk((d) => ({ ...d, box: { ...d.box, [id]: [nx, ny, w, h] } }));
  };
  const drop = () => {
    held.current = null;
  };

  return (
    <div className={s.plane}>
      <div className={s.panel}>
        <span>Applications</span>
        {Object.keys(APPS)
          .filter((id) => desk.order.includes(id))
          .map((id) => (
            <button key={id} type="button" data-top={id === top} onClick={() => (id === top ? hide : open)(id)}>
              {APPS[id].title}
            </button>
          ))}
        <div className={s.tray}>
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M2 8q8 -7 16 0M5 11.500q5 -4.500 10 0M8 15q2 -2 4 0" />
          </svg>
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M3 8h3l5 -4v12l-5 -4h-3zM14 7q2 3 0 6" />
          </svg>
          <Now show={TIME} />
        </div>
      </div>
      <div className={s.desk}>
        <div className={s.icons}>
          {["terminal", ...desk.installed].map((id) => (
            <button key={id} type="button" onClick={() => open(id)}>
              <svg viewBox="0 0 46 46" aria-hidden="true">
                <path d={APPS[id].shape} fill={APPS[id].fill} />
                <path d={APPS[id].mark} fill="none" stroke={APPS[id].stroke} strokeWidth={3} strokeLinecap="square" />
              </svg>
              {APPS[id].title}
            </button>
          ))}
        </div>
        {desk.order.map((id, z) => {
          const { title, src, alt, at } = APPS[id];
          const big = desk.big.includes(id);
          const [x, y, w, h] = big ? [0, 0, 100, 100] : desk.box[id];
          return (
            <section
              key={id}
              className={s.win}
              aria-label={title}
              data-top={id === top}
              hidden={desk.hidden.includes(id)}
              style={css({
                left: `${x}%`,
                top: `${y}%`,
                width: `${w}%`,
                height: `${h}%`,
                maxHeight: big ? "none" : undefined,
                zIndex: z + 1,
                "--i": seen.indexOf(id) + 1,
              })}
              onPointerDown={() => id !== top && open(id)}
            >
              <header onPointerDown={grab(id)} onPointerMove={drag(id)} onPointerUp={drop} onPointerCancel={drop}>
                <b>{title}</b>
                <button type="button" aria-label={`Minimize ${title}`} onClick={() => hide(id)}>
                  <svg viewBox="0 0 16 16" width="16" aria-hidden="true">
                    <path d="M3 12h10" />
                  </svg>
                </button>
                <button type="button" className={s.max} aria-label={`Maximize ${title}`} onClick={() => grow(id)}>
                  <svg viewBox="0 0 16 16" width="16" aria-hidden="true">
                    <path d="M3 3h10v10h-10z" />
                  </svg>
                </button>
                <button type="button" className={s.close} aria-label={`Close ${title}`} onClick={() => close(id)}>
                  <svg viewBox="0 0 16 16" width="16" aria-hidden="true">
                    <path d="M3 3l10 10M13 3l-10 10" />
                  </svg>
                </button>
              </header>
              <div className={s.body}>
                {src ? (
                  <img src={src} alt={alt} style={{ objectPosition: at }} draggable={false} />
                ) : (
                  <Terminal installed={desk.installed} open={open} install={install} remove={remove} />
                )}
              </div>
            </section>
          );
        })}
      </div>
    </div>
  );
});
