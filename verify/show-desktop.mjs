/**
 * Show Desktop and widget-click Z-order regression probe.
 *
 * The bottom overlay holds a two-sided Win32 Z-order invariant:
 * - strictly BELOW every visible ordinary application window (clicking a folder
 *   widget must never raise the overlay in front of other apps)
 * - strictly ABOVE the top-level desktop host (`Progman` / `WorkerW`) both in
 *   normal mode and after `Win+D` (Show Desktop) or `MinimizeAll` (three-finger
 *   swipe down), even after opening a folder widget
 *
 * Usage: node verify/show-desktop.mjs [--port 9222]
 *   exit 0  all Z-order, visibility, and hit-test checks passed
 *   exit 1  one or more invariants failed
 *   exit 2  the probe could not run (non-Windows, no desktop host, or app already running)
 */
import { spawn, spawnSync } from "node:child_process";
import os from "node:os";
import { join, resolve } from "node:path";
import { APP_PORT } from "./cdp.mjs";
import { Fixture, flag, launch, probe } from "./runtime.mjs";

const { check, skip, finish } = probe("show-desktop");

if (process.platform !== "win32") {
  skip("requires Windows Win32 desktop shell");
}

const port = Number(flag("port", APP_PORT));
const rootDir = resolve(import.meta.dirname, "..");

const CS_HELPER = `
using System;
using System.Collections.Generic;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;

public static class FloatyDesktopProbe {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT { public int X, Y; }

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc proc, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT pt);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr hWnd, uint flags);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int cmd);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr val);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, uint attr, out uint val, uint size);

    public static void InitDpi() {
        SetProcessDpiAwarenessContext(new IntPtr(-4));
    }

    public static IntPtr DesktopHost() {
        IntPtr p = FindWindowW("Progman", null);
        if (p != IntPtr.Zero && FindWindowExW(p, IntPtr.Zero, "SHELLDLL_DefView", null) != IntPtr.Zero) return p;
        IntPtr w = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "WorkerW", null);
        while (w != IntPtr.Zero) {
            if (FindWindowExW(w, IntPtr.Zero, "SHELLDLL_DefView", null) != IntPtr.Zero) return w;
            w = FindWindowExW(IntPtr.Zero, w, "WorkerW", null);
        }
        IntPtr sh = GetShellWindow();
        return sh != IntPtr.Zero ? sh : p;
    }

    static string Cls(IntPtr h) {
        if (h == IntPtr.Zero) return "";
        var sb = new StringBuilder(128);
        GetClassNameW(h, sb, sb.Capacity);
        return sb.ToString();
    }

    static string Txt(IntPtr h) {
        if (h == IntPtr.Zero) return "";
        var sb = new StringBuilder(128);
        GetWindowTextW(h, sb, sb.Capacity);
        return sb.ToString();
    }

    static uint Cloaked(IntPtr h) {
        uint c = 0;
        DwmGetWindowAttribute(h, 14, out c, 4);
        return c;
    }

    public static string FindOverlay(int px, int py) {
        IntPtr found = IntPtr.Zero;
        uint pid = 0;
        EnumWindows((h, lp) => {
            if (Txt(h) == "Floaty Desktop") {
                RECT r;
                if (GetWindowRect(h, out r) && px >= r.Left && px < r.Right && py >= r.Top && py < r.Bottom) {
                    found = h;
                    GetWindowThreadProcessId(h, out pid);
                    return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        if (found == IntPtr.Zero) {
            found = FindWindowW(null, "Floaty Desktop");
            if (found != IntPtr.Zero) GetWindowThreadProcessId(found, out pid);
        }
        return found.ToInt64() + "," + pid;
    }

    public static string Inspect(long ovPtr, long extPtr, int fx, int fy, int ex, int ey) {
        IntPtr host = DesktopHost();
        IntPtr ov = new IntPtr(ovPtr);
        IntPtr ext = new IntPtr(extPtr);
        int idx = 0, zHost = -1, zOv = -1, zExt = -1;
        EnumWindows((h, lp) => {
            if (h == host) zHost = idx;
            if (h == ov) zOv = idx;
            if (h == ext) zExt = idx;
            idx++;
            return true;
        }, IntPtr.Zero);

        IntPtr rawF = WindowFromPoint(new POINT { X = fx, Y = fy });
        IntPtr topF = GetAncestor(rawF, 2);
        uint hitFPid = 0;
        GetWindowThreadProcessId(topF != IntPtr.Zero ? topF : rawF, out hitFPid);

        IntPtr rawE = WindowFromPoint(new POINT { X = ex, Y = ey });
        IntPtr topE = GetAncestor(rawE, 2);
        uint hitEPid = 0;
        GetWindowThreadProcessId(topE != IntPtr.Zero ? topE : rawE, out hitEPid);

        return string.Join("|", new[] {
            host.ToInt64().ToString(),
            zHost.ToString(),
            zOv.ToString(),
            zExt.ToString(),
            IsWindowVisible(ov) ? "1" : "0",
            IsIconic(ov) ? "1" : "0",
            Cloaked(ov).ToString(),
            IsIconic(ext) ? "1" : "0",
            hitFPid.ToString(),
            Cls(rawF),
            hitEPid.ToString(),
            Cls(topE),
            topF == ov ? "1" : "0",
            topE == ext ? "1" : "0"
        });
    }

    public static void Click(int x, int y) {
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(40);
        mouse_event(2, 0, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(40);
        mouse_event(4, 0, 0, 0, UIntPtr.Zero);
    }

    public static void ShellVerb(string name) {
        Type t = Type.GetTypeFromProgID("Shell.Application");
        object sh = Activator.CreateInstance(t);
        t.InvokeMember(name, BindingFlags.InvokeMethod, null, sh, null);
    }

    public static void WinD() {
        keybd_event(0x5B, 0, 0, UIntPtr.Zero);
        keybd_event(0x44, 0, 0, UIntPtr.Zero);
        System.Threading.Thread.Sleep(50);
        keybd_event(0x44, 0, 2, UIntPtr.Zero);
        keybd_event(0x5B, 0, 2, UIntPtr.Zero);
    }

    public static void PlaceFront(long hwndPtr, int x, int y, int w, int h) {
        IntPtr hwnd = new IntPtr(hwndPtr);
        ShowWindow(hwnd, 9);
        SetWindowPos(hwnd, IntPtr.Zero, x, y, w, h, 0x0040);
        SetForegroundWindow(hwnd);
    }
}
`;

function runPs(body) {
  const script = [
    "$ErrorActionPreference = 'Stop'",
    `Add-Type -TypeDefinition @"\n${CS_HELPER}\n"@`,
    "[FloatyDesktopProbe]::InitDpi()",
    body,
  ].join("\n");
  const out = spawnSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-ExecutionPolicy",
      "Bypass",
      "-EncodedCommand",
      Buffer.from(script, "utf16le").toString("base64"),
    ],
    { encoding: "utf8" },
  );
  if (out.status !== 0) {
    throw new Error((out.stderr || out.stdout || `powershell exited ${out.status}`).trim());
  }
  return (out.stdout ?? "").trim();
}

const hostCheck = runPs("Write-Output ([FloatyDesktopProbe]::DesktopHost().ToInt64())");
if (!hostCheck || hostCheck === "0") {
  skip("no desktop host window (Progman / WorkerW) on this session");
}

const existingFloaty = runPs(
  "Write-Output ([FloatyDesktopProbe]::FindWindowW([NullString]::Value, 'Floaty Desktop').ToInt64())",
);
if (existingFloaty && existingFloaty !== "0") {
  skip("another Floaty instance is already open — quit it and retry");
}

const fixture = Fixture.create({
  dir: join(os.tmpdir(), `floaty-show-desktop-${process.pid}`),
  files: ["alpha.txt"],
  dirs: ["sub"],
});

const app = await launch({ fixture, cwd: rootDir, port }).catch((error) => {
  fixture.remove();
  return skip(error.message);
});

let extProc = null;
let leftInShowDesktop = false;
let minimizedDesktop = false;

const killExt = () => {
  if (extProc && !extProc.killed) {
    try {
      spawnSync("taskkill", ["/F", "/T", "/PID", String(extProc.pid)], { stdio: "ignore" });
    } catch {
      /* already gone */
    }
    extProc = null;
  }
};

process.on("exit", () => {
  killExt();
  try {
    fixture.remove();
  } catch {
    /* best effort */
  }
});

const inspectState = (overlayHwnd, extHwnd, fx, fy, ex, ey) => {
  const raw = runPs(
    `Write-Output ([FloatyDesktopProbe]::Inspect(${overlayHwnd}, ${extHwnd}, ${fx}, ${fy}, ${ex}, ${ey}))`,
  );
  const parts = raw.split("|");
  return {
    hostHwnd: parts[0],
    zHost: Number(parts[1]),
    zOverlay: Number(parts[2]),
    zExt: Number(parts[3]),
    overlayVisible: parts[4] === "1",
    overlayIconic: parts[5] === "1",
    overlayCloaked: Number(parts[6]),
    extIconic: parts[7] === "1",
    hitFolderPid: Number(parts[8]),
    hitFolderCls: parts[9] ?? "",
    hitExtPid: Number(parts[10]),
    hitExtCls: parts[11] ?? "",
    hitFolderIsOverlay: parts[12] === "1",
    hitExtIsExt: parts[13] === "1",
  };
};

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

try {
  // 0. Wait for `sub` folder record and DOM slot on page 0.
  const folderRec = await app.until("sub folder record", async () => {
    const list = await app.list();
    return (
      list.find(
        (r) =>
          r.kind === "folder" &&
          String(r.data?.path ?? "")
            .toLowerCase()
            .endsWith("\\sub"),
      ) ?? null
    );
  });

  const diag = await app.invoke("floaty_diagnostics");
  const standaloneNote = (diag.windows ?? []).some((w) => w.label.startsWith("widget-note-"));
  check(!standaloneNote, "startup does not spawn a duplicate standalone widget-note window");

  const folderSlot = await app.until(
    "mounted folder slot in overlay",
    async () => {
      return app.page(0).evaluate(`(() => {
      const el = document.getElementById("slot-" + ${JSON.stringify(folderRec.id)});
      if (!el) return null;
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) return null;
      return { left: r.left, top: r.top, width: r.width, height: r.height, dpr: window.devicePixelRatio || 1 };
    })()`);
    },
    { timeout: 120 },
  );

  const screens = await app.screens();
  const scr = screens[0]?.physical ?? { x: 0, y: 0, w: 1440, h: 960 };
  const dpr = screens[0]?.scale ?? folderSlot.dpr;

  const folderCenter = async () => {
    const slot = await app.until("folder slot geometry", async () =>
      app.page(0).evaluate(`(() => {
        const el = document.getElementById("slot-" + ${JSON.stringify(folderRec.id)});
        if (!el) return null;
        const head = el.querySelector(".folder.open .fhead");
        const r = head ? head.getBoundingClientRect() : el.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) return null;
        return head
          ? { x: r.left + Math.min(20, r.width / 4), y: r.top + r.height / 2 }
          : { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      })()`),
    );
    return {
      fx: Math.round(scr.x + slot.x * dpr),
      fy: Math.round(scr.y + slot.y * dpr),
    };
  };

  let { fx: folderX, fy: folderY } = await folderCenter();

  const [ovHwndRaw, floatyPidRaw] = runPs(
    `Write-Output ([FloatyDesktopProbe]::FindOverlay(${folderX}, ${folderY}))`,
  ).split(",");
  const overlayHwnd = ovHwndRaw;
  const floatyPid = Number(floatyPidRaw);
  check(
    overlayHwnd !== "0" && floatyPid > 0,
    "found Floaty Desktop HWND and PID",
    `hwnd=${overlayHwnd} pid=${floatyPid}`,
  );

  // Minimize pre-existing open windows so none accidentally occlude the folder tile before
  // spawning the probe's controlled external normal window.
  runPs(`[FloatyDesktopProbe]::ShellVerb('MinimizeAll')`);
  minimizedDesktop = true;
  await wait(300);

  // Wait until hit rects have settled so WindowFromPoint at the folder tile hits Floaty.
  let lastHitDiag = "";
  await app
    .until("folder hit region to be active", async () => {
      ({ fx: folderX, fy: folderY } = await folderCenter());
      const s = inspectState(overlayHwnd, 0, folderX, folderY, folderX, folderY);
      lastHitDiag = `cls=${s.hitFolderCls} pid=${s.hitFolderPid}/${floatyPid} isOv=${s.hitFolderIsOverlay} zOv=${s.zOverlay} zHost=${s.zHost}`;
      return s.hitFolderIsOverlay && s.hitFolderPid === floatyPid ? s : null;
    })
    .catch((err) => {
      throw new Error(`${err.message} [${lastHitDiag}]`);
    });

  // Position external test app on the opposite horizontal side of screen 0 from the folder tile.
  const folderOnLeft = folderX < scr.x + scr.w / 2;
  const extW = Math.min(600, Math.round(scr.w * 0.35));
  const extH = Math.min(500, Math.round(scr.h * 0.45));
  const extWinX = Math.round(folderOnLeft ? scr.x + scr.w - extW - 80 : scr.x + 80);
  const extWinY = Math.round(scr.y + 120);
  const extProbeX = extWinX + Math.round(extW / 2);
  const extProbeY = extWinY + Math.round(extH / 2);
  const extTitle = `FloatyExtProbe-${process.pid}`;
  const childCode =
    `Add-Type -AssemblyName System.Windows.Forms; ` +
    `$f = New-Object System.Windows.Forms.Form; ` +
    `$f.Text = '${extTitle}'; ` +
    `$f.StartPosition = 'Manual'; ` +
    `$f.SetBounds(${extWinX}, ${extWinY}, ${extW}, ${extH}); ` +
    `[System.Windows.Forms.Application]::Run($f)`;

  extProc = spawn(
    "powershell.exe",
    [
      "-NoProfile",
      "-STA",
      "-WindowStyle",
      "Minimized",
      "-EncodedCommand",
      Buffer.from(childCode, "utf16le").toString("base64"),
    ],
    { stdio: "ignore" },
  );

  const extHwnd = await app.until("external normal test window", async () => {
    const h = runPs(
      `Write-Output ([FloatyDesktopProbe]::FindWindowW([NullString]::Value, '${extTitle}').ToInt64())`,
    );
    return h && h !== "0" ? h : null;
  });

  runPs(`[FloatyDesktopProbe]::PlaceFront(${extHwnd}, ${extWinX}, ${extWinY}, ${extW}, ${extH})`);
  await wait(650);

  // If Explorer was already in Show Desktop (RaiseDesktop) mode, toggle out cleanly so the
  // initial baseline has ExtNormalApp visibly above Progman.
  const sPre = inspectState(overlayHwnd, extHwnd, folderX, folderY, extProbeX, extProbeY);
  if (!sPre.hitExtIsExt || (sPre.zHost >= 0 && sPre.zExt >= 0 && sPre.zHost < sPre.zExt)) {
    runPs(`[FloatyDesktopProbe]::WinD()`);
    await wait(400);
    runPs(`[FloatyDesktopProbe]::ShellVerb('MinimizeAll')`);
    minimizedDesktop = true;
    await wait(300);
    runPs(`[FloatyDesktopProbe]::PlaceFront(${extHwnd}, ${extWinX}, ${extWinY}, ${extW}, ${extH})`);
    await wait(650);
  }

  const checkAboveHostAndBelowExt = (label, s, expectBelowExt = true) => {
    const visibleOk = s.overlayVisible && !s.overlayIconic && s.overlayCloaked === 0;
    const aboveHost = s.zOverlay >= 0 && s.zHost >= 0 && s.zOverlay < s.zHost;
    const belowExt = !expectBelowExt || s.extIconic || (s.zExt >= 0 && s.zOverlay > s.zExt);
    const hitFolderOk = s.hitFolderIsOverlay && s.hitFolderPid === floatyPid;
    const hitExtOk =
      !expectBelowExt || s.extIconic || (s.hitExtIsExt && s.hitExtPid === extProc.pid);
    check(
      visibleOk && aboveHost && belowExt && hitFolderOk && hitExtOk,
      label,
      `zExt=${s.zExt} zOv=${s.zOverlay} zHost=${s.zHost} vis=${s.overlayVisible} iconic=${s.overlayIconic} cloaked=${s.overlayCloaked} hitFolder=${s.hitFolderCls}(pid=${s.hitFolderPid}/${floatyPid}) hitExt=${s.hitExtCls}(pid=${s.hitExtPid}/${extProc.pid})`,
    );
  };

  // 1. Initial two-sided Z-order check while normal app is open.
  const sInitial = inspectState(overlayHwnd, extHwnd, folderX, folderY, extProbeX, extProbeY);
  checkAboveHostAndBelowExt("initial overlay sits below normal app and above Progman", sInitial);

  // 2. Real Win32 click to open the folder widget while normal app is open.
  const isFolderOpen = () =>
    app.page(0).evaluate(`(() => {
      const el = document.getElementById("slot-" + ${JSON.stringify(folderRec.id)});
      return Boolean(el && el.querySelector(".folder.open"));
    })()`);

  runPs(`[FloatyDesktopProbe]::Click(${folderX}, ${folderY})`);
  const opened = await app.until("folder widget to open", async () =>
    (await isFolderOpen()) ? true : null,
  );
  check(Boolean(opened), "clicking folder tile opens .folder.open");
  ({ fx: folderX, fy: folderY } = await folderCenter());
  await wait(250);

  const sAfterClick = inspectState(overlayHwnd, extHwnd, folderX, folderY, extProbeX, extProbeY);
  checkAboveHostAndBelowExt(
    "after opening folder, overlay stays below normal app and above Progman",
    sAfterClick,
  );

  // 3. Win+D (Show Desktop / RaiseDesktop) AFTER opening folder widget, plus clicking while
  //    Show Desktop is active, then restoring normal windows cleanly.
  runPs(`[FloatyDesktopProbe]::WinD()`);
  leftInShowDesktop = true;
  await wait(450);

  ({ fx: folderX, fy: folderY } = await folderCenter());
  const sWinD = inspectState(overlayHwnd, extHwnd, folderX, folderY, extProbeX, extProbeY);
  check(
    !sWinD.hitExtIsExt,
    "Win+D hid the normal app behind the desktop",
    `hitExt=${sWinD.hitExtCls}(pid=${sWinD.hitExtPid})`,
  );
  checkAboveHostAndBelowExt(
    "Win+D after folder open keeps overlay visible above Progman",
    sWinD,
    false,
  );

  // Clicking the folder tile while Show Desktop is active must keep the overlay above Progman.
  runPs(`[FloatyDesktopProbe]::Click(${folderX}, ${folderY})`);
  await wait(300);
  ({ fx: folderX, fy: folderY } = await folderCenter());
  const sWinDClick = inspectState(overlayHwnd, extHwnd, folderX, folderY, extProbeX, extProbeY);
  checkAboveHostAndBelowExt(
    "clicking folder while on Show Desktop keeps overlay visible above Progman",
    sWinDClick,
    false,
  );

  // Restore desktop via Win+D and confirm the normal app returns in front of the overlay.
  runPs(`[FloatyDesktopProbe]::WinD()`);
  leftInShowDesktop = false;
  await wait(450);

  ({ fx: folderX, fy: folderY } = await folderCenter());
  const sRestored = inspectState(overlayHwnd, extHwnd, folderX, folderY, extProbeX, extProbeY);
  checkAboveHostAndBelowExt(
    "restoring from Win+D keeps overlay below normal app and above Progman",
    sRestored,
  );

  // 4. MinimizeAll (3-finger minimize-all / Win+M path) AFTER opening folder widget.
  if (!(await isFolderOpen())) {
    ({ fx: folderX, fy: folderY } = await folderCenter());
    runPs(`[FloatyDesktopProbe]::Click(${folderX}, ${folderY})`);
    await app.until("folder widget to reopen before MinimizeAll", async () =>
      (await isFolderOpen()) ? true : null,
    );
  }
  ({ fx: folderX, fy: folderY } = await folderCenter());

  runPs(`[FloatyDesktopProbe]::ShellVerb('MinimizeAll')`);
  await wait(450);

  const sMinAll = inspectState(overlayHwnd, extHwnd, folderX, folderY, extProbeX, extProbeY);
  check(
    !sMinAll.hitExtIsExt && sMinAll.extIconic,
    "MinimizeAll minimized the external normal app",
    `iconic=${sMinAll.extIconic} hitExt=${sMinAll.hitExtCls}(pid=${sMinAll.hitExtPid})`,
  );
  checkAboveHostAndBelowExt(
    "MinimizeAll (minimize all apps) after folder open keeps overlay visible above Progman",
    sMinAll,
    false,
  );

  runPs(`[FloatyDesktopProbe]::ShellVerb('UndoMinimizeALL')`);
  minimizedDesktop = false;
  await wait(400);

  const errors = app
    .takeErrors()
    .filter(
      (e) =>
        !(e.includes("403 (Forbidden)") && e.includes("asset.localhost") && e.includes("icons")),
    );
  check(errors.length === 0, "no overlay console errors", errors.join("; "));
} catch (error) {
  const domDiag = await app
    .page(0)
    .evaluate(
      "return JSON.stringify({ href: location.href, ready: document.readyState, len: document.body ? document.body.innerHTML.length : -1, html: (document.body ? document.body.innerHTML : '').slice(0, 400) })",
    )
    .catch((e) => `domDiagErr=${e}`);
  const logs = await app.logLines(30).catch(() => []);
  const pageErrors = app.takeErrors();
  check(
    false,
    "probe aborted with unexpected error",
    `${error?.stack ?? String(error)} | dom=${domDiag}${pageErrors.length ? ` | pageErrors=${pageErrors.join("; ")}` : ""}${logs.length ? ` | tailLogs=${logs.slice(-8).join(" // ")}` : ""}`,
  );
} finally {
  if (leftInShowDesktop) {
    try {
      runPs(`[FloatyDesktopProbe]::WinD()`);
    } catch {
      /* best effort */
    }
  }
  killExt();
  if (minimizedDesktop) {
    try {
      runPs(`[FloatyDesktopProbe]::ShellVerb('UndoMinimizeALL')`);
    } catch {
      /* best effort */
    }
  }
  await finish(
    () => app.stop(),
    () => fixture.remove(),
  );
}
