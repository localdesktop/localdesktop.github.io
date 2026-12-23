import React, { type CSSProperties } from "react";
import Link from "@docusaurus/Link";
import { BEAR } from "./bear";

export const SECTIONS = [
  { id: "manual", label: "User manual", to: "/docs/user/getting-started", under: "/docs/user" },
  { id: "dev", label: "Developer manual", to: "/docs/developer/building-the-app", under: "/docs/developer" },
  { id: "news", label: "News", to: "/blog", under: "/blog" },
  { id: "download", label: "Download", to: "/#download" },
];

export const css = (vars: Record<string, string | number>) => vars as CSSProperties;

const behavior = () => (matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth");

export const jump = (id: string) => document.getElementById(id)?.scrollIntoView({ behavior: behavior() });

export function Top({ covers = 0, clear = false }: { covers?: number; clear?: boolean }) {
  return (
    <header className="navbar" data-clear={clear || undefined} style={css({ "--n": covers })}>
      <Link to="/" className="ld-home-link" onClick={() => scrollTo({ top: 0, behavior: behavior() })}>
        <svg viewBox="236 200 568 412" fill="currentColor" fillRule="evenodd" aria-hidden="true">
          <path d={BEAR} />
        </svg>
        Local Desktop
      </Link>
    </header>
  );
}

export function Lid({ i, current, here = false }: { i: number; current: boolean; here?: boolean }) {
  const { id, label, to } = SECTIONS[i];
  return (
    <Link
      to={here ? `#${id}` : to}
      className={`ld-lid ld-lid--${id}`}
      style={css({ "--j": i })}
      aria-current={current ? "page" : undefined}
      onClick={
        here
          ? (e) => {
              e.preventDefault();
              jump(id);
            }
          : undefined
      }
    >
      {label}
    </Link>
  );
}
