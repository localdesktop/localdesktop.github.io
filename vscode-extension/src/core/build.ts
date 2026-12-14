import * as fs from "node:fs";
import { buildEnv, findCargoTool, type ToolPaths } from "./env";
import { LdError } from "./errors";
import { spawnLines } from "./exec";
import { findApk, type Profile } from "./workspace";

export interface BuildCommand {
  command: string;
  args: string[];
  cwd: string;
  env: NodeJS.ProcessEnv;
}

export interface BuildOptions {
  format?: "apk" | "aab";
  /** `--debuggable` / `--no-debuggable`; unset = cargo apk's default (debuggable unless release). */
  debuggable?: boolean;
}

/** The `cargo apk` invocation used everywhere (editor task, MCP, CLI). Only arm64 is built. */
export function apkCommand(root: string, profile: Profile, opts: BuildOptions = {}, paths: ToolPaths = {}, env: NodeJS.ProcessEnv = process.env): BuildCommand {
  const cargo = findCargoTool("cargo", env);
  if (!cargo) throw new LdError("CARGO_MISSING", "cargo was not found.", "Install Rust with rustup (https://rustup.rs), then `rustup target add aarch64-linux-android`.");
  const args = ["apk"];
  if (profile === "release") args.push("--release");
  if (opts.format === "aab") args.push("--aab");
  if (opts.debuggable !== undefined) args.push(opts.debuggable ? "--debuggable" : "--no-debuggable");
  return { command: cargo, args, cwd: root, env: buildEnv(paths, env) };
}

export interface RustDiagnostic {
  severity: "error" | "warning";
  message: string;
  file?: string;
  line?: number;
  column?: number;
}

/** Extracts rustc diagnostics ("error[E0308]: …" followed by " --> file:line:col"). */
export function parseRustDiagnostics(output: string): RustDiagnostic[] {
  const diags: RustDiagnostic[] = [];
  const lines = output.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const head = /^(error|warning)(?:\[[A-Z0-9]+\])?: (.+)$/.exec(lines[i]!);
    if (!head) continue;
    if (/^(aborting due to|could not compile|build failed)/.test(head[2]!) || /generated \d+ warnings?/.test(head[2]!)) continue;
    const d: RustDiagnostic = { severity: head[1] as "error" | "warning", message: head[2]! };
    const loc = /^\s*-->\s*(.+?):(\d+):(\d+)/.exec(lines[i + 1] ?? "");
    if (loc) {
      d.file = loc[1];
      d.line = parseInt(loc[2]!, 10);
      d.column = parseInt(loc[3]!, 10);
    }
    diags.push(d);
  }
  return diags;
}

export interface BuildResult {
  ok: boolean;
  exitCode: number | null;
  apk?: string;
  diagnostics: RustDiagnostic[];
  tail: string;
  durationMs: number;
}

/** Runs `cargo apk` outside the editor (MCP/CLI), streaming output to `onLine`. */
export async function runBuild(
  root: string,
  profile: Profile,
  opts: BuildOptions & { paths?: ToolPaths; onLine?: (line: string) => void; signal?: AbortSignal } = {},
): Promise<BuildResult> {
  const cmd = apkCommand(root, profile, opts, opts.paths);
  const started = Date.now();
  const all: string[] = [];
  const proc = spawnLines(
    cmd.command,
    cmd.args,
    (line) => {
      all.push(line);
      opts.onLine?.(line);
    },
    {
      cwd: cmd.cwd,
      env: cmd.env,
      onStderr: (text) => {
        for (const line of text.split(/\r?\n/)) {
          if (!line) continue;
          all.push(line);
          opts.onLine?.(line);
        }
      },
    },
  );
  const onAbort = () => proc.kill();
  opts.signal?.addEventListener("abort", onAbort, { once: true });
  const exitCode = await proc.done;
  opts.signal?.removeEventListener("abort", onAbort);
  const text = all.join("\n");
  // cargo apk prints the package path last.
  const printed = all.map((l) => l.trim()).filter((l) => /\.(apk|aab)$/.test(l) && fs.existsSync(l)).pop();
  const apk = exitCode === 0 ? (printed ?? findApk(root, profile, started - 1000)) : undefined;
  return {
    ok: exitCode === 0,
    exitCode,
    apk,
    diagnostics: parseRustDiagnostics(text),
    tail: all.slice(-50).join("\n"),
    durationMs: Date.now() - started,
  };
}
