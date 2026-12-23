import { useLocation } from "@docusaurus/router";
import { SECTIONS } from "./shell";

export function useSection() {
  const { pathname } = useLocation();
  return { home: pathname === "/", at: SECTIONS.findIndex(({ under }) => under && pathname.startsWith(under)) };
}
