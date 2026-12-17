//! System-audio capture for the audio-visualizer widget.
//!
//! Windows has no microphone-free "what are the speakers playing" API other than
//! WASAPI loopback on the default render endpoint, so that is what this does:
//! open the render device in loopback mode, pull packets, keep a sliding window
//! of mono samples, FFT it and publish log-spaced band magnitudes to the UI.
//!
//! Cost matters here: the visualizer lives inside the full-desktop overlay, so
//! every redraw it triggers is a full-screen composite. The capture thread is
//! therefore only alive while a visualizer widget exists, the emit rate is
//! throttled to the configured fps, and it drops to a trickle once the machine
//! has been silent for a moment so the widget can stop drawing entirely.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

/// Published spectrum size (log-spaced bands).
pub const BANDS: usize = 28;
/// FFT window; at 48kHz that is ~21ms / 47 windows per second.
const FFT_N: usize = 1024;
/// Emit rate while audio is playing; silence emits at SILENT_FPS instead.
const SILENT_FPS: u32 = 6;
/// Band edges: 40Hz .. 15kHz, log spaced.
const LOW_HZ: f32 = 40.0;
const HIGH_HZ: f32 = 15_000.0;
/// Below this RMS the endpoint counts as silent.
const SILENCE_RMS: f32 = 2.0e-4;

#[derive(Default)]
struct CaptureLifecycle {
    clients: usize,
    running: bool,
    stop: Option<Arc<AtomicBool>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

static STATE: Mutex<CaptureLifecycle> = Mutex::new(CaptureLifecycle {
    clients: 0,
    running: false,
    stop: None,
    thread: None,
});
static FPS: AtomicU32 = AtomicU32::new(30);
static PAUSED: AtomicBool = AtomicBool::new(false);

/// Orthogonal Presence pause: stops emitting levels when hidden/quiet without
/// corrupting widget client reference counts.
pub(crate) fn set_paused(paused: bool) {
    PAUSED.store(paused, Ordering::Relaxed);
}

#[derive(Clone, serde::Serialize)]
pub struct AudioLevels {
    /// 0..1 band magnitudes, low frequency first
    pub(crate) bands: Vec<f32>,
    /// 0..1 broadband level (for the widget's glow / mirror effects)
    pub(crate) level: f32,
    /// true when nothing is playing (widget may idle instead of redrawing)
    pub(crate) silent: bool,
}

/// Ref-counted: the first visualizer turns capture on, the last one turns it off.
pub fn start(app: &AppHandle, fps: Option<u32>) {
    if let Some(f) = fps {
        FPS.store(f.clamp(5, 60), Ordering::Relaxed);
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.clients += 1;
    spawn_locked(app, &mut state);
}

fn spawn_locked(app: &AppHandle, state: &mut CaptureLifecycle) {
    if state.clients == 0 {
        return;
    }
    if state.running {
        // A stop was requested while a client re-subscribed before the worker exited:
        // cancel the pending stop so the running thread stays alive (and if it already
        // broke out of its loop, its exit block below will see `clients > 0` and respawn).
        if let Some(flag) = &state.stop {
            flag.store(false, Ordering::SeqCst);
        }
        return;
    }
    if let Some(prev) = state.thread.take() {
        drop(prev);
    }
    let stop_flag = Arc::new(AtomicBool::new(false));
    state.stop = Some(stop_flag.clone());
    state.running = true;
    let app = app.clone();
    state.thread = Some(std::thread::spawn(move || {
        let stop_requested = || stop_flag.load(Ordering::SeqCst);
        let exited_normally = match capture_loop(&app, &stop_flag) {
            Ok(()) => true,
            Err(e) => {
                crate::log_line(&app, &format!("[audio] capture stopped: {e}"));
                false
            }
        };
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.running = false;
        s.stop = None;
        if exited_normally
            && s.clients > 0
            && !stop_requested()
            && !crate::wait_or_shutdown(std::time::Duration::ZERO)
        {
            spawn_locked(&app, &mut s);
        } else if s.clients > 0
            && stop_requested()
            && !crate::wait_or_shutdown(std::time::Duration::ZERO)
        {
            // A client arrived after stop_flag was observed; respawn cleanly.
            spawn_locked(&app, &mut s);
        }
    }));
}

/// Release one client's claim; capture stops once nobody is listening.
pub fn stop() {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.clients = state.clients.saturating_sub(1);
    if state.clients == 0 {
        if let Some(flag) = &state.stop {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

/// Bring the capture back if its thread died in the sleep, without touching the
/// ref-count: only revives when a visualizer is still watching.
pub fn ensure_running(app: &AppHandle, fps: Option<u32>) {
    if let Some(f) = fps {
        FPS.store(f.clamp(5, 60), Ordering::Relaxed);
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    spawn_locked(app, &mut state);
}

pub fn set_fps(fps: u32) {
    FPS.store(fps.clamp(5, 60), Ordering::Relaxed);
}

/// True while the capture thread holds an audio client.
pub fn is_running() -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).running
}

// ---------------------------------------------------------------- capture ---

#[cfg(windows)]
struct ComGuard(bool);

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
fn com_init_mta() -> ComGuard {
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _ = RPC_E_CHANGED_MODE;
    ComGuard(hr == S_OK || hr == S_FALSE)
}

#[cfg(windows)]
struct HandleGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
unsafe fn init_wasapi_capture() -> Result<
    (
        windows::Win32::Media::Audio::IAudioClient,
        windows::Win32::Media::Audio::IAudioCaptureClient,
        AudioFormat,
        Option<HandleGuard>,
    ),
    String,
> {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
    use windows::Win32::System::Threading::CreateEventW;

    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        .map_err(|e| format!("MMDeviceEnumerator: {e}"))?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|e| format!("no default render endpoint: {e}"))?;
    let client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| format!("activate IAudioClient: {e}"))?;
    struct CoTaskMemGuard(*mut core::ffi::c_void);
    impl Drop for CoTaskMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CoTaskMemFree(Some(self.0 as *const _)) };
            }
        }
    }

    let fmt_ptr = client
        .GetMixFormat()
        .map_err(|e| format!("GetMixFormat: {e}"))?;
    if fmt_ptr.is_null() {
        return Err("GetMixFormat returned null".into());
    }
    let _fmt_guard = CoTaskMemGuard(fmt_ptr as *mut _);
    let fmt = AudioFormat::parse(fmt_ptr);

    let event = CreateEventW(None, false, false, PCWSTR::null()).ok();
    let (res, event_guard) = if let Some(ev) = event {
        let r = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            0,
            0,
            fmt_ptr,
            None,
        );
        if r.is_ok() && client.SetEventHandle(ev).is_ok() {
            (Ok(()), Some(HandleGuard(ev)))
        } else {
            drop(HandleGuard(ev));
            // Re-activate client cleanly if fallback needed
            let client2: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("activate IAudioClient: {e}"))?;
            let r2 = client2.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                0,
                0,
                fmt_ptr,
                None,
            );
            let fmt = fmt.ok_or_else(|| "unsupported mix format".to_string())?;
            r2.map_err(|e| format!("Initialize(loopback): {e}"))?;
            let capture: IAudioCaptureClient = client2
                .GetService()
                .map_err(|e| format!("GetService(IAudioCaptureClient): {e}"))?;
            client2.Start().map_err(|e| format!("Start: {e}"))?;
            return Ok((client2, capture, fmt, None));
        }
    } else {
        (
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                0,
                0,
                fmt_ptr,
                None,
            ),
            None,
        )
    };
    let fmt = fmt.ok_or_else(|| "unsupported mix format".to_string())?;
    res.map_err(|e| format!("Initialize(loopback): {e}"))?;
    let capture: IAudioCaptureClient = client
        .GetService()
        .map_err(|e| format!("GetService(IAudioCaptureClient): {e}"))?;
    client.Start().map_err(|e| format!("Start: {e}"))?;
    Ok((client, capture, fmt, event_guard))
}

#[cfg(windows)]
unsafe fn drain_audio_packets(
    capture: &windows::Win32::Media::Audio::IAudioCaptureClient,
    fmt: &AudioFormat,
    mut packet_frames: u32,
    scratch: &mut Vec<u8>,
    window: &mut Vec<f32>,
) -> bool {
    use windows::Win32::Media::Audio::AUDCLNT_BUFFERFLAGS_SILENT;
    let mut got_audio = false;
    while packet_frames > 0 {
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut frames: u32 = 0;
        let mut flags: u32 = 0;
        let ok = capture
            .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
            .is_ok();
        if !ok || frames == 0 {
            break;
        }
        let silent_packet = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
        let bytes = fmt.bytes_for(frames as usize);
        scratch.resize(bytes, 0);
        if silent_packet || data.is_null() {
            scratch[..bytes].fill(0);
        } else {
            std::ptr::copy_nonoverlapping(data, scratch.as_mut_ptr(), bytes);
            got_audio = true;
        }
        fmt.append_mono(scratch, frames as usize, window);
        let _ = capture.ReleaseBuffer(frames);
        let next = capture.GetNextPacketSize().unwrap_or(0);
        if next == 0 {
            break;
        }
        packet_frames = next;
    }
    got_audio
}

#[cfg(windows)]
fn process_fft_windows(window: &mut Vec<f32>, fft: &mut Fft, bands: &mut [f32]) -> (f32, bool) {
    let mut rms = 0.0f32;
    let mut analyzed = false;
    while window.len() >= FFT_N {
        let chunk: Vec<f32> = window.drain(..FFT_N).collect();
        let sum: f32 = chunk.iter().map(|s| s * s).sum();
        rms = (sum / FFT_N as f32).sqrt();
        fft.analyze(&chunk, bands);
        analyzed = true;
    }
    (rms, analyzed)
}

#[cfg(windows)]
fn capture_loop(app: &AppHandle, stop_flag: &AtomicBool) -> Result<(), String> {
    use windows::Win32::System::Threading::WaitForSingleObject;

    let _com = com_init_mta();
    let mut fft = Fft::new(FFT_N);
    let mut window: Vec<f32> = Vec::with_capacity(FFT_N * 2);
    let mut bands = vec![0.0f32; BANDS];
    let mut level = 0.0f32;
    let mut silent = true;
    let mut silent_since = std::time::Instant::now();
    let mut last_emit = std::time::Instant::now();
    let mut scratch: Vec<u8> = Vec::new();
    let mut started_once = false;

    while !stop_flag.load(Ordering::SeqCst) {
        let (client, capture, fmt, event_guard) = match unsafe { init_wasapi_capture() } {
            Ok(v) => v,
            Err(e) => {
                if !started_once {
                    return Err(e);
                }
                crate::log_line(app, &format!("[audio] re-opening render endpoint: {e}"));
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
        };
        started_once = true;
        fft.edges.clear();
        fft.ensure_edges(fmt.rate);
        window.clear();
        crate::log_line(
            app,
            &format!(
                "[audio] loopback capture started: {}Hz {}ch {}bit float={} event={}",
                fmt.rate,
                fmt.channels,
                fmt.bits,
                fmt.is_float,
                event_guard.is_some()
            ),
        );

        let mut invalidated = false;
        let mut paused_client = false;
        while !stop_flag.load(Ordering::SeqCst) {
            if PAUSED.load(Ordering::Relaxed) {
                if !paused_client {
                    unsafe {
                        let _ = client.Stop();
                    }
                    paused_client = true;
                }
                if crate::wait_or_shutdown(std::time::Duration::from_millis(80)) {
                    break;
                }
                continue;
            }
            if paused_client {
                unsafe {
                    let _ = client.Start();
                }
                paused_client = false;
            }
            if let Some(ref ev) = event_guard {
                unsafe {
                    let _ = WaitForSingleObject(ev.0, 50);
                }
            }
            let packet_frames: u32 = match unsafe { capture.GetNextPacketSize() } {
                Ok(n) => n,
                Err(e) => {
                    crate::log_line(
                        app,
                        &format!("[audio] endpoint lost ({e}); re-acquiring default device"),
                    );
                    invalidated = true;
                    break;
                }
            };

            let drained = unsafe {
                drain_audio_packets(&capture, &fmt, packet_frames, &mut scratch, &mut window)
            };
            let (rms, analyzed) = process_fft_windows(&mut window, &mut fft, &mut bands);
            let got_audio = drained || analyzed;

            level = if rms > level {
                rms
            } else {
                level * 0.82 + rms * 0.18
            };
            let quiet = !got_audio || rms < SILENCE_RMS;
            if quiet {
                if !silent && silent_since.elapsed().as_millis() > 400 {
                    silent = true;
                }
                if silent {
                    for b in bands.iter_mut() {
                        *b *= 0.92;
                    }
                    level *= 0.92;
                }
            } else {
                silent = false;
                silent_since = std::time::Instant::now();
            }

            let target_fps = if silent {
                SILENT_FPS
            } else {
                FPS.load(Ordering::Relaxed).max(5)
            };
            if last_emit
                .elapsed()
                .as_millis()
                .saturating_mul(target_fps as u128)
                >= 1000
            {
                last_emit = std::time::Instant::now();
                let _ = app.emit(
                    "floaty-audio-levels",
                    AudioLevels {
                        bands: bands.clone(),
                        level: level.min(1.0),
                        silent,
                    },
                );
            }

            if event_guard.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(if got_audio {
                    12
                } else {
                    40
                }));
            }
        }

        unsafe {
            let _ = client.Stop();
        }
        if invalidated && !stop_flag.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(300));
            continue;
        }
        break;
    }

    crate::log_line(app, "[audio] loopback capture stopped");
    Ok(())
}

#[cfg(not(windows))]
fn capture_loop(_app: &AppHandle, _stop_flag: &AtomicBool) -> Result<(), String> {
    Err("audio capture is windows-only".into())
}

// ------------------------------------------------------------------ format ---

#[cfg(windows)]
#[derive(Clone, Copy)]
struct AudioFormat {
    pub(crate) channels: usize,
    pub(crate) rate: f32,
    pub(crate) bits: u16,
    pub(crate) is_float: bool,
}

#[cfg(windows)]
impl AudioFormat {
    /// Parse a WASAPI `WAVEFORMATEX` / `WAVEFORMATEXTENSIBLE` pointer without
    /// violating reference provenance or reading past `cbSize`.
    unsafe fn parse(ptr: *const windows::Win32::Media::Audio::WAVEFORMATEX) -> Option<Self> {
        use windows::Win32::Media::Audio::WAVEFORMATEXTENSIBLE;
        const WAVE_FORMAT_PCM: u16 = 1;
        const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
        const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
        // KSDATAFORMAT_SUBTYPE_PCM = {00000001-0000-0010-8000-00aa00389b71}
        // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT = {00000003-0000-0010-8000-00aa00389b71}
        const SUBTYPE_PCM_DATA1: u32 = 0x0000_0001;
        const SUBTYPE_FLOAT_DATA1: u32 = 0x0000_0003;
        const SUBTYPE_DATA2: u16 = 0x0000;
        const SUBTYPE_DATA3: u16 = 0x0010;
        const SUBTYPE_DATA4: [u8; 8] = [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71];

        if ptr.is_null() {
            return None;
        }
        let f = std::ptr::read_unaligned(ptr);
        let is_float = match f.wFormatTag {
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_EXTENSIBLE => {
                if f.cbSize < 22 {
                    return None;
                }
                let ext = std::ptr::read_unaligned(ptr as *const WAVEFORMATEXTENSIBLE);
                let g = ext.SubFormat;
                let tail_ok = g.data2 == SUBTYPE_DATA2
                    && g.data3 == SUBTYPE_DATA3
                    && g.data4 == SUBTYPE_DATA4;
                if tail_ok && g.data1 == SUBTYPE_FLOAT_DATA1 {
                    true
                } else if tail_ok && g.data1 == SUBTYPE_PCM_DATA1 {
                    false
                } else {
                    return None;
                }
            }
            WAVE_FORMAT_PCM => false,
            _ => return None,
        };
        if f.nChannels == 0 || f.nSamplesPerSec == 0 {
            return None;
        }
        if is_float {
            if f.wBitsPerSample != 32 {
                return None;
            }
        } else if f.wBitsPerSample != 16 && f.wBitsPerSample != 32 {
            return None;
        }
        let expected_align = (f.nChannels as usize).checked_mul(f.wBitsPerSample as usize / 8)?;
        if expected_align == 0 || (f.nBlockAlign as usize) != expected_align {
            return None;
        }
        Some(AudioFormat {
            channels: f.nChannels as usize,
            rate: f.nSamplesPerSec as f32,
            bits: f.wBitsPerSample,
            is_float,
        })
    }

    fn bytes_for(&self, frames: usize) -> usize {
        frames
            .checked_mul(self.channels)
            .and_then(|n| n.checked_mul(self.bits as usize / 8))
            .unwrap_or(0)
    }

    #[inline]
    fn decode_sample(bytes: &[u8], off: usize, is_float: bool, bits: u16) -> f32 {
        if is_float && bits == 32 {
            f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        } else if bits == 16 {
            i16::from_le_bytes([bytes[off], bytes[off + 1]]) as f32 / 32768.0
        } else {
            i32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as f32
                / 2147483648.0
        }
    }

    /// Downmixes a packet to mono and appends it to the analysis window.
    fn append_mono(&self, bytes: &[u8], frames: usize, out: &mut Vec<f32>) {
        let bytes_per_sample = self.bits as usize / 8;
        let stride = self.channels * bytes_per_sample;
        for i in 0..frames {
            let base = i * stride;
            if base + stride > bytes.len() {
                break;
            }
            let mut acc = 0.0f32;
            for c in 0..self.channels {
                let off = base + c * bytes_per_sample;
                acc += Self::decode_sample(bytes, off, self.is_float, self.bits);
            }
            out.push(acc / self.channels as f32);
        }
        // never let the backlog grow without bound
        let cap = FFT_N * 4;
        if out.len() > cap {
            let drop = out.len() - cap;
            out.drain(..drop);
        }
    }
}

// --------------------------------------------------------------------- fft ---

/// Iterative radix-2 FFT with a Hann window, sized for this one job.
struct Fft {
    pub(crate) n: usize,
    pub(crate) cos: Vec<f32>,
    pub(crate) sin: Vec<f32>,
    pub(crate) window: Vec<f32>,
    pub(crate) re: Vec<f32>,
    pub(crate) im: Vec<f32>,
    pub(crate) rev: Vec<usize>,
    /// band edges as FFT bin ranges, precomputed
    pub(crate) edges: Vec<(usize, usize)>,
    pub(crate) mag: Vec<f32>,
}

impl Fft {
    fn new(n: usize) -> Self {
        let mut cos = vec![0.0f32; n / 2];
        let mut sin = vec![0.0f32; n / 2];
        for i in 0..n / 2 {
            let a = -2.0 * std::f32::consts::PI * i as f32 / n as f32;
            cos[i] = a.cos();
            sin[i] = a.sin();
        }
        let window = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n as f32 - 1.0)).cos())
            .collect();
        let mut rev = vec![0usize; n];
        let bits = n.trailing_zeros();
        for (i, slot) in rev.iter_mut().enumerate() {
            *slot = ((i as u32).reverse_bits() >> (32 - bits)) as usize;
        }
        Fft {
            n,
            cos,
            sin,
            window,
            re: vec![0.0; n],
            im: vec![0.0; n],
            rev,
            edges: Vec::new(),
            mag: vec![0.0; n / 2],
        }
    }

    /// Band edges need the sample rate, so they are built lazily on first use.
    fn ensure_edges(&mut self, rate: f32) {
        if !self.edges.is_empty() {
            return;
        }
        let bin_hz = rate / self.n as f32;
        let ratio = (HIGH_HZ / LOW_HZ).powf(1.0 / BANDS as f32);
        let mut edges = Vec::with_capacity(BANDS);
        for b in 0..BANDS {
            let lo = LOW_HZ * ratio.powi(b as i32);
            let hi = LOW_HZ * ratio.powi(b as i32 + 1);
            let lo_bin = ((lo / bin_hz).floor() as usize).clamp(1, self.n / 2 - 1);
            let hi_bin = ((hi / bin_hz).ceil() as usize).clamp(lo_bin + 1, self.n / 2);
            edges.push((lo_bin, hi_bin));
        }
        self.edges = edges;
    }

    /// Fills `out` (BANDS entries) with 0..1 magnitudes for this window.
    fn analyze(&mut self, samples: &[f32], out: &mut [f32]) {
        let n = self.n;
        for i in 0..n {
            let s = samples.get(i).copied().unwrap_or(0.0) * self.window[i];
            self.re[self.rev[i]] = s;
            self.im[self.rev[i]] = 0.0;
        }
        // butterflies
        let mut len = 2;
        while len <= n {
            let half = len / 2;
            let step = n / len;
            let mut i = 0;
            while i < n {
                let mut j = i;
                let mut k = 0;
                while j < i + half {
                    let tre = self.re[j + half] * self.cos[k] - self.im[j + half] * self.sin[k];
                    let tim = self.re[j + half] * self.sin[k] + self.im[j + half] * self.cos[k];
                    self.re[j + half] = self.re[j] - tre;
                    self.im[j + half] = self.im[j] - tim;
                    self.re[j] += tre;
                    self.im[j] += tim;
                    j += 1;
                    k += step;
                }
                i += len;
            }
            len *= 2;
        }
        for i in 0..n / 2 {
            self.mag[i] =
                (self.re[i] * self.re[i] + self.im[i] * self.im[i]).sqrt() / (n as f32 * 0.25);
        }
        // dB -> 0..1 with a -70dB floor, then smooth attack/release per band
        for (b, (lo, hi)) in self.edges.clone().into_iter().enumerate() {
            let mut sum = 0.0;
            let count = (hi - lo).max(1) as f32;
            for i in lo..hi {
                sum += self.mag[i];
            }
            let amp = sum / count;
            let db = 20.0 * (amp + 1e-9).log10();
            let norm = ((db + 70.0) / 70.0).clamp(0.0, 1.0);
            let prev = out[b];
            out[b] = if norm > prev {
                norm
            } else {
                prev * 0.80 + norm * 0.20
            };
        }
    }
}

// ---------- audio visualizer commands ----------

/// Claim the system-audio capture (ref-counted, started by the first
/// visualizer widget). `fps` is the redraw rate the widget wants.
#[tauri::command]
pub(crate) fn floaty_audio_start(fps: Option<u32>, app: tauri::AppHandle) {
    start(&app, fps);
}

/// Release one visualizer's claim on the capture thread.
#[tauri::command]
pub(crate) fn floaty_audio_stop() {
    stop();
}

#[tauri::command]
pub(crate) fn floaty_audio_set_fps(fps: u32) {
    set_fps(fps);
}

/// False when loopback capture could not start, so the visualizer can say so
/// instead of sitting there as a flat line.
#[tauri::command]
pub(crate) fn floaty_audio_status() -> bool {
    is_running()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, rate: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / rate).sin() * 0.5)
            .collect()
    }

    #[test]
    fn fft_finds_the_tone_bin() {
        let rate = 48_000.0;
        let mut fft = Fft::new(FFT_N);
        fft.ensure_edges(rate);
        let mut out = vec![0.0f32; BANDS];
        let samples = tone(1000.0, rate, FFT_N);
        fft.analyze(&samples, &mut out);
        // the loudest raw bin should sit at 1000Hz +/- one bin
        let peak = fft
            .mag
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        let hz = peak as f32 * rate / FFT_N as f32;
        assert!((hz - 1000.0).abs() < 60.0, "peak bin was {hz}Hz");
    }

    #[test]
    fn bands_are_ordered_and_react_to_a_tone() {
        let rate = 48_000.0;
        let mut fft = Fft::new(FFT_N);
        fft.ensure_edges(rate);
        assert_eq!(fft.edges.len(), BANDS);
        for w in fft.edges.windows(2) {
            assert!(
                w[0].0 <= w[1].0 && w[0].1 <= w[1].1,
                "band edges must ascend"
            );
            assert!(w[1].0 >= w[0].1 - 1, "bands must not invert");
        }
        let mut quiet = vec![0.0f32; BANDS];
        fft.analyze(&vec![0.0f32; FFT_N], &mut quiet);
        let mut loud = vec![0.0f32; BANDS];
        fft.analyze(&tone(1000.0, rate, FFT_N), &mut loud);
        let q: f32 = quiet.iter().sum();
        let l: f32 = loud.iter().sum();
        assert!(l > q, "a tone must raise total band energy ({l} vs {q})");
        assert!(loud.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn stereo_float_is_downmixed_to_mono() {
        #[cfg(windows)]
        {
            let fmt = AudioFormat {
                channels: 2,
                rate: 48_000.0,
                bits: 32,
                is_float: true,
            };
            // two frames: (0.5, 0.5) and (-1.0, 0.0)
            let mut bytes = Vec::new();
            for v in [0.5f32, 0.5, -1.0, 0.0] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let mut out = Vec::new();
            fmt.append_mono(&bytes, 2, &mut out);
            assert_eq!(out.len(), 2);
            assert!((out[0] - 0.5).abs() < 1e-6);
            assert!((out[1] + 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn refcount_never_underflows() {
        stop();
        stop();
        assert_eq!(STATE.lock().unwrap().clients, 0);
        assert!(!is_running());
    }

    #[cfg(windows)]
    #[test]
    fn audio_format_rejects_malformed_or_unsupported_mix_formats() {
        use windows::Win32::Media::Audio::WAVEFORMATEX;
        // 0 channels / 0 block align must be rejected
        let zero = WAVEFORMATEX {
            wFormatTag: 1, // WAVE_FORMAT_PCM
            nChannels: 0,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 0,
            nBlockAlign: 0,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        assert!(unsafe { AudioFormat::parse(&zero) }.is_none());

        // Non-PCM / non-IEEE-float tag (e.g. compressed format 0x0055 MP3) must be rejected
        let mp3 = WAVEFORMATEX {
            wFormatTag: 0x0055,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 192_000,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        assert!(unsafe { AudioFormat::parse(&mp3) }.is_none());

        // Mismatched nBlockAlign must be rejected
        let bad_align = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 192_000,
            nBlockAlign: 8, // expected 4 for 2ch * 16bit
            wBitsPerSample: 16,
            cbSize: 0,
        };
        assert!(unsafe { AudioFormat::parse(&bad_align) }.is_none());

        // Valid 16-bit stereo PCM is accepted
        let pcm = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 192_000,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let parsed = unsafe { AudioFormat::parse(&pcm) }.expect("valid 16-bit PCM");
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.bits, 16);
        assert!(!parsed.is_float);
        assert_eq!(parsed.bytes_for(usize::MAX), 0);
    }
}
