import { createHash } from "node:crypto";
import * as fs from "node:fs";
import * as path from "node:path";
import { LdError } from "../core/errors";
import type { Artifact, ReleaseAsset } from "./types";

/**
 * `digest` fields look like "sha256:<hex>". Returns "verified", "mismatch" or "unverified" (no
 * digest published, e.g. artifacts uploaded before GitHub added digests).
 */
export function checkDigest(expected: string | null | undefined, actualSha256Hex: string): "verified" | "mismatch" | "unverified" {
  if (!expected) return "unverified";
  const m = /^sha256:([0-9a-f]{64})$/i.exec(expected.trim());
  if (!m) return "unverified";
  return m[1]!.toLowerCase() === actualSha256Hex.toLowerCase() ? "verified" : "mismatch";
}

export function sha256Of(file: string): string {
  return createHash("sha256").update(fs.readFileSync(file)).digest("hex");
}

interface RemoteFile {
  name: string;
  size: number;
  digest?: string | null;
  url: string;
  accept: string;
}

/** build.yml uploads its artifacts with `archive: false`, so they download as the file itself, not as a zip. */
export function artifactFile(a: Artifact): RemoteFile {
  return { name: a.name, size: a.size_in_bytes, digest: a.digest, url: a.archive_download_url, accept: "application/vnd.github+json" };
}

export function assetFile(a: ReleaseAsset): RemoteFile {
  return { name: a.name, size: a.size, digest: a.digest, url: a.url, accept: "application/octet-stream" };
}

interface DownloadOptions {
  token: string;
  destDir: string;
  onProgress: (received: number, total: number) => void;
  signal: AbortSignal;
}

const API_HEADERS = { "X-GitHub-Api-Version": "2022-11-28", "User-Agent": "localdesktop-vscode" };

/**
 * Follows GitHub's 302 to the storage URL by hand: the signed blob URL must be fetched WITHOUT the
 * Authorization header (it's only valid for a minute and rejects extra credentials).
 */
async function fetchViaRedirect(apiUrl: string, accept: string, token: string, signal: AbortSignal): Promise<Response> {
  const first = await fetch(apiUrl, {
    headers: { ...API_HEADERS, Accept: accept, Authorization: `Bearer ${token}` },
    redirect: "manual",
    signal,
  });
  if (first.status >= 300 && first.status < 400) {
    const location = first.headers.get("location");
    if (!location) throw new LdError("COMMAND_FAILED", `GitHub redirected without a location (${apiUrl})`);
    const blob = await fetch(location, { headers: { "User-Agent": API_HEADERS["User-Agent"] }, signal });
    if (!blob.ok) throw new LdError("COMMAND_FAILED", `Download failed: HTTP ${blob.status}`);
    return blob;
  }
  if (first.status === 410) throw new LdError("COMMAND_FAILED", "This artifact has expired.", "Rebuild it with “Build APK on CI”.");
  if (!first.ok) throw new LdError("COMMAND_FAILED", `Download failed: HTTP ${first.status} ${await first.text().catch(() => "")}`.trim());
  return first;
}

/** Downloads a file, or reuses the copy from an earlier download, and returns its path. */
export async function download(remote: RemoteFile, opts: DownloadOptions): Promise<string> {
  const file = path.join(opts.destDir, remote.name);
  if (fs.existsSync(file) && checkDigest(remote.digest, sha256Of(file)) === "verified") return file;
  const res = await fetchViaRedirect(remote.url, remote.accept, opts.token, opts.signal);
  fs.mkdirSync(opts.destDir, { recursive: true });
  const tmp = `${file}.part`;
  const hash = createHash("sha256");
  const out = fs.createWriteStream(tmp);
  const total = Number(res.headers.get("content-length")) || remote.size;
  let received = 0;
  try {
    const reader = res.body!.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      hash.update(value);
      received += value.length;
      opts.onProgress(received, total);
      if (!out.write(value)) await new Promise<void>((r) => out.once("drain", () => r()));
    }
    await new Promise<void>((resolve, reject) => out.end((err?: Error | null) => (err ? reject(err) : resolve())));
  } catch (e) {
    out.destroy();
    fs.rmSync(tmp, { force: true });
    throw e;
  }
  if (checkDigest(remote.digest, hash.digest("hex")) === "mismatch") {
    fs.rmSync(tmp, { force: true });
    throw new LdError("COMMAND_FAILED", `Checksum mismatch for ${remote.name}; the download was discarded.`);
  }
  fs.renameSync(tmp, file);
  return file;
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}
