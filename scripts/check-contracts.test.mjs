import { describe, expect, it } from "vitest";
import {
  checkDocSync,
  extractInvokeCalls,
  extractMarkdownLinks,
  findReversedProbeChecks,
  parseRustCommands,
  runAllChecks,
  slugifyHeading,
  snakeToCamel,
} from "./check-contracts.mjs";

describe("scripts/check-contracts.mjs", () => {
  it("converts snake_case Rust parameters to Tauri camelCase keys", () => {
    expect(snakeToCamel("stream_id")).toBe("streamId");
    expect(snakeToCamel("on_top")).toBe("onTop");
    expect(snakeToCamel("id")).toBe("id");
  });

  it("parses Rust #[tauri::command] signatures and skips injected Tauri parameters", () => {
    const libRs = `
      .invoke_handler(tauri::generate_handler![
        floaty_undo_checkpoint,
        floaty_local_stream_close,
      ])
    `;
    const sources = [
      {
        path: "src-tauri/src/undo_commands.rs",
        text: `
          #[tauri::command]
          pub(crate) fn floaty_undo_checkpoint(
            label: String,
            ids: Vec<String>,
            app: AppHandle,
          ) -> usize { 0 }
        `,
      },
      {
        path: "src-tauri/src/plugin_local.rs",
        text: `
          #[tauri::command]
          pub(crate) async fn floaty_local_stream_close(
            stream_id: String,
            window: WebviewWindow,
            reason: Option<String>,
          ) -> Result<(), String> { Ok(()) }
        `,
      },
    ];
    const { registered, commands } = parseRustCommands(libRs, sources);
    expect([...registered]).toEqual(["floaty_undo_checkpoint", "floaty_local_stream_close"]);
    expect(commands.get("floaty_undo_checkpoint")?.params).toEqual([
      { rustName: "label", jsName: "label", optional: false },
      { rustName: "ids", jsName: "ids", optional: false },
    ]);
    expect(commands.get("floaty_local_stream_close")?.params).toEqual([
      { rustName: "stream_id", jsName: "streamId", optional: false },
      { rustName: "reason", jsName: "reason", optional: true },
    ]);
  });

  it("extracts literal invoke argument keys and ignores comments", () => {
    const code = `
      // invoke("floaty_fake_cmd", { bad: 1 })
      await invoke("floaty_undo_checkpoint", { label: "tidy", ids });
      await app.tryInvoke("floaty_undo_checkpoint", { label: "old", restore: [] });
      await invoke<string>("floaty_list");
    `;
    const calls = extractInvokeCalls(code);
    expect(calls.map((c) => ({ cmd: c.cmd, argKeys: c.argKeys }))).toEqual([
      { cmd: "floaty_undo_checkpoint", argKeys: ["label", "ids"] },
      { cmd: "floaty_undo_checkpoint", argKeys: ["label", "restore"] },
      { cmd: "floaty_list", argKeys: [] },
    ]);
  });

  it("catches reversed check(description, condition) probe assertions", () => {
    const good = `
      const check = (ok, what) => ok;
      check(a === b, "a equals b");
      check(items.length > 0, \`found \${items.length}\`);
    `;
    const bad = `
      check("this description is first!", a === b);
      check(\`template first\`, ok);
    `;
    expect(findReversedProbeChecks(good)).toEqual([]);
    expect(findReversedProbeChecks(bad)).toEqual([2, 3]);
  });

  it("slugifies GitHub headings and skips fenced/inline code links", () => {
    expect(slugifyHeading("Desktop Layer and Z-Order")).toBe("desktop-layer-and-z-order");
    expect(slugifyHeading("`apiVersion` 5")).toBe("apiversion-5");
    const md = [
      "See [real](docs/PLUGINS.md#apiversion-5) and `[ignored](nope.md)`.",
      "```md",
      "[also ignored](missing.md)",
      "```",
    ].join("\n");
    expect(extractMarkdownLinks(md)).toEqual([{ line: 1, target: "docs/PLUGINS.md#apiversion-5" }]);
  });

  it("passes cleanly on the real Floaty repository", () => {
    const result = runAllChecks();
    expect(result.problems).toEqual([]);
    expect(result.ipc.registeredCount).toBeGreaterThanOrEqual(80);
    expect(checkDocSync().problems).toEqual([]);
  });
});
