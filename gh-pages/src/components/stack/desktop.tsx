import React, {
  memo,
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type PointerEvent,
  type ReactNode,
  type SetStateAction,
} from "react";
import { BEAR } from "../bear";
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
  installed: ["files", "firefox", "terminal", "settings", "office", "code"],
  order: ["code", "office", "firefox", "terminal"],
  hidden: [],
  big: [],
  box: {
    code: [1.5, 3, 36, 92],
    office: [28, 0.5, 34, 90],
    firefox: [62.5, 3, 36, 94],
    terminal: [41, 12, 36, 88],
    files: [6, 8, 56, 90],
    settings: [22, 3, 56, 95],
    gimp: [24, 3, 48, 94],
    mpv: [27, 4, 46, 90],
  },
};

export const shown = ({ order, hidden }: Desk) => order.filter((id) => !hidden.includes(id));

const without = (list: string[], id: string) => list.filter((other) => other !== id);

export const NARROW = "(max-width: 760px), (max-aspect-ratio: 17/20)";

const KEPT = ["files", "firefox", "terminal", "settings"];

export const TIME = { hour: "numeric", minute: "2-digit" } as const;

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

const picture = (id: string) => (
  <img src={`/img/dock/${id}.${id === "firefox" ? "webp" : "svg"}`} alt="" draggable={false} />
);

const symbol = (d: string, more?: ReactNode) => (
  <svg key={d} viewBox="0 0 24 24" aria-hidden="true">
    <path d={d} />
    {more}
  </svg>
);

export default memo(function Desktop({ desk, setDesk }: { desk: Desk; setDesk: Dispatch<SetStateAction<Desk>> }) {
  const [all, setAll] = useState(false);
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

  const installed = Object.keys(APPS).filter((id) => desk.installed.includes(id));
  const running = desk.installed.filter((id) => desk.order.includes(id) && !KEPT.includes(id));

  const launch = (id: string) => (
    <button
      key={id}
      type="button"
      aria-label={APPS[id].name}
      data-open={desk.order.includes(id)}
      data-top={id === top}
      onClick={() => (id === top ? hide : open)(id)}
    >
      {picture(id)}
    </button>
  );

  return (
    <div className={s.plane} onClick={() => setAll(false)}>
      <div className={s.panel}>
        <svg viewBox="236 200 568 412" fillRule="evenodd" aria-hidden="true">
          <path d={BEAR} />
        </svg>
        {top && (
          <>
            <b>{APPS[top].name}</b>
            {[...APPS[top].menus, "Window"].map((menu) => (
              <span key={menu}>{menu}</span>
            ))}
          </>
        )}
        <div className={s.tray}>
          {symbol("M2.5 9.5a14 14 0 0 1 19 0M6 13a9 9 0 0 1 12 0M9.3 16.4a4.2 4.2 0 0 1 5.4 0M12 20h.01")}
          {symbol("M4 9.5v5h3.5L12 19V5L7.5 9.5zM15.5 9a4 4 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11")}
          {symbol(
            "M2.5 7h16v10h-16zM21.5 11v2",
            <path d="M7 12h7" stroke="#4cc27a" strokeWidth={6} strokeLinecap="butt" />,
          )}
          <Now show={TIME} />
        </div>
      </div>
      <div className={s.desk}>
        {desk.order.map((id, z) => {
          const { name, title, alt, at, look } = APPS[id];
          const big = desk.big.includes(id);
          const [x, y, w, h] = big ? [0, 0, 100, 100] : desk.box[id];
          const buttons = [
            ["Minimize", "M5 12h14", hide],
            [big ? "Restore" : "Maximize", big ? "M4 9h11v11H4zM9 9V4h11v11h-5" : "M5 5h14v14H5z", grow],
            ["Close", "M6 6l12 12M18 6L6 18", close],
          ] as const;
          return (
            <section
              key={id}
              className={s.win}
              aria-label={name}
              data-app={id}
              data-whole={!title}
              data-top={id === top}
              data-big={big}
              hidden={desk.hidden.includes(id)}
              style={css({
                ...look,
                left: `${x}%`,
                top: `${y}%`,
                width: `${w}%`,
                height: `${h}%`,
                zIndex: z + 1,
                "--i": seen.indexOf(id) + 1,
              })}
              onPointerDown={() => id !== top && open(id)}
            >
              <header onPointerDown={grab(id)} onPointerMove={drag(id)} onPointerUp={drop} onPointerCancel={drop}>
                <b>{title}</b>
                {buttons.map(([label, d, act]) => (
                  <button key={label} type="button" aria-label={`${label} ${name}`} onClick={() => act(id)}>
                    {symbol(d)}
                  </button>
                ))}
              </header>
              <div className={s.body}>
                {alt ? (
                  <picture>
                    {!title && <source media={NARROW} srcSet={`/img/windows/${id}-phone.webp`} />}
                    <img src={`/img/windows/${id}.webp`} alt={alt} style={{ objectPosition: at }} draggable={false} />
                  </picture>
                ) : (
                  <Terminal installed={desk.installed} open={open} install={install} remove={remove} />
                )}
              </div>
            </section>
          );
        })}
      </div>
      {all && (
        <div className={s.all}>
          {installed.map((id) => (
            <button key={id} type="button" onClick={() => open(id)}>
              {picture(id)}
              {APPS[id].name}
            </button>
          ))}
        </div>
      )}
      <div className={s.dock}>
        <button
          type="button"
          aria-label="Applications"
          aria-expanded={all}
          onClick={(e) => {
            e.stopPropagation();
            setAll(!all);
          }}
        >
          {picture("grid")}
        </button>
        {KEPT.filter((id) => installed.includes(id)).map(launch)}
        {running.length > 0 && <hr />}
        {running.map(launch)}
      </div>
    </div>
  );
});
