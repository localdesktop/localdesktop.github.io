import React, { type ReactNode } from "react";
import Layout from "@theme-original/Layout";
import type LayoutType from "@theme/Layout";
import type { WrapperProps } from "@docusaurus/types";
import { useLocation } from "@docusaurus/router";
import Head from "@docusaurus/Head";
import { css } from "@site/src/components/shell";
import { useSection } from "@site/src/components/use-section";

type Props = WrapperProps<typeof LayoutType>;

const THIN_PAGE_PATHS = new Set([
  "/blog/2025/07/08/thank-you-for-100-github-stars",
  "/blog/2026/04/07/thank-you-new-contributors",
  "/docs/developer/bug-cheat-sheet/android-debug",
  "/docs/developer/bug-cheat-sheet/pacman-progress",
  "/docs/developer/bug-cheat-sheet/xkb-error",
]);

const GENERATED_LISTING_PAGE_PATHS = new Set([
  "/blog/archive",
  "/blog/authors",
  "/blog/tags",
]);

const GENERATED_LISTING_PAGE_PREFIXES = ["/blog/tags/"];

export default function LayoutWrapper(props: Props): ReactNode {
  const location = useLocation();
  const { home, at } = useSection();

  const pathname = location.pathname.replace(/\/$/, "") || "/";
  const isNoindexPage =
    THIN_PAGE_PATHS.has(pathname) ||
    GENERATED_LISTING_PAGE_PATHS.has(pathname) ||
    GENERATED_LISTING_PAGE_PREFIXES.some((prefix) => pathname.startsWith(prefix));

  return (
    <div className="ld" style={css({ "--j": Math.max(0, at) })}>
      {isNoindexPage && (
        <Head>
          <meta name="robots" content="noindex" />
        </Head>
      )}
      <Layout {...props} noFooter={home} wrapperClassName={home ? "ld-home" : "ld-paper"} />
    </div>
  );
}
