import React from "react";
import { Lid, SECTIONS } from "@site/src/components/shell";
import { useSection } from "@site/src/components/use-section";

export default function Footer() {
  const { at } = useSection();
  return SECTIONS.map(({ id }, i) => i > at && <Lid key={id} i={i} current={false} />);
}
