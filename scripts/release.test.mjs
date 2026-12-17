import { describe, expect, it } from "vitest";
import { compareSemver, resolveNextVersion, rollChangelog } from "./release.mjs";

describe("scripts/release.mjs", () => {
  it("computes patch, minor, major, and explicit versions", () => {
    expect(resolveNextVersion("0.3.3", "patch")).toBe("0.3.4");
    expect(resolveNextVersion("0.3.3", "minor")).toBe("0.4.0");
    expect(resolveNextVersion("0.3.3", "major")).toBe("1.0.0");
    expect(resolveNextVersion("0.3.3", "v0.4.0-rc.1")).toBe("0.4.0-rc.1");
    expect(resolveNextVersion("0.4.0-rc.1", "patch")).toBe("0.4.0");
  });

  it("refuses downgrades, same version, and malformed arguments", () => {
    expect(() => resolveNextVersion("0.3.3", "0.3.3")).toThrow(/greater than/);
    expect(() => resolveNextVersion("0.3.3", "0.3.2")).toThrow(/greater than/);
    expect(() => resolveNextVersion("0.4.0", "0.4.0-rc.1")).toThrow(/greater than/);
    expect(() => resolveNextVersion("0.3.3", "bogus")).toThrow(/not a valid bump/);
    expect(compareSemver("0.4.0-rc.2", "0.4.0-rc.10")).toBe(-1);
  });

  it("rolls ## Unreleased into a dated release section while preserving CRLF", () => {
    const input = [
      "# Changelog",
      "",
      "## Unreleased",
      "",
      "### Added",
      "",
      "- Feature A",
      "- Feature B",
      "",
      "## 0.3.3 - 2026-12-09",
      "",
      "### Fixed",
      "",
      "- Old fix",
      "",
    ].join("\r\n");

    const { text, entriesCount } = rollChangelog(input, "0.4.0", "2026-12-17");
    expect(entriesCount).toBe(2);
    expect(text).toContain("\r\n");
    expect(text).toContain("## Unreleased\r\n\r\n## 0.4.0 - 2026-12-17\r\n\r\n### Added");
    expect(text).toContain("## 0.3.3 - 2026-12-09");
  });

  it("refuses empty ## Unreleased unless allowEmpty is set", () => {
    const empty = "# Changelog\n\n## Unreleased\n\n## 0.3.3 - 2026-12-09\n\n- Old\n";
    expect(() => rollChangelog(empty, "0.3.4", "2026-12-17")).toThrow(/empty/);
    const allowed = rollChangelog(empty, "0.3.4", "2026-12-17", { allowEmpty: true });
    expect(allowed.entriesCount).toBe(0);
    expect(allowed.text).toContain(
      "## Unreleased\n\n## 0.3.4 - 2026-12-17\n\n## 0.3.3 - 2026-12-09",
    );
  });
});
