import React, { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { ANSWERS, FETCH, PACKAGES } from "./apps";
import s from "./stack.module.css";

type Line = { text: string; kind?: "cmd" | "ok" | "dim" };

const PROMPT = "[you@localhost ~]$ ";
const TRIES = ["sudo pacman -Syu gimp", "pacman -Ss office", "help"];
const HELP = [
  "sudo pacman -Syu gimp    install GIMP (also mpv, libreoffice-fresh)",
  "pacman -Ss office        search for an app",
  "sudo pacman -Rns gimp    remove it again",
  "fastfetch, uname -m, whoami, ls, firefox, clear",
];

export default function Terminal({
  installed,
  open,
  install,
  remove,
}: {
  installed: string[];
  open: (id: string) => void;
  install: (id: string) => void;
  remove: (id: string) => void;
}) {
  const [lines, setLines] = useState<Line[]>([
    { text: `${PROMPT}fastfetch`, kind: "cmd" },
    ...FETCH.map((text) => ({ text })),
  ]);
  const [typed, setTyped] = useState("");
  const out = useRef<HTMLDivElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

  useLayoutEffect(() => {
    if (out.current) out.current.scrollTop = out.current.scrollHeight;
  }, [lines]);
  useEffect(() => () => clearTimeout(timer.current), []);

  const print = ([line, ...rest]: Line[], then?: () => void) => {
    clearTimeout(timer.current);
    if (!line) return then?.();
    setLines((all) => [...all, line].slice(-60));
    timer.current = setTimeout(() => print(rest, then), 340);
  };

  const run = (text: string) => {
    const [cmd, flag = "", pkg = ""] = text.replace(/^sudo\s+/, "").split(/\s+/);
    const app = PACKAGES[pkg];
    const say = (...rows: string[]) =>
      print([{ text: PROMPT + text, kind: "cmd" }, ...rows.map((row) => ({ text: row }))]);
    setTyped("");
    if (!text) return;
    if (cmd === "clear") return setLines([]);
    if (cmd === "help") return say(...HELP);
    if (cmd === "fastfetch") return say(...FETCH);
    if (ANSWERS[text]) return say(ANSWERS[text]);
    if (installed.includes(cmd)) return open(cmd);
    if (/^(pacman|paru|yay)$/.test(cmd) && /^-S(yu)?$/.test(flag)) {
      if (!pkg) return say(":: Synchronizing package databases...", " there is nothing to do");
      if (!app) return say(`error: target not found: ${pkg}`);
      return print(
        [
          { text: PROMPT + text, kind: "cmd" },
          { text: "resolving dependencies...", kind: "dim" },
          { text: ":: Proceed with installation? [Y/n] y" },
          { text: `installing ${pkg}...`, kind: "ok" },
        ],
        () => install(app),
      );
    }
    if (cmd === "pacman" && flag === "-Ss") return say("extra/libreoffice-fresh", "extra/libreoffice-still");
    if (cmd === "pacman" && flag === "-Rns") {
      if (!installed.includes(app)) return say(`error: target not found: ${pkg}`);
      remove(app);
      return say(`removing ${pkg}...`);
    }
    say(`bash: ${cmd}: command not found`);
  };

  return (
    <div className={s.term}>
      <div className={s.out} ref={out} role="log">
        {lines.map(({ text, kind }, i) => (
          <div key={i} data-kind={kind}>
            {text.split("\t").map((part, j, all) => (j < all.length - 1 ? <i key={j}>{part}</i> : part))}
          </div>
        ))}
      </div>
      <form
        className={s.ask}
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          run(typed.trim());
        }}
      >
        {PROMPT}
        <input
          aria-label="Command"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          autoCapitalize="off"
          autoComplete="off"
          spellCheck={false}
        />
      </form>
      <div className={s.tries}>
        {TRIES.map((text) => (
          <button key={text} type="button" onClick={() => run(text)}>
            {text}
          </button>
        ))}
      </div>
    </div>
  );
}
