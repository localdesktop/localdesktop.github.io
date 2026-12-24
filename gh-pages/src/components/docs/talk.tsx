import React, { Children, isValidElement, useMemo, useState, type ReactElement, type ReactNode } from "react";
import Pre from "@theme/MDXComponents/Pre";
import { css } from "../shell";
import Icon from "./icon";
import s from "./docs.module.css";

type Thing = { name: string; is?: "new" | "gone" };
type Step = { lines: string[]; things: Thing[]; note: ReactNode[] };

/** Who is alive after these lines of a WAYLAND_DEBUG log. An id that is mentioned later than `delete_id` stays gone. */
function track(lines: string[], alive: Map<string, string>, seen: Set<string>): Thing[] {
  const made = new Set<string>();
  const gone: Thing[] = [];
  for (const line of lines) {
    for (const [, fresh, kind, id] of line.matchAll(/(new id )?([\w-]+|\[unknown\])#(\d+)/g)) {
      if (!fresh && seen.has(id)) continue;
      const bound = kind === "[unknown]" && /"([^"]+)"/.exec(line);
      alive.set(id, `${bound ? bound[1] : kind}#${id}`);
      seen.add(id);
      if (fresh) made.add(id);
    }
    const id = /\.delete_id\((\d+)\)/.exec(line)?.[1];
    if (id && alive.has(id)) {
      gone.push({ name: alive.get(id)!, is: "gone" });
      alive.delete(id);
      made.delete(id);
    }
  }
  return [...[...alive].map(([id, name]): Thing => ({ name, is: made.has(id) ? "new" : undefined })), ...gone];
}

function read(children: ReactNode) {
  const [alive, seen] = [new Map<string, string>(), new Set<string>()];
  const intro: ReactNode[] = [];
  const steps: Step[] = [];
  for (const child of Children.toArray(children)) {
    if (isValidElement(child) && child.type === Pre) {
      const code = (child as ReactElement<{ children: ReactElement<{ children: string }> }>).props.children;
      const lines = code.props.children.trimEnd().split("\n");
      steps.push({ lines, things: track(lines, alive, seen), note: [] });
    } else {
      (steps.at(-1)?.note ?? intro).push(child);
    }
  }
  return { intro, steps };
}

function Line({ line, i, left, right }: { line: string; i: number; left: string; right: string }) {
  const [, arrow, text] = /^( *-> )?(.*)$/.exec(line)!;
  const [, object, name, rest] = /^([^.(]+\.)(\w+)(\(.*)$/.exec(text) ?? [];
  const cut = text.trim() === "...";
  return (
    <li data-from={cut ? undefined : arrow ? "left" : "right"} style={css({ "--i": i })}>
      {!cut && <span className={s.spoken}>{arrow ? left : right}: </span>}
      <code>
        {object ? (
          <>
            {object}
            <wbr />
            <b>{name}</b>
            {rest}
          </>
        ) : (
          text
        )}
      </code>
    </li>
  );
}

export default function Talk({ left, right, children }: { left: string; right: string; children: ReactNode }) {
  const { intro, steps } = useMemo(() => read(children), [children]);
  const [at, setAt] = useState<number>();
  const now = at ?? 0;
  const go = (by: number) => setAt(Math.max(0, Math.min(steps.length - 1, now + by)));

  return (
    <>
      {intro}
      <div
        className={`${s.box} ${s.talk}`}
        data-moved={at === undefined ? undefined : ""}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") go(-1);
          if (e.key === "ArrowRight") go(1);
        }}
      >
        <div className={s.bar}>
          <span>{left}</span>
          {steps.length > 1 && (
            <span className={s.steps}>
              <button type="button" aria-label="Back" aria-disabled={now === 0} onClick={() => go(-1)}>
                <Icon name="back" />
              </button>
              <span role="status">
                {now + 1} / {steps.length}
              </span>
              <button type="button" aria-label="Next" aria-disabled={now === steps.length - 1} onClick={() => go(1)}>
                <Icon name="next" />
              </button>
            </span>
          )}
          <span>{right}</span>
        </div>
        {steps.map(({ lines, things, note }, i) => (
          <div key={i} className={s.step} hidden={i !== now}>
            <ol>
              {lines.map((line, i) => (
                <Line key={i} {...{ line, i, left, right }} />
              ))}
            </ol>
            {things.length > 0 && (
              <ul aria-label="Objects">
                {things.map(({ name, is }, i) => (
                  <li key={i} data-is={is}>
                    {is === "gone" ? <del>{name}</del> : name}
                  </li>
                ))}
              </ul>
            )}
            {note.length > 0 && <div className={s.note}>{note}</div>}
          </div>
        ))}
      </div>
    </>
  );
}
