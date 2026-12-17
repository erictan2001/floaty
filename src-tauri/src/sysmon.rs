//! System-monitor sampling for the `sysmon` widget: CPU, 3D GPU and RAM.
//!
//! Sampling is deliberately cheap and slow. The widget lives inside the
//! full-desktop transparent overlay, so every frame it paints is a full-screen
//! composite: this module samples at 1 Hz by default, keeps its thread alive
//! only while a sysmon widget is mounted, and the UI draws exactly one frame
//! per sample (no animation loop at all).
//!
//! GPU usage is the same number Task Manager reports for the 3D engine: the
//! `\GPU Engine(*)\Utilization Percentage` instances whose name carries
//! `engtype_3D`, summed across processes — the counter the PowerShell
//! `gpu3dsum.ps1` helper used while profiling this app, so the widget agrees
//! with the numbers we quote for floaty's own cost.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

/// Sample period bounds (ms).
const MIN_INTERVAL_MS: u32 = 250;
const MAX_INTERVAL_MS: u32 = 10_000;
const DEFAULT_INTERVAL_MS: u32 = 1000;

#[derive(Default)]
struct SamplerLifecycle {
    clients: usize,
    running: bool,
    stop: Option<Arc<AtomicBool>>,
}

static STATE: Mutex<SamplerLifecycle> = Mutex::new(SamplerLifecycle {
    clients: 0,
    running: false,
    stop: None,
});
static INTERVAL_MS: AtomicU32 = AtomicU32::new(DEFAULT_INTERVAL_MS);

#[derive(Clone, PartialEq, serde::Serialize)]
pub struct SysmonSample {
    /// 0..100 whole-machine CPU busy time
    pub(crate) cpu: f32,
    /// 0..100 summed 3D-engine GPU utilisation, or -1.0 when unavailable
    pub(crate) gpu: f32,
    /// 0..100 physical memory in use
    pub(crate) ram: f32,
    pub(crate) mem_used_mb: u32,
    pub(crate) mem_total_mb: u32,
}

/// Ref-counted: the first sysmon widget turns sampling on, the last turns it off.
pub fn start(app: &AppHandle, interval_ms: Option<u32>) {
    if let Some(ms) = interval_ms {
        set_interval(ms);
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.clients += 1;
    spawn_locked(app, &mut state);
}

fn spawn_locked(app: &AppHandle, state: &mut SamplerLifecycle) {
    if state.clients == 0 {
        return;
    }
    if state.running {
        if let Some(flag) = &state.stop {
            flag.store(false, Ordering::SeqCst);
        }
        return;
    }
    let stop_flag = Arc::new(AtomicBool::new(false));
    state.stop = Some(stop_flag.clone());
    state.running = true;
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = sample_loop(&app, &stop_flag) {
            crate::log_line(&app, &format!("[sysmon] sampling stopped: {e}"));
        }
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.running = false;
        s.stop = None;
        if s.clients > 0 && !crate::wait_or_shutdown(std::time::Duration::ZERO) {
            spawn_locked(&app, &mut s);
        }
    });
}

/// Release one widget's claim; sampling stops once nobody is watching.
pub fn stop() {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.clients = state.clients.saturating_sub(1);
    if state.clients == 0 {
        if let Some(flag) = &state.stop {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

/// Bring the sampler back if its thread died (a sleep can kill the PDH query)
/// without touching the ref-count: only revives when a widget is still watching.
pub fn ensure_running(app: &AppHandle, interval_ms: Option<u32>) {
    if let Some(ms) = interval_ms {
        set_interval(ms);
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    spawn_locked(app, &mut state);
}

pub fn set_interval(ms: u32) {
    INTERVAL_MS.store(
        ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS),
        Ordering::Relaxed,
    );
}

pub fn is_running() -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).running
}

// ------------------------------------------------------------- pure helpers ---

/// Busy percentage between two (idle, total) CPU-time pairs.
fn cpu_percent(prev: (u64, u64), now: (u64, u64)) -> f32 {
    let idle = now.0.saturating_sub(prev.0);
    let total = now.1.saturating_sub(prev.1);
    if total == 0 {
        return 0.0;
    }
    let busy = total.saturating_sub(idle);
    ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
}

/// True for the 3D engine rows of `\GPU Engine(*)`; other engine types
/// (video decode, copy, compute) are not what a GPU graph should show.
fn is_3d_engine(instance: &str) -> bool {
    instance.to_ascii_lowercase().contains("engtype_3d")
}

// ------------------------------------------------------------------- sampler ---

#[cfg(windows)]
fn sample_loop(app: &AppHandle, stop_flag: &AtomicBool) -> Result<(), String> {
    let mut cpu = CpuMeter::new();
    let mut gpu = match GpuMeter::new() {
        Ok(m) => Some(m),
        Err(e) => {
            crate::log_line(
                app,
                &format!("[sysmon] GPU counters unavailable ({e}); continuing with CPU/RAM"),
            );
            None
        }
    };
    crate::log_line(
        app,
        &format!(
            "[sysmon] sampling every {}ms (cpu=GetSystemTimes, gpu={}, ram=GlobalMemoryStatusEx)",
            INTERVAL_MS.load(Ordering::Relaxed),
            if gpu.is_some() {
                "PDH 3D engine"
            } else {
                "unavailable"
            }
        ),
    );

    let mut logged = false;
    let mut gpu_failures: u32 = 0;
    while !stop_flag.load(Ordering::SeqCst) {
        // sleep in slices so removing the widget stops us promptly
        let period = INTERVAL_MS
            .load(Ordering::Relaxed)
            .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(period as u64);
        while std::time::Instant::now() < deadline {
            if stop_flag.load(Ordering::SeqCst)
                || crate::wait_or_shutdown(std::time::Duration::from_millis(50))
            {
                return Ok(());
            }
        }

        let (ram, used_mb, total_mb) = mem_sample();
        let gpu_val = gpu.as_mut().map(|g| g.sample()).unwrap_or(-1.0);
        if gpu_val < 0.0 {
            gpu_failures = gpu_failures.saturating_add(1);
            // Recreate the PDH query periodically after sleep/TDR invalidation.
            if gpu_failures == 5 || (gpu_failures > 5 && gpu_failures.is_multiple_of(30)) {
                if let Ok(fresh) = GpuMeter::new() {
                    gpu = Some(fresh);
                    gpu_failures = 0;
                    crate::log_line(app, "[sysmon] recreated PDH GPU query");
                }
            }
        } else {
            gpu_failures = 0;
        }
        let sample = SysmonSample {
            cpu: cpu.sample(),
            gpu: gpu_val,
            ram,
            mem_used_mb: used_mb,
            mem_total_mb: total_mb,
        };
        if !logged {
            logged = true;
            crate::log_line(
                app,
                &format!(
                    "[sysmon] first sample cpu={:.1}% gpu={:.1}% ram={:.1}% ({}/{} MB)",
                    sample.cpu, sample.gpu, sample.ram, sample.mem_used_mb, sample.mem_total_mb
                ),
            );
        }
        let _ = app.emit("floaty-sysmon", &sample);
    }
    Ok(())
}

#[cfg(not(windows))]
fn sample_loop(_app: &AppHandle, _stop_flag: &AtomicBool) -> Result<(), String> {
    Err("system monitoring is windows-only".into())
}

// ------------------------------------------------------------------- meters ---

#[cfg(windows)]
struct CpuMeter {
    /// (idle, total) as 100ns units
    pub(crate) prev: (u64, u64),
}

#[cfg(windows)]
impl CpuMeter {
    fn new() -> Self {
        CpuMeter {
            prev: read_cpu_times().unwrap_or((0, 0)),
        }
    }

    fn sample(&mut self) -> f32 {
        let Some(now) = read_cpu_times() else {
            return 0.0;
        };
        let pct = cpu_percent(self.prev, now);
        self.prev = now;
        pct
    }
}

#[cfg(windows)]
fn read_cpu_times() -> Option<(u64, u64)> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;

    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // kernel time already includes idle, so total = kernel + user
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some((
        filetime_u64(idle),
        filetime_u64(kernel) + filetime_u64(user),
    ))
}

#[cfg(windows)]
fn filetime_u64(ft: windows::Win32::Foundation::FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// PDH query over `\GPU Engine(*)`: one handle per sampler, re-read per tick.
/// Uses `Vec<u64>` backing so the buffer is always 8-byte aligned for `PDH_FMT_COUNTERVALUE_ITEM_W`.
#[cfg(windows)]
struct GpuMeter {
    pub(crate) query: windows::Win32::System::Performance::PDH_HQUERY,
    pub(crate) counter: windows::Win32::System::Performance::PDH_HCOUNTER,
    pub(crate) buf: Vec<u64>,
}

#[cfg(windows)]
impl GpuMeter {
    fn new() -> Result<Self, String> {
        use windows::core::w;
        use windows::Win32::System::Performance::{
            PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhOpenQueryW, PDH_HCOUNTER,
            PDH_HQUERY,
        };

        unsafe {
            let mut query = PDH_HQUERY::default();
            let st = PdhOpenQueryW(None, 0, &mut query);
            if st != 0 {
                return Err(format!("PdhOpenQuery: {st:#x}"));
            }
            let mut counter = PDH_HCOUNTER::default();
            let st = PdhAddEnglishCounterW(
                query,
                w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut counter,
            );
            if st != 0 {
                let _ = PdhCloseQuery(query);
                return Err(format!("PdhAddEnglishCounter(GPU Engine): {st:#x}"));
            }
            // first collect only establishes the baseline; values land on the next one
            let st = PdhCollectQueryData(query);
            if st != 0 {
                let _ = PdhCloseQuery(query);
                return Err(format!("PdhCollectQueryData: {st:#x}"));
            }
            Ok(GpuMeter {
                query,
                counter,
                buf: Vec::new(),
            })
        }
    }

    /// Summed 3D-engine utilisation, or -1.0 when this tick has no usable data.
    fn sample(&mut self) -> f32 {
        use windows::Win32::System::Performance::{
            PdhCollectQueryData, PdhGetFormattedCounterArrayW, PDH_CSTATUS_NEW_DATA,
            PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
        };

        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return -1.0;
            }
            let mut size = 0u32;
            let mut count = 0u32;
            let mut st = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                None,
            );
            for _ in 0..2 {
                if st != PDH_MORE_DATA {
                    break;
                }
                let needed_u64 = (size as usize).div_ceil(std::mem::size_of::<u64>());
                if self.buf.len() < needed_u64 {
                    self.buf.resize(needed_u64, 0);
                }
                st = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut size,
                    &mut count,
                    Some(self.buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W),
                );
            }
            if st == 0 && count == 0 {
                // no GPU instances this tick
                return 0.0;
            }
            if st != 0 || count == 0 {
                return -1.0;
            }

            let items = std::slice::from_raw_parts(
                self.buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W,
                count as usize,
            );
            let mut sum = 0.0f64;
            let mut seen = false;
            for it in items {
                let status = it.FmtValue.CStatus;
                if status != PDH_CSTATUS_VALID_DATA && status != PDH_CSTATUS_NEW_DATA {
                    continue;
                }
                let name = pwstr_to_string(it.szName);
                if !is_3d_engine(&name) {
                    continue;
                }
                let v = it.FmtValue.Anonymous.doubleValue;
                if !v.is_finite() {
                    continue;
                }
                seen = true;
                sum += v;
            }
            if !seen {
                return 0.0;
            }
            if !sum.is_finite() {
                return 0.0;
            }
            sum.clamp(0.0, 100.0) as f32
        }
    }
}

#[cfg(windows)]
impl Drop for GpuMeter {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Performance::PdhCloseQuery(self.query);
        }
    }
}

/// Bounded UTF-16 read of a PDH instance name.
#[cfg(windows)]
fn pwstr_to_string(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0usize;
        while len < 512 && *p.0.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
    }
}

#[cfg(windows)]
fn mem_sample() -> (f32, u32, u32) {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut st = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut st) }.is_err() {
        return (0.0, 0, 0);
    }
    let mb = |bytes: u64| (bytes / (1024 * 1024)) as u32;
    let total = mb(st.ullTotalPhys);
    let used = mb(st.ullTotalPhys.saturating_sub(st.ullAvailPhys));
    (st.dwMemoryLoad as f32, used, total)
}

// ---------- system monitor commands ----------

/// Claim system sampling (ref-counted, started by the first sysmon widget).
#[tauri::command]
pub(crate) fn floaty_sysmon_start(interval_ms: Option<u32>, app: tauri::AppHandle) {
    start(&app, interval_ms);
}

/// Release one sysmon widget's claim on the sampler.
#[tauri::command]
pub(crate) fn floaty_sysmon_stop() {
    stop();
}

#[tauri::command]
pub(crate) fn floaty_sysmon_set_interval(ms: u32) {
    set_interval(ms);
}

/// False when the sampler could not start (e.g. no GPU performance counters),
/// which lets the widget say so instead of showing dashes forever.
#[tauri::command]
pub(crate) fn floaty_sysmon_status() -> bool {
    is_running()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_percent_matches_hand_maths() {
        // half the delta was busy
        assert!((cpu_percent((0, 0), (500, 1000)) - 50.0).abs() < 1e-3);
        // fully idle
        assert!(cpu_percent((0, 0), (1000, 1000)).abs() < 1e-3);
        // no elapsed time must not divide by zero
        assert_eq!(cpu_percent((10, 20), (10, 20)), 0.0);
        // counters that jump backwards (impossible, but must not panic)
        assert_eq!(cpu_percent((100, 200), (1, 1)), 0.0);
    }

    #[test]
    fn only_3d_engine_instances_count() {
        assert!(is_3d_engine(
            "pid_1234_luid_0x00000000_0x0000C3B1_phys_0_eng_0_engtype_3D"
        ));
        assert!(is_3d_engine("pid_9_engtype_3d"));
        assert!(!is_3d_engine(
            "pid_1234_luid_0x0_0x0_phys_0_eng_0_engtype_VideoDecode"
        ));
        assert!(!is_3d_engine(
            "pid_1234_luid_0x0_0x0_phys_0_eng_1_engtype_Copy"
        ));
        assert!(!is_3d_engine(""));
    }

    #[test]
    fn interval_is_clamped() {
        set_interval(1);
        assert_eq!(INTERVAL_MS.load(Ordering::Relaxed), MIN_INTERVAL_MS);
        set_interval(999_999);
        assert_eq!(INTERVAL_MS.load(Ordering::Relaxed), MAX_INTERVAL_MS);
        set_interval(DEFAULT_INTERVAL_MS);
        assert_eq!(INTERVAL_MS.load(Ordering::Relaxed), DEFAULT_INTERVAL_MS);
    }

    #[test]
    fn refcount_never_underflows() {
        // callers may release more often than they claim
        stop();
        stop();
        assert_eq!(STATE.lock().unwrap().clients, 0);
        // nothing has claimed a sampler in this test binary
        assert!(!is_running());
    }
}
