import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { checkDigest, formatBytes } from "../../src/release/artifacts";
import { detectConflict, draftFromCommits, hashText } from "../../src/release/notes";
import { playRunFor, relativeTime } from "../../src/release/runs";
import type { WorkflowRun } from "../../src/release/types";

describe("artifact digests", () => {
  const sha = createHash("sha256").update("apk").digest("hex");
  it("verifies sha256 digests", () => {
    expect(checkDigest(`sha256:${sha}`, sha)).toBe("verified");
    expect(checkDigest(`sha256:${sha.toUpperCase()}`, sha)).toBe("verified");
    expect(checkDigest(`sha256:${"0".repeat(64)}`, sha)).toBe("mismatch");
    expect(checkDigest(null, sha)).toBe("unverified");
    expect(checkDigest("md5:abc", sha)).toBe("unverified");
  });
  it("formats sizes", () => {
    expect(formatBytes(7954741)).toBe("7.6 MB");
    expect(formatBytes(512)).toBe("512 B");
  });
});

describe("release notes editing", () => {
  const a = { updatedAt: "2026-10-20T10:00:00Z", bodyHash: hashText("one") };
  it("ignores unrelated updates (labels) and flags body changes", () => {
    expect(detectConflict(a, a)).toBe(false);
    expect(detectConflict(a, { updatedAt: "2026-10-20T11:00:00Z", bodyHash: hashText("one") })).toBe(false);
    expect(detectConflict(a, { updatedAt: "2026-10-20T11:00:00Z", bodyHash: hashText("two") })).toBe(true);
    expect(detectConflict(undefined, a)).toBe(false);
  });
  it("compares bodies for releases (no updated_at)", () => {
    expect(detectConflict({ updatedAt: "", bodyHash: hashText("x") }, { updatedAt: "", bodyHash: hashText("y") })).toBe(true);
    expect(detectConflict({ updatedAt: "", bodyHash: hashText("x") }, { updatedAt: "", bodyHash: hashText("x\r\n".trimEnd()) })).toBe(false);
  });
  it("drafts notes from commit subjects", () => {
    expect(
      draftFromCommits(["fix: touch scaling\n\nbody", "chore: set version to v2.1.2", "Merge branch 'main' into x", "fix: touch scaling", "feat: shortcuts"], "v2.1.1"),
    ).toBe("## What's changed since v2.1.1\n\n- fix: touch scaling\n- feat: shortcuts\n");
  });
});

describe("runs", () => {
  const run = (over: Partial<WorkflowRun>): WorkflowRun => ({
    id: 1,
    display_title: "",
    event: "release",
    status: "completed",
    conclusion: "failure",
    head_branch: null,
    head_sha: "abc",
    path: ".github/workflows/google-play-console.yml",
    run_number: 1,
    html_url: "",
    created_at: "",
    updated_at: "",
    ...over,
  });
  it("matches Play runs to releases", () => {
    const rel = { tag_name: "v2.1.1", name: "Local Desktop v2.1.1" };
    expect(playRunFor(rel, [run({ id: 2, head_branch: "v2.1.0" }), run({ id: 3, head_branch: "v2.1.1" })])?.id).toBe(3);
    expect(playRunFor(rel, [run({ id: 4, event: "workflow_dispatch", display_title: "Upload v2.1.1 to Google Play" })])?.id).toBe(4);
    expect(playRunFor(rel, [run({ id: 5, event: "workflow_dispatch", display_title: "Upload latest release to Google Play" })])).toBeUndefined();
  });
  it("formats relative times", () => {
    const now = Date.parse("2026-10-20T12:00:00Z");
    expect(relativeTime("2026-10-20T11:59:30Z", now)).toBe("just now");
    expect(relativeTime("2026-10-20T11:30:00Z", now)).toBe("30 min ago");
    expect(relativeTime("2026-10-20T10:00:00Z", now)).toBe("2 h ago");
    expect(relativeTime("2026-08-11T21:12:02Z", now)).toBe("2 mo ago");
    expect(relativeTime("2026-10-01T12:00:00Z", now)).toBe("19 days ago");
  });
});
