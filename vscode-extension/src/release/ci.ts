import * as vscode from "vscode";
import { LdError } from "../core/errors";
import type { Services } from "../extension/services";
import type { GitHubClient } from "../github/client";
import { githubRemote, type GitRepository } from "../extension/git";
import type { ReleasesStore, TrackedRun } from "./store";
import { isRunActive } from "./types";

/** Starts a workflow and returns the id of its run. */
export async function dispatchWorkflow(
  c: GitHubClient,
  workflow: string,
  ref: string,
  inputs?: Record<string, string | boolean>,
): Promise<number | undefined> {
  const { data } = await c.rest.request("POST /repos/{owner}/{repo}/actions/workflows/{workflow_id}/dispatches", {
    ...c.params,
    workflow_id: workflow,
    ref,
    inputs,
    return_run_details: true,
  } as never);
  return (data as { workflow_run_id?: number } | undefined)?.workflow_run_id;
}

/** Pushes the checked out branch: to its upstream, or the first time to the repository on GitHub. */
export async function pushBranch(c: GitHubClient, repo: GitRepository): Promise<void> {
  const { name, upstream } = repo.state.HEAD!;
  const remote = upstream?.remote ?? githubRemote(repo, c.repo.owner)?.name ?? "origin";
  await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: `Pushing ${name}…` }, () =>
    repo.push(remote, name, !upstream),
  );
}

/**
 * One-click CI build of the current branch: makes sure the branch is on GitHub, dispatches
 * build.yml, and tracks the run (status bar + notification with Download/Install when done).
 */
export async function buildApkOnCi(s: Services, store: ReleasesStore, debugApk: boolean): Promise<void> {
  const c = await s.github.client();
  const repo = store.gitRepo;
  const head = repo?.state.HEAD;
  const branch = head?.name;
  if (!repo || !branch) {
    throw new LdError("COMMAND_FAILED", "Check out a branch first (detached HEAD or no git repository).");
  }

  if (repo.state.workingTreeChanges.length + repo.state.indexChanges.length > 0) {
    const go = await vscode.window.showWarningMessage(
      `CI builds what's pushed to ${branch}; your uncommitted changes won't be included.`,
      "Build Anyway",
    );
    if (!go) return;
  }
  if (!head.upstream || (head.ahead ?? 0) > 0) {
    const why = !head.upstream ? `${branch} isn't on GitHub yet` : `${branch} has ${head.ahead} unpushed commit(s)`;
    const choice = await vscode.window.showWarningMessage(`${why}. Push before building?`, "Push and Build", "Build Pushed Version");
    if (!choice) return;
    if (choice === "Push and Build") {
      await pushBranch(c, repo);
    } else if (!head.upstream) {
      return;
    }
  }

  const dispatchedAt = new Date().toISOString();
  const id = await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Notification, title: `Starting a CI build of ${branch}…` },
    () => dispatchWorkflow(c, "build.yml", branch, { include_debug_apk: debugApk }),
  );
  if (!id) {
    store.refresh("runs");
    throw new LdError("COMMAND_FAILED", "The build was started, but GitHub didn't say which run it is.", "Look for it under Recent runs.");
  }
  await store.track({ id, branch, dispatchedAt, debugApk });
  s.output.info(`Dispatched build.yml on ${branch}: run ${id}`);
}

/** Status bar spinner while dispatched builds run; notifications when they finish. */
export class RunTracker implements vscode.Disposable {
  private readonly item: vscode.StatusBarItem;
  private readonly subs: vscode.Disposable[] = [];

  constructor(
    private readonly s: Services,
    private readonly store: ReleasesStore,
    private readonly onReady: (tracked: TrackedRun, action: "download" | "install") => Promise<void>,
  ) {
    this.item = vscode.window.createStatusBarItem("localdesktop.ciBuild", vscode.StatusBarAlignment.Left, 49);
    this.item.name = "Local Desktop CI build";
    this.subs.push(
      store.onDidChange(() => this.render()),
      store.onDidFinishTrackedRun((t) => void this.notify(t)),
    );
    this.render();
  }

  private render(): void {
    const active = this.store.snapshot.tracked.filter((t) => !t.run || isRunActive(t.run));
    if (!active.length) {
      this.item.hide();
      return;
    }
    const first = active[0]!;
    this.item.text = `$(sync~spin) CI: ${first.branch}${active.length > 1 ? ` +${active.length - 1}` : ""}`;
    this.item.tooltip = `Building APK on GitHub Actions (${first.run?.status ?? "queued"}). Click to open the run.`;
    this.item.command = first.run ? { command: "vscode.open", title: "Open run", arguments: [vscode.Uri.parse(first.run.html_url)] } : undefined;
    this.item.show();
  }

  private async notify(t: TrackedRun): Promise<void> {
    const run = t.run!;
    if (run.conclusion === "success") {
      const apk = t.artifacts?.some((a) => /\.apk$/i.test(a.name));
      const actions = apk ? (this.s.devices.devices.some((d) => d.state === "device") ? ["Install on Device", "Download"] : ["Download"]) : ["Open Run"];
      const choice = await vscode.window.showInformationMessage(`CI build of ${t.branch} finished${apk ? " — APK ready" : ""}.`, ...actions);
      if (choice === "Install on Device") await this.onReady(t, "install");
      else if (choice === "Download") await this.onReady(t, "download");
      else if (choice === "Open Run") await vscode.env.openExternal(vscode.Uri.parse(run.html_url));
    } else {
      const choice = await vscode.window.showErrorMessage(`CI build of ${t.branch} ${run.conclusion ?? "failed"}.`, "Open Run");
      if (choice) await vscode.env.openExternal(vscode.Uri.parse(run.html_url));
    }
  }

  dispose(): void {
    this.subs.forEach((d) => d.dispose());
    this.item.dispose();
  }
}
