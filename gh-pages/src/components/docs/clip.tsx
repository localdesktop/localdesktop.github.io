import React, { useEffect, useRef, useState, type ReactNode } from "react";
import Icon from "./icon";
import s from "./docs.module.css";

export default function Clip({ src, children }: { src: string; children: ReactNode }) {
  const video = useRef<HTMLVideoElement>(null);
  const [playing, setPlaying] = useState(false);
  const [stopped, setStopped] = useState<boolean>();

  useEffect(() => {
    const clip = video.current!;
    clip.muted = true;
    if (stopped ?? matchMedia("(prefers-reduced-motion: reduce)").matches) return clip.pause();
    const seen = new IntersectionObserver(
      ([{ isIntersecting }]) => (isIntersecting ? clip.play().catch(() => {}) : clip.pause()),
      { threshold: 0.4 },
    );
    seen.observe(clip);
    return () => seen.disconnect();
  }, [stopped]);

  return (
    <div className={s.clip}>
      {children}
      <video
        ref={video}
        src={src}
        muted
        loop
        playsInline
        preload="none"
        tabIndex={-1}
        aria-hidden="true"
        onPlay={() => setPlaying(true)}
        onPause={() => setPlaying(false)}
      />
      <button type="button" aria-label={playing ? "Pause" : "Play"} onClick={() => setStopped(playing)}>
        <span>
          <Icon name={playing ? "pause" : "play"} />
        </span>
      </button>
    </div>
  );
}
