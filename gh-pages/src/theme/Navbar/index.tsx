import React from "react";
import { Lid, SECTIONS, Top } from "@site/src/components/shell";
import { useSection } from "@site/src/components/use-section";

export default function Navbar() {
  const { home, at } = useSection();
  if (home) return null;
  return (
    <>
      <Top covers={Math.max(0, at)} />
      {SECTIONS.slice(0, at + 1).map(({ id }, i) => (
        <Lid key={id} i={i} current={i === at} />
      ))}
    </>
  );
}
