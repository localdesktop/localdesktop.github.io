import React, { useEffect, useState } from "react";
import Link from "@docusaurus/Link";
import type { Feed } from "../types";
import PixelIcon from "./pixel-icon";
import styles from "./news-ticker.module.css";

export default function NewsTicker() {
  const [latest, setLatest] = useState<{ title: string; url: string } | null>(null);

  useEffect(() => {
    fetch("/blog/feed.json")
      .then((response) => response.json() as Promise<Feed>)
      .then((feed) => {
        const item = feed.items[0];
        if (item) setLatest({ title: item.title, url: new URL(item.url).pathname });
      })
      .catch(() => {});
  }, []);

  return (
    <div className={styles.ticker}>
      <div className={`container ${styles.inner}`}>
        <span className={styles.badge}>
          <PixelIcon name="news" size={2} />
          News
        </span>
        <Link className={styles.title} to={latest?.url ?? "/blog"}>
          {latest?.title ?? "Release notes, deep dives and milestones"}
        </Link>
        <Link className={styles.all} to="/blog">
          All news &rarr;
        </Link>
      </div>
    </div>
  );
}
