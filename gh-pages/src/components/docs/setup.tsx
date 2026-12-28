import React, { useEffect, useState, type ReactNode } from "react";

/** How to install the app, or what it does right now if it shows this page while it sets up. */
export default function Setup({ children }: { children: ReactNode }) {
  const [running, setRunning] = useState(false);
  useEffect(() => setRunning("embedded" in document.documentElement.dataset), []);
  if (!running) return children;
  return (
    <>
      <p>If you are seeing this page, Local Desktop is setting itself up in the background:</p>
      <ul>
        <li>It downloads Arch Linux ARM and unpacks it.</li>
        <li>It installs the desktop you chose. Your apps follow once it has opened.</li>
      </ul>
      <p>
        This takes 10 to 30 minutes. <strong>Keep the app open.</strong> If it was closed, open it again: it continues
        where it stopped. <strong>Log</strong> shows what it does right now.
      </p>
      <p>
        Meanwhile, get to know your desktop. You can come back to this page at any time, on{" "}
        <a href="https://localdesktop.github.io">localdesktop.github.io</a>.
      </p>
    </>
  );
}
