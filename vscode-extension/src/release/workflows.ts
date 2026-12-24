import * as vscode from "vscode";
import type { GitHubClient } from "../github/client";

/** Workflows the one-click actions dispatch. Forks may not have all of them. */
const WORKFLOWS = {
  build: "build.yml",
  play: "google-play-console.yml",
  pages: "gh-pages.yml",
};

/** Sets the `localdesktop.workflows.<key>` context keys, so menus hide actions a fork can't run. */
export async function updateWorkflowContext(c: GitHubClient | undefined): Promise<void> {
  await Promise.all(
    Object.entries(WORKFLOWS).map(async ([key, workflow_id]) => {
      let present = c !== undefined;
      try {
        await c?.rest.actions.getWorkflow({ ...c.params, workflow_id });
      } catch (e) {
        // Only a 404 means missing; other errors shouldn't hide actions.
        present = (e as { status?: number }).status !== 404;
      }
      await vscode.commands.executeCommand("setContext", `localdesktop.workflows.${key}`, present);
    }),
  );
}
