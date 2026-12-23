import React from "react";
import { useDocsSidebar } from "@docusaurus/plugin-content-docs/client";
import { useLocation } from "@docusaurus/router";
import type { Props } from "@theme/DocRoot/Layout";
import Pages from "@site/src/components/pages";

export default function DocRootLayout({ children }: Props) {
  const sidebar = useDocsSidebar();
  const { pathname } = useLocation();
  return (
    <div className="ld-manual">
      {sidebar && <Pages items={sidebar.items} path={pathname} />}
      <main className="ld-page">{children}</main>
    </div>
  );
}
