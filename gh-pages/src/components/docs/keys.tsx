import React, { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { css } from "../shell";
import s from "./docs.module.css";

/** Sixteen wide. `Label=names:width`, where the names are how the tables may write it. */
const BOARD = [
  "Esc=esc|escape F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 Prt=print|print_screen Ins=ins|insert Del=del|delete",
  "` 1 2 3 4 5 6 7 8 9 0 -=-|minus ===|+|plus Back=backspace:2 Home",
  "Tab:1.5 Q W E R T Y U I O P [ ] \\:1.5 PgUp=pgup|page_up",
  "Caps=caps_lock:1.75 A S D F G H J K L ; ' Enter=enter|return:2.25 PgDn=pgdn|page_down",
  "Shift:2.25 Z X C V B N M , . / Shift=right_shift:1.75 ↑=up End",
  "Ctrl:1.25 Super:1.5 Alt Space:6.25 Alt=altgr Fn Ctrl=right_ctrl ←=left ↓=down →=right",
]
  .join(" ")
  .split(" ")
  .map((key) => {
    const [, label, names, width] = /^(.+?)(?:=(.+?))?(?::([\d.]+))?$/.exec(key)!;
    return { label, names: (names ?? label).toLowerCase().split("|"), width: Number(width ?? 1) };
  });

const combo = (text: string) => text.toLowerCase().split(/\+(?=.)/).map((key) => key.trim().replace(" ", "_"));

export default function Keys({ children }: { children: ReactNode }) {
  const tables = useRef<HTMLDivElement>(null);
  const [row, setRow] = useState<HTMLTableRowElement | null>(null);
  const [turn, setTurn] = useState(0);

  const combos = useMemo(
    () => Array.from(row?.cells[0].querySelectorAll("code, kbd") ?? [], (it) => combo(it.textContent!)),
    [row],
  );
  const lit = combos[turn % combos.length] ?? [];

  const rows = () => Array.from(tables.current!.querySelectorAll<HTMLTableRowElement>("tbody tr"));
  const choose = (target: EventTarget) => {
    const next = (target as Element).closest<HTMLTableRowElement>("tbody tr");
    if (next) setRow(next);
  };
  const walk = (e: KeyboardEvent) => {
    const by = { ArrowUp: -1, ArrowDown: 1 }[e.key];
    const next = by && rows()[rows().indexOf(e.target as HTMLTableRowElement) + by];
    if (!next) return;
    e.preventDefault();
    next.tabIndex = 0;
    next.focus();
  };

  useEffect(() => setRow(rows()[0]), []);
  useEffect(() => {
    if (!row) return;
    row.tabIndex = 0;
    row.dataset.on = "";
    setTurn(0);
    const timer = combos.length > 1 && setInterval(() => setTurn((turn) => turn + 1), 1200);
    return () => {
      row.tabIndex = -1;
      delete row.dataset.on;
      if (timer) clearInterval(timer);
    };
  }, [row]);

  return (
    <div className={s.keys}>
      <div className={s.board} aria-hidden="true">
        <div>
          {BOARD.map(({ label, names, width }, i) => (
            <i
              key={i}
              style={css({ "--w": width, "--n": label.length })}
              data-on={names.some((name) => lit.includes(name)) || undefined}
            >
              {label}
            </i>
          ))}
        </div>
      </div>
      <div ref={tables} onPointerOver={(e) => choose(e.target)} onFocus={(e) => choose(e.target)} onKeyDown={walk}>
        {children}
      </div>
    </div>
  );
}
