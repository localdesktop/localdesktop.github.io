import React, { useEffect, useState } from "react";
import Head from "@docusaurus/Head";
import Link from "@docusaurus/Link";
import useBrokenLinks from "@docusaurus/useBrokenLinks";
import useDocusaurusContext from "@docusaurus/useDocusaurusContext";
import { usePluginData } from "@docusaurus/useGlobalData";
import type { PropSidebarItem } from "@docusaurus/plugin-content-docs";
import Layout from "@theme/Layout";
import Heading from "@theme/Heading";
import MDXContent from "@theme/MDXContent";
import GettingStarted from "@site/docs/user/01-getting-started.md";
import Pages from "@site/src/components/pages";
import Posts, { type Post } from "@site/src/components/posts";
import { Lid, SECTIONS, Top, css } from "@site/src/components/shell";
import Stack from "@site/src/components/stack";

const DESCRIPTION =
  "Local Desktop is a free, open-source Android app that runs a full Arch Linux desktop on phones and tablets, without root.";

type HomeData = { user: PropSidebarItem[]; developer: PropSidebarItem[]; posts: Post[] };

function usePlace() {
  const [place, setPlace] = useState({ at: -1, stuck: 0 });
  useEffect(() => {
    const look = () => {
      const parts = SECTIONS.map(({ id }) => document.getElementById(id)!);
      const top = (part: HTMLElement) => part.getBoundingClientRect().top;
      const at = parts.filter((part) => top(part) <= innerHeight / 2).length - 1;
      const under = (part: HTMLElement) => top(part) <= parseFloat(getComputedStyle(part).scrollMarginTop) + 2;
      const stuck = Math.max(0, parts.filter(under).length - 1);
      setPlace((old) => (old.at === at && old.stuck === stuck ? old : { at, stuck }));
    };
    look();
    addEventListener("scroll", look, { passive: true });
    addEventListener("resize", look);
    return () => {
      removeEventListener("scroll", look);
      removeEventListener("resize", look);
    };
  }, []);
  return place;
}

export default function Home() {
  const { customFields } = useDocusaurusContext().siteConfig;
  const downloadUrl = customFields!.downloadUrl as string;
  const repositoryUrl = customFields!.repositoryUrl as string;
  const { user, developer, posts } = usePluginData("home-data") as HomeData;
  const { at, stuck } = usePlace();
  const { collectAnchor } = useBrokenLinks();
  SECTIONS.forEach(({ id }) => collectAnchor(id));

  const parts = [
    <div className="ld-manual">
      <Pages items={user} path={SECTIONS[0].to} />
      <article className="ld-page markdown">
        <Heading as="h2" className="ld-title">
          Getting started
        </Heading>
        <MDXContent>
          <GettingStarted />
        </MDXContent>
      </article>
    </div>,
    <div className="container">
      <Heading as="h2" className="ld-title">
        Developer manual
      </Heading>
      <div className="ld-links">
        {developer.map((item) => {
          const page = item.type === "category" ? item.items[0] : item;
          return (
            item.type !== "html" &&
            page.type === "link" && (
              <Link key={page.href} to={page.href}>
                {item.label}
              </Link>
            )
          );
        })}
      </div>
    </div>,
    <div className="container">
      <Heading as="h2" className="ld-title">
        News
      </Heading>
      <Posts posts={posts} />
      <div className="ld-links">
        <Link to="/blog">All news</Link>
      </div>
    </div>,
    <div className="container">
      <div className="row">
        <div className="col">
          <Heading as="h2" className="ld-title">
            Download
          </Heading>
          <ul>
            <li>Android 7 or newer</li>
            <li>64-bit ARM chip (arm64)</li>
            <li>5 GB of free storage</li>
          </ul>
          <Link className="ld-get" to={downloadUrl}>
            Download the APK
          </Link>
          <div className="ld-links">
            <Link to={repositoryUrl}>GitHub</Link>
            <Link to={`${repositoryUrl}/issues`}>Report a bug</Link>
            <Link to="/support-us">Support us</Link>
            <Link to="/about">About</Link>
            <Link to="/privacy">Privacy</Link>
          </div>
        </div>
        <div className="col">
          <Heading as="h2" className="ld-title">
            More from us
          </Heading>
          <div className="ld-links margin-top--none">
            <Link to="https://localdesktop.github.io/arcade/">
              <img src="/img/arcade.webp" alt="" />
              Arcade
              <small>PC games on Android</small>
            </Link>
            <Link to="https://slop-war.com">
              <img src="/img/slop-war.webp" alt="" />
              Slop War
              <small>Browser strategy game</small>
            </Link>
          </div>
        </div>
      </div>
    </div>,
  ];

  return (
    <Layout title="Linux desktop on Android, without root" description={DESCRIPTION}>
      <Head>
        <meta property="og:type" content="website" />
        <meta property="og:url" content="https://localdesktop.github.io/" />
        <script type="application/ld+json">
          {JSON.stringify({
            "@context": "https://schema.org",
            "@type": "SoftwareApplication",
            name: "Local Desktop",
            applicationCategory: "DeveloperApplication",
            operatingSystem: "Android",
            description: DESCRIPTION,
            url: "https://localdesktop.github.io/",
            downloadUrl,
            codeRepository: repositoryUrl,
            license: "https://github.com/localdesktop/localdesktop.github.io/blob/main/LICENSE",
            offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
          })}
        </script>
      </Head>
      <Top covers={stuck} clear={at < 0} />
      <main>
        <Stack>
          <Heading as="h1">Run a real Linux desktop on Android.</Heading>
          <Link className="ld-get" to={downloadUrl}>
            Download the APK
          </Link>
          <Link className="ld-get ld-get--star" to={repositoryUrl}>
            Star us on GitHub
          </Link>
        </Stack>
        {SECTIONS.map(({ id, label }, i) => (
          <React.Fragment key={id}>
            <Lid i={i} current={i === at} here />
            <section id={id} className="ld-paper" style={css({ "--j": i })} aria-label={label}>
              {parts[i]}
            </section>
          </React.Fragment>
        ))}
      </main>
    </Layout>
  );
}
