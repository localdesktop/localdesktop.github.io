import { describe, expect, it } from "vitest";
import { isNonAppOnly } from "../../src/release/exemptPaths";

describe("exempt paths", () => {
  it("classifies PR file lists", () => {
    expect(isNonAppOnly([{ filename: "gh-pages/blog/x.md" }, { filename: "vscode-extension/src/a.ts" }, { filename: ".mcp.json" }])).toBe(true);
    expect(isNonAppOnly([{ filename: "gh-pages/blog/x.md" }, { filename: "src/lib.rs" }])).toBe(false);
    expect(isNonAppOnly([{ filename: "gh-pages/x.md", previous_filename: "src/x.md" }])).toBe(false);
    expect(isNonAppOnly([])).toBe(false);
  });
});
