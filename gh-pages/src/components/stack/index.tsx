import React, { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { css } from "../shell";
import { BEAR } from "../bear";
import { FOLDER, PACKAGE, SEARCH, blocks, board, phone } from "./art";
import Desktop, { DESK, NARROW, Now, TIME, shown } from "./desktop";
import { FULL, ease, fit, scene, type Slot } from "./scene";
import s from "./stack.module.css";

const DAY = { weekday: "long", month: "short", day: "numeric" } as const;

const ARROW = "M0 0v19l4.600 -4.300l3.200 7l3.600 -1.700l-3.200 -6.800h6.300z";

function useStage() {
  const run = useRef<HTMLElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const slot = useRef<HTMLDivElement>(null);
  const [p, setP] = useState(0);
  const [size, setSize] = useState<Slot | null>(null);

  useEffect(() => {
    const still = matchMedia("(prefers-reduced-motion: reduce)");
    let now = 0;
    let frame = 0;
    const step = () => {
      const length = run.current!.offsetHeight - stage.current!.offsetHeight;
      const goal = Math.max(0, Math.min(1, scrollY / length));
      const done = still.matches || Math.abs(goal - now) < 0.001;
      now = done ? goal : now + (goal - now) * 0.2;
      frame = done ? 0 : requestAnimationFrame(step);
      setP(now);
    };
    const wake = () => {
      frame ||= requestAnimationFrame(step);
    };
    const sizes = new ResizeObserver(() => {
      if (!slot.current) return;
      const { offsetTop: y, offsetWidth: w, offsetHeight: h } = slot.current;
      setSize(fit(stage.current!.clientWidth, matchMedia(NARROW).matches, y, w, h));
      wake();
    });
    sizes.observe(stage.current!);
    sizes.observe(slot.current!);
    addEventListener("scroll", wake, { passive: true });
    return () => {
      sizes.disconnect();
      removeEventListener("scroll", wake);
      cancelAnimationFrame(frame);
    };
  }, []);

  return { run, stage, slot, p, size };
}

function Phone({ w, h }: { w: number; h: number }) {
  const { turned, tall, clock, hills, icons } = phone(w, h);
  const side = turned ? { x: 336, textAnchor: "end" as const } : { x: 24 };
  const ports = (
    <>
      <i className={s.holes} />
      <i className={s.usb} />
      <i className={s.holes} />
    </>
  );
  const keys = (
    <>
      <i className={s.volume} />
      <i className={s.power} />
    </>
  );
  return (
    <>
      <div className={s.screen}>
        <svg className={s.fill} viewBox={turned ? `0 0 ${tall} 360` : `0 0 360 ${tall}`} preserveAspectRatio="none">
          <g transform={turned ? `matrix(0 1 -1 0 ${tall} 0)` : undefined}>
            {hills.map((d, i) => (
              <path key={d} d={d} fill={["#6f8fd0", "#4a69ad", "#2f4a86"][i]} />
            ))}
            <text x={20} y={22} fontSize={12}>
              <Now show={TIME} />
            </text>
            <path transform="translate(290 11)" d="M0 5q8 -8 16 0l-8 9zM24 2h24v10h-24zM49 5v4h2v-4z" />
            <text {...side} y={clock} fontSize={52}>
              <Now show={TIME} />
            </text>
            <text {...side} y={clock + 20} fontSize={13}>
              <Now show={DAY} />
            </text>
            <rect x={14} y={tall - 80} width={332} height={64} rx={32} fillOpacity={0.3} />
            <rect x={16} y={tall - 128} width={328} height={36} rx={18} />
            <path className={s.line} stroke="#2f4a86" transform={`translate(26 ${tall - 119}) scale(0.8)`} d={SEARCH} />
            {icons.map(({ at, name, label, d, fill, fit }) => (
              <g key={name} transform={at}>
                <circle r={25} fill={fill} stroke={d === BEAR ? "#55e06c" : "none"} strokeWidth={3} />
                <path className={d === BEAR ? undefined : s.line} transform={fit} d={d} fillRule="evenodd" />
                <text y={39} fontSize={11} textAnchor="middle">
                  {label}
                </text>
              </g>
            ))}
            <path className={s.line} d={`M130 ${tall - 7}h100`} strokeWidth={3.5} />
          </g>
        </svg>
      </div>
      <div className={s.shade} />
      <div className={s.front}>{turned ? keys : ports}</div>
      <div className={s.edge}>{turned ? ports : keys}</div>
    </>
  );
}

function Board({ w, h, narrow }: { w: number; h: number; narrow: boolean }) {
  const { lanes, ends, text, chip } = board(w, h, narrow);
  return (
    <>
      <svg className={s.fill} viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" fontSize={text}>
        <path className={s.lane} d={lanes} />
        <path className={s.flow} d={lanes} />
        {ends.map((e) => (
          <g key={e.label} transform={`translate(${e.x} ${e.y - e.h / 2})`}>
            <rect width={e.w} height={e.h} rx={6} />
            <circle cx={e.pin} cy={e.h / 2} r={e.dot} />
            <text x={text * 0.9} y={e.h / 2 + text * 0.34}>
              {e.label}
            </text>
          </g>
        ))}
      </svg>
      <div className={s.shade} />
      <div className={s.chip} style={chip}>
        <div className={s.block}>PRoot</div>
      </div>
    </>
  );
}

function Disk({ added, narrow }: { added: string[]; narrow: boolean }) {
  return (
    <>
      <div className={s.shade} />
      <div className={s.cells}>
        {blocks(added, narrow).map(({ kind, name, h }, i) => (
          <div key={i} className={s.cell} data-kind={kind} style={css({ "--h": h })}>
            <div className={s.block}>
              <svg viewBox="0 0 46 46">
                <path d={kind === "dir" ? FOLDER : PACKAGE} />
              </svg>
              {name}
            </div>
          </div>
        ))}
      </div>
    </>
  );
}

export default function Stack({ children }: { children: ReactNode }) {
  const { run, stage, slot, p, size } = useStage();
  const [desk, setDesk] = useState(DESK);
  const w = size?.w ?? 1216;
  const narrow = !!size?.narrow;
  const h = narrow ? FULL.narrow : FULL.wide;

  const phoneArt = useMemo(() => <Phone w={w} h={h} />, [w, h]);
  const boardArt = useMemo(() => <Board w={w} h={h} narrow={narrow} />, [w, h, narrow]);
  const diskArt = useMemo(() => {
    const added = desk.installed.filter((id) => !DESK.installed.includes(id));
    return <Disk added={added} narrow={narrow} />;
  }, [desk.installed, narrow]);

  const v = size && scene(p, size, desk);
  const gone = ease(p, 0.01, 0.1);
  const layer = (z: number, more = {}) =>
    css({ transform: `translateZ(${z}px)`, visibility: v?.tilt ? "visible" : "hidden", ...more });

  return (
    <section className={s.run} ref={run} aria-label="Local Desktop">
      <div className={s.stage} ref={stage}>
        <div
          className={s.hero}
          style={{ opacity: 1 - gone, translate: `0 ${-12 * gone}px`, visibility: gone === 1 ? "hidden" : "visible" }}
        >
          {children}
        </div>
        <div className={s.slot} ref={slot}>
          <div
            className={s.space}
            inert={p > 0.02}
            style={v ? css({ ...v.space, "--air": `${v.air}px`, "--flat": 1 - v.tilt }) : { opacity: 0 }}
          >
            {v && (
              <>
                <div className={s.ground} style={layer(v.ground, { opacity: v.tilt * 0.5 })} />
                <div
                  className={`${s.slab} ${s.phone}`}
                  aria-hidden="true"
                  style={layer(v.z.android, { "--s": v.shade.android })}
                >
                  {phoneArt}
                </div>
                <div
                  className={`${s.slab} ${s.board}`}
                  aria-hidden="true"
                  style={layer(v.z.proot, { "--s": v.shade.proot, "--o": v.open.proot })}
                >
                  {boardArt}
                </div>
                <div
                  className={`${s.slab} ${s.disk}`}
                  aria-hidden="true"
                  style={layer(v.z.arch, { "--s": v.shade.arch, "--o": v.open.arch })}
                >
                  {diskArt}
                </div>
              </>
            )}
            <div className={`${s.slab} ${s.wall}`}>
              <svg viewBox="238 205 563 383" preserveAspectRatio="xMaxYMax meet" fillRule="evenodd" aria-hidden="true">
                <path d={BEAR} />
              </svg>
              <div className={s.desk}>
                {v &&
                  shown(desk).map((id) => {
                    const [x, y, bw, bh] = narrow || desk.big.includes(id) ? [0, 0, 100, 100] : desk.box[id];
                    return (
                      <i
                        key={id}
                        className={s.cast}
                        style={{
                          left: `${x}%`,
                          top: `${y}%`,
                          width: `${bw}%`,
                          height: `${bh}%`,
                          opacity: v.lift * 0.5,
                        }}
                      />
                    );
                  })}
              </div>
            </div>
            <Desktop desk={desk} setDesk={setDesk} />
            {v && (
              <div
                className={`${s.slab} ${s.glass}`}
                aria-hidden="true"
                style={layer(v.z.compositor, { opacity: Math.min(1, v.tilt * 3) })}
              >
                <div className={s.ticks}>
                  <i />
                  <i />
                  <i />
                  <i />
                </div>
                <div className={s.touch} style={{ ...v.touch, opacity: v.lift }}>
                  <i />
                  <i />
                </div>
              </div>
            )}
          </div>
        </div>
        {v && (
          <>
            <svg className={s.wires} style={css({ "--u": v.u })} aria-hidden="true">
              <path className={s.guide} d={v.guides} style={{ opacity: v.lift * 0.55 }} />
              <path className={s.ray} d={v.ray} style={{ opacity: v.lift }} />
              <path className={s.arrow} d={ARROW} transform={v.arrow} style={{ opacity: v.lift }} />
              {v.labels.map(({ name, wire, on }) => (
                <path
                  key={name}
                  d={wire}
                  pathLength={1}
                  strokeDasharray={1}
                  strokeDashoffset={1 - on}
                  opacity={on ? 1 : 0}
                />
              ))}
              {v.labels.map(({ name, x, y, on }) => (
                <circle key={name} cx={x} cy={y} r={Math.min(1, on * 4) * (narrow ? 4 : 6) * v.u} />
              ))}
            </svg>
            {v.labels.map(({ name, at, on }) => (
              <div key={name} className={s.name} style={{ transform: at, opacity: Math.max(0, on * 4 - 3) }}>
                {name}
              </div>
            ))}
          </>
        )}
      </div>
    </section>
  );
}
