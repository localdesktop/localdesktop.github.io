import React, { useRef, useState, type ReactNode } from "react";
import s from "./docs.module.css";

export default function Filter({ label, children }: { label: string; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const [found, setFound] = useState("");

  const filter = (text: string) => {
    const words = text.toLowerCase().split(/\s+/).filter(Boolean);
    const rows = Array.from(box.current!.querySelectorAll<HTMLElement>("tbody tr, li"));
    // Or the columns move with every letter.
    box.current!.querySelectorAll("th").forEach((head) => {
      head.style.width = words.length ? `${head.offsetWidth}px` : "";
    });
    for (const row of rows) {
      const has = row.textContent!.toLowerCase();
      row.hidden = !words.every((word) => has.includes(word));
    }
    setFound(words.length ? `${rows.filter((row) => !row.hidden).length} of ${rows.length}` : "");
  };

  return (
    <div className={s.filter}>
      <label>
        {label}
        <input type="search" autoComplete="off" spellCheck={false} onChange={(e) => filter(e.target.value)} />
        <span role="status">{found}</span>
      </label>
      <div ref={box}>{children}</div>
    </div>
  );
}
