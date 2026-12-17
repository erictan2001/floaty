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
import { listen } from "@tauri-apps/api/event";
import {
  ALLOWED_PLUGIN_COMMANDS,
  clearWidgetScope,
  createScopedPluginApi,
  pluginApi,
  widgetApi,
  WidgetApi,
} from "./plugin";
import { loadPluginManifest, type PluginManifestEntry } from "./pluginManifest";

const eventHandlers = new Map<string, (event: { payload: unknown }) => void>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((cmd: string, args?: unknown) => Promise.resolve({ cmd, args })),
  convertFileSrc: (p: string) => `asset://${p}`,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: (event: { payload: unknown }) => void) => {
    eventHandlers.set(name, cb);
    return Promise.resolve(() => {
      eventHandlers.delete(name);
    });
  }),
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

    const forbidden = [
      "floaty_delete",
      "floaty_install_plugin",
      "floaty_source",
      "floaty_local_request",
      "floaty_local_stream_open",
      "floaty_local_stream_close",
      "floaty_open_local_service",
      "shell_execute",
      "evil_cmd",
    ];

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
      installed("five", 5),
      installed("zen", 3, ["zen"]),
      installed("automous", 5, [], ["automous"]),
    ]);
    await loadPluginManifest();
    expect(pluginApi("three").apiVersion).toBe(3);
    expect(pluginApi("four").apiVersion).toBe(4);
    expect(pluginApi("five").apiVersion).toBe(5);
    expect(pluginApi("three").source).toBeUndefined();
    expect(pluginApi("five").localService).toBeUndefined();
    expect(pluginApi("two").every).toBe(widgetApi.every);
    expect(pluginApi("old").every).not.toBe(widgetApi.every);
    expect(() => pluginApi("two").source?.("zen")).toThrow('api.source needs "apiVersion": 3');
    expect(() => pluginApi("old").source?.("zen")).toThrow('api.source needs "apiVersion": 3');
    expect(typeof pluginApi("four").style).toBe("function");
    expect(() => pluginApi("three").style("x", "*{}")).toThrow('api.style needs "apiVersion": 4');
    expect(() => pluginApi("two").style("x", "*{}")).toThrow('api.style needs "apiVersion": 4');
    expect(() => pluginApi("four").localService?.("automous")).toThrow(
      'api.localService needs "apiVersion": 5',
    );
    expect(() => pluginApi("three").localService?.("automous")).toThrow(
      'api.localService needs "apiVersion": 5',
    );
    expect(() => pluginApi("old").localService?.("automous")).toThrow(
      'api.localService needs "apiVersion": 5',
    );
    expect(() => pluginApi("automous").localService?.("unknown")).toThrow(
      'automous declares no local service named "unknown"',
    );
    await pluginApi("zen").source?.("zen");
    expect(invoke).toHaveBeenCalledWith("floaty_source", { kind: "zen", name: "zen" });
  });

  it("bridges localService request, openInBrowser and scoped SSE stream lifecycle", async () => {
    const svc = pluginApi("automous").localService!("automous");

    vi.mocked(invoke).mockResolvedValueOnce({
      status: 201,
      headers: { "content-type": "application/json" },
      body: '{"ok":true}',
    });
    const res = await svc.request("/api/threads", {
      method: "POST",
      body: { title: "hello" },
    });
    expect(invoke).toHaveBeenCalledWith("floaty_local_request", {
      kind: "automous",
      service: "automous",
      method: "POST",
      path: "/api/threads",
      headers: { "content-type": "application/json" },
      body: '{"title":"hello"}',
    });
    expect(res.status).toBe(201);
    expect(res.ok).toBe(true);
    expect(res.json<{ ok: boolean }>()).toEqual({ ok: true });

    await svc.openInBrowser("/threads/1");
    expect(invoke).toHaveBeenCalledWith("floaty_open_local_service", {
      kind: "automous",
      service: "automous",
      path: "/threads/1",
    });

    const received: Array<{ event: string; data: string; id?: string }> = [];
    const onClose = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce("local-stream-1");
    const stop = await svc.stream("automous-1", "/api/events", {
      onEvent: (ev) => received.push(ev),
      onClose,
    });
    expect(listen).toHaveBeenCalledWith("floaty-local-stream", expect.any(Function));
    expect(invoke).toHaveBeenCalledWith("floaty_local_stream_open", {
      kind: "automous",
      service: "automous",
      method: undefined,
      path: "/api/events",
      headers: undefined,
      body: undefined,
    });

    const emit = eventHandlers.get("floaty-local-stream")!;
    emit({ payload: { streamId: "local-stream-1", event: "delta", data: "hi", id: "9" } });
    expect(received).toEqual([{ event: "delta", data: "hi", id: "9" }]);

    // Unmounting the widget closes the Rust SSE stream automatically.
    clearWidgetScope("automous-1");
    expect(invoke).toHaveBeenCalledWith("floaty_local_stream_close", {
      streamId: "local-stream-1",
    });
    // Calling the returned cleanup afterwards is a safe no-op.
    stop();

    // Server-side error routes to onError and cleans up.
    const onError = vi.fn();
    vi.mocked(invoke).mockResolvedValueOnce("local-stream-2");
    await svc.stream("automous-2", "/api/threads/1/messages", {
      method: "POST",
      body: { content: "ping" },
      onEvent: () => undefined,
      onError,
    });
    emit({ payload: { streamId: "local-stream-2", error: "local stream answered HTTP 500" } });
    expect(onError).toHaveBeenCalledWith("local stream answered HTTP 500");
    clearWidgetScope("automous-2");
  });

  it("does not hijack or dispose foreign widget sessions when loading another record", async () => {
    const ownRec = {
      id: "trail-1",
      kind: "automous",
      x: 10,
      y: 20,
      w: 300,
      h: 300,
      on_top: false,
      data: {},
    };
    const foreignRec = {
      id: "app-1",
      kind: "app",
      x: 50,
      y: 60,
      w: 100,
      h: 100,
      on_top: false,
      data: { name: "App" },
    };
    const api = pluginApi("automous", "trail-1");

    vi.mocked(invoke).mockResolvedValueOnce(ownRec);
    await api.record.load("trail-1");
    vi.mocked(invoke).mockResolvedValueOnce(foreignRec);
    const loadedForeign = await api.record.load("app-1");
    expect(loadedForeign?.id).toBe("app-1");

    // A listener subscribed via on("settings") must unsubscribe on clearWidgetScope
    const settingsCb = vi.fn();
    api.on("trail-1", "settings", settingsCb);
    clearWidgetScope("trail-1");
    const beforeCalls = settingsCb.mock.calls.length;
    eventHandlers.get("floaty-settings-changed")?.({ payload: { gravity: 1000 } });
    expect(settingsCb.mock.calls.length).toBe(beforeCalls);
  });
});

/** An installed plugin as the backend lists it, with only what the api choice reads. */
function installed(
  id: string,
  api_version: number,
  sources: string[] = [],
  local_services: string[] = [],
): PluginManifestEntry {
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
    local_services,
    trusted: true,
  };
}
