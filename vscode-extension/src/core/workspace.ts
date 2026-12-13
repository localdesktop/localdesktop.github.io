import { execFileSync } from "node:child_process";
import * as fs from "node:fs";
import * as path from "node:path";
import { findCargoTool } from "./env";
import { LdError } from "./errors";

export type Profile = "debug" | "release";

export interface AppInfo {
  /** Repository root (contains Cargo.toml and src/android/AndroidManifest.xml). */
  root: string;
  /** Android package name, read from AndroidManifest.xml (never hardcoded: it was renamed once already). */
  packageName: string;
  /** Cargo package version (also the Android versionName). */
  version?: string;
  /** Native library name without lib prefix / .so suffix. */
  libName: string;
}

export const ANDROID_MANIFEST = path.join("src", "android", "AndroidManifest.xml");

/** Walks up from `start` to the directory holding Cargo.toml and src/android/AndroidManifest.xml. */
export function findRepoRoot(start: string): string | undefined {
  let dir = path.resolve(start);
  for (;;) {
    if (fs.existsSync(path.join(dir, "Cargo.toml")) && fs.existsSync(path.join(dir, ANDROID_MANIFEST))) return dir;
    const parent = path.dirname(dir);
    if (parent === dir) return undefined;
    dir = parent;
  }
}

export function requireRepoRoot(start: string): string {
  const root = findRepoRoot(start);
  if (!root) {
    throw new LdError(
      "WORKSPACE_NOT_FOUND",
      `Not inside the Local Desktop repository (no Cargo.toml + ${ANDROID_MANIFEST} above ${start}).`,
      "Run from a checkout of localdesktop/localdesktop.github.io, or pass --root.",
    );
  }
  return root;
}

/** The `package` attribute of `<manifest>` in AndroidManifest.xml. */
export function parseManifestPackage(xml: string): string | undefined {
  const tag = /<manifest\b[^>]*>/.exec(xml.replace(/<!--[\s\S]*?-->/g, ""));
  const m = tag && /\spackage\s*=\s*(["'])([^"']*)\1/.exec(tag[0]);
  return m?.[2] || undefined;
}

/** Reads `[package]` name/version and `[lib]` name from Cargo.toml without a TOML parser. */
export function parseCargoToml(text: string): { name?: string; version?: string; libName?: string } {
  const sections = new Map<string, string>();
  let current = "";
  for (const line of text.split(/\r?\n/)) {
    // [[bin]] array tables get their own (unused) section so their `name` never leaks into [lib].
    const header = /^\s*(\[\[?)([^\]]+)\]\]?\s*$/.exec(line);
    if (header) {
      current = header[1] === "[[" ? `[[${header[2]!.trim()}]]` : header[2]!.trim();
      continue;
    }
    sections.set(current, (sections.get(current) ?? "") + line + "\n");
  }
  const field = (section: string, key: string) => {
    const body = sections.get(section);
    if (!body) return undefined;
    const m = new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m").exec(body);
    return m?.[1];
  };
  return { name: field("package", "name"), version: field("package", "version"), libName: field("lib", "name") };
}

export function readAppInfo(root: string): AppInfo {
  const manifestPath = path.join(root, ANDROID_MANIFEST);
  const pkg = parseManifestPackage(fs.readFileSync(manifestPath, "utf8"));
  if (!pkg) throw new LdError("WORKSPACE_NOT_FOUND", `No <manifest package="..."> in ${manifestPath}`);
  const cargo = parseCargoToml(fs.readFileSync(path.join(root, "Cargo.toml"), "utf8"));
  const libName = (cargo.libName ?? cargo.name ?? "localdesktop").replace(/-/g, "_");
  return { root, packageName: pkg, version: cargo.version, libName };
}

const targetDirs = new Map<string, string>();

/** Cargo's target directory as `cargo metadata` reports it (honours CARGO_TARGET_DIR and cargo config). */
export function targetDir(root: string, env: NodeJS.ProcessEnv = process.env): string {
  const key = `${root}\0${env.CARGO_TARGET_DIR ?? ""}`;
  const cached = targetDirs.get(key);
  if (cached) return cached;
  const cargo = findCargoTool("cargo", env);
  if (cargo) {
    try {
      const out = execFileSync(cargo, ["metadata", "--format-version", "1", "--no-deps"], { cwd: root, env, timeout: 30_000, stdio: ["ignore", "pipe", "ignore"], maxBuffer: 64 << 20 });
      const dir = (JSON.parse(out.toString("utf8")) as { target_directory?: unknown }).target_directory;
      if (typeof dir === "string" && dir) {
        targetDirs.set(key, dir);
        return dir;
      }
    } catch {
      // no cargo or a broken Cargo.toml: fall back to the default
    }
  }
  const t = env.CARGO_TARGET_DIR;
  return t ? path.resolve(root, t) : path.join(root, "target");
}

export interface BuildArtifacts {
  /** Candidate APKs, best first. */
  apkCandidates: string[];
  /** Directories holding unstripped .so files for LLDB / symbolization, best first. */
  symbolDirs: string[];
}

/** Where `cargo apk` writes the package and cargo leaves the app library (unstripped in debug). */
export function buildArtifacts(root: string, profile: Profile, env: NodeJS.ProcessEnv = process.env): BuildArtifacts {
  const target = targetDir(root, env);
  let name = "localdesktop";
  try {
    name = parseCargoToml(fs.readFileSync(path.join(root, "Cargo.toml"), "utf8")).name ?? name;
  } catch {
    // keep the default
  }
  return {
    apkCandidates: [path.join(target, "apk", profile, `${name}.apk`)],
    symbolDirs: [path.join(target, "aarch64-linux-android", profile), path.join(root, "assets", "libs", "arm64-v8a")],
  };
}

/** Newest existing APK among the candidates (optionally only those modified after `since`). */
export function findApk(root: string, profile: Profile, since?: number): string | undefined {
  let best: { p: string; mtime: number } | undefined;
  for (const p of buildArtifacts(root, profile).apkCandidates) {
    try {
      const st = fs.statSync(p);
      if (since !== undefined && st.mtimeMs < since) continue;
      if (!best || st.mtimeMs > best.mtime) best = { p, mtime: st.mtimeMs };
    } catch {
      // missing candidate
    }
  }
  return best?.p;
}

/** Per-workspace scratch directory for state, logs, screenshots and recordings (gitignored). */
export function localDir(root: string, ...sub: string[]): string {
  const dir = path.join(root, ".localdesktop", ...sub);
  fs.mkdirSync(dir, { recursive: true });
  return dir;
}
