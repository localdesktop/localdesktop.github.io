import React, { useEffect, useRef } from "react";
import DocSidebarItems from "@theme/DocSidebarItems";
import type { PropSidebarItem } from "@docusaurus/plugin-content-docs";

export default function Pages({ items, path }: { items: readonly PropSidebarItem[]; path: string }) {
  const nav = useRef<HTMLElement>(null);
  useEffect(() => {
    const link = nav.current?.querySelector<HTMLElement>("[aria-current]");
    if (link) nav.current!.scrollTo(link.offsetLeft - 16, link.offsetTop - nav.current!.clientHeight / 2);
  }, [path]);
  return (
    <nav className="menu thin-scrollbar" aria-label="Pages" ref={nav}>
      <ul className="menu__list">
        <DocSidebarItems items={items} activePath={path} level={1} />
      </ul>
    </nav>
  );
}
