import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    label: "desktop-overlay",
    setSkipTaskbar: () => Promise.resolve(),
  }),
}));

if (typeof window === "undefined") {
  (globalThis as unknown as { window: unknown }).window = {
    location: { hash: "", pathname: "" },
    dispatchEvent: () => true,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  };
}

import { invoke } from "@tauri-apps/api/core";
import {
  ALLOWED_PLUGIN_COMMANDS,
  createScopedPluginApi,
  pluginApi,
  widgetApi,
  WidgetApi,
} from "./plugin";
import { loadPluginManifest, type PluginManifestEntry } from "./pluginManifest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((cmd: string, args?: unknown) => Promise.resolve({ cmd, args })),
  convertFileSrc: (p: string) => `asset://${p}`,
}));

describe("Plugin Sandboxing and Scoped API", () => {
  it("hands full widgetApi to built-in plugins", () => {
    const api = pluginApi("note");
    expect(api).toBe(widgetApi);
  });

  it("hands a sandboxed API to third-party plugins", () => {
    const api = pluginApi("custom-third-party-widget");
    expect(api).not.toBe(widgetApi);
    expect(typeof api.invoke).toBe("function");
  });

  it("permits allowed safe commands through scoped API", async () => {
    const mockBase: WidgetApi = {
      ...widgetApi,
      invoke: vi.fn((cmd: string) =>
        Promise.resolve(`result-of-${cmd}`),
      ) as typeof widgetApi.invoke,
    };
    const scoped = createScopedPluginApi("countdown", mockBase);

    for (const cmd of Array.from(ALLOWED_PLUGIN_COMMANDS)) {
      const res = await scoped.invoke(cmd);
      expect(res).toBe(`result-of-${cmd}`);
    }
  });

  it("blocks dangerous commands with a security error", async () => {
    const mockBase: WidgetApi = {
      ...widgetApi,
      invoke: vi.fn().mockResolvedValue(undefined) as typeof widgetApi.invoke,
    };
    const scoped = createScopedPluginApi("malicious-plugin", mockBase);

    const forbidden = ["floaty_delete", "floaty_install_plugin", "shell_execute", "evil_cmd"];

    for (const cmd of forbidden) {
      await expect(scoped.invoke(cmd)).rejects.toThrow(
        `[security] Plugin "malicious-plugin" is not permitted to invoke command "${cmd}"`,
      );
    }
  });

  it("prefixes plugin logs with the plugin identifier", () => {
    const scoped = createScopedPluginApi("sample-widget", widgetApi);
    scoped.log("hello world");
    expect(invoke).toHaveBeenCalledWith("floaty_log", {
      msg: "[plugin:sample-widget] hello world",
    });
  });

  it("gives an installed plugin the surface its manifest asks for", async () => {
    vi.mocked(invoke).mockResolvedValueOnce([
      installed("old", 1),
      installed("two", 2),
      installed("three", 3),
      installed("four", 4),
      installed("zen", 3, ["zen"]),
    ]);
    await loadPluginManifest();
    expect(pluginApi("three").apiVersion).toBe(3);
    expect(pluginApi("four").apiVersion).toBe(4);
    expect(pluginApi("three").source).toBeUndefined();
    expect(pluginApi("two").every).toBe(widgetApi.every);
    expect(pluginApi("old").every).not.toBe(widgetApi.every);
    expect(() => pluginApi("two").source?.("zen")).toThrow('api.source needs "apiVersion": 3');
    expect(() => pluginApi("old").source?.("zen")).toThrow('api.source needs "apiVersion": 3');
    expect(typeof pluginApi("four").style).toBe("function");
    expect(() => pluginApi("three").style("x", "*{}")).toThrow('api.style needs "apiVersion": 4');
    expect(() => pluginApi("two").style("x", "*{}")).toThrow('api.style needs "apiVersion": 4');
    await pluginApi("zen").source?.("zen");
    expect(invoke).toHaveBeenCalledWith("floaty_source", { kind: "zen", name: "zen" });
  });
});

/** An installed plugin as the backend lists it, with only what the api choice reads. */
function installed(id: string, api_version: number, sources: string[] = []): PluginManifestEntry {
  return {
    id,
    name: id,
    description: "",
    enabled: true,
    default_size: [300, 300],
    min_size: [100, 100],
    max_size: [900, 900],
    resizable: true,
    desktop_item: null,
    add_label: null,
    layout_priority: 5,
    source: "installed",
    entry: `/plugins/${id}/index.js`,
    version: "1.0.0",
    author: "",
    api_version,
    sources,
    trusted: true,
  };
}
