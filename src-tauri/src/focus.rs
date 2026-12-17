//! Focus Flow: one focus session shared by every clock and the launcher palette.
//!
//! The session is authoritative state in Rust. Clocks render it; they do not own
//! timers of their own. Wall-clock deadlines are used so a remount or a stalled
//! renderer does not lose time, and every session carries a generation token so a
//! worker from an older session can never transition a newer one.
//!
//! The session lives in memory only: restarting Floaty resets it. Nothing is
//! written into clock records to fake a remaining time.

use crate::*;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub(crate) const FOCUS_SCENE_NAME: &str = "Focus";
pub(crate) const MIN_FOCUS_SECS: u64 = 60;
pub(crate) const MAX_FOCUS_SECS: u64 = 10_800;
pub(crate) const MAX_BREAK_SECS: u64 = 3_600;
pub(crate) const PALETTE_FOCUS_MINS: u64 = 25;
pub(crate) const PALETTE_BREAK_SECS: u64 = 5 * 60;

/// What every clock and the palette can see.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusView {
    /// `idle`, `focus`, or `break`.
    pub phase: String,
    pub running: bool,
    pub remaining_secs: u64,
    pub focus_secs: u64,
    pub break_secs: u64,
    pub rounds: u32,
}

/// Which half of the cycle the session is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Focus,
    Break,
}

impl Phase {
    fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Focus => "focus",
            Phase::Break => "break",
        }
    }
}

/// The motion values Focus Flow replaced, so they can be handed back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionBackup {
    pub animation_mode: String,
    pub animated_ratio: f64,
}

#[derive(Debug, Clone)]
pub struct FocusInner {
    pub phase: Phase,
    pub running: bool,
    pub focus_secs: u64,
    pub break_secs: u64,
    pub rounds: u32,
    pub deadline_ms: Option<u64>,
    /// Remaining time while paused. While running, the deadline is the truth.
    pub remaining_ms: u64,
    /// Bumped on every start and stop; a worker proves it still owns the session.
    pub generation: u64,
    /// `Some` while Focus Flow owns the calm motion values it wrote.
    pub motion: Option<MotionBackup>,
}

impl Default for FocusInner {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            running: false,
            focus_secs: 0,
            break_secs: 0,
            rounds: 0,
            deadline_ms: None,
            remaining_ms: 0,
            generation: 0,
            motion: None,
        }
    }
}

impl FocusInner {
    fn view(&self, now_ms: u64) -> FocusView {
        if self.phase == Phase::Idle {
            return FocusView {
                phase: Phase::Idle.as_str().to_string(),
                running: false,
                remaining_secs: 0,
                focus_secs: 0,
                break_secs: 0,
                rounds: 0,
            };
        }
        let remaining_ms = if self.running {
            self.deadline_ms.unwrap_or(now_ms).saturating_sub(now_ms)
        } else {
            self.remaining_ms
        };
        FocusView {
            phase: self.phase.as_str().to_string(),
            running: self.running,
            remaining_secs: secs_ceil(remaining_ms),
            focus_secs: self.focus_secs,
            break_secs: self.break_secs,
            rounds: self.rounds,
        }
    }
}

/// Tauri managed state for the one focus session.
pub(crate) struct FocusState(pub(crate) Mutex<FocusInner>);

pub(crate) fn new_state() -> FocusState {
    FocusState(Mutex::new(FocusInner::default()))
}

pub(crate) fn now_ms() -> u64 {
    static CLOCK_ORIGIN: OnceLock<Instant> = OnceLock::new();
    CLOCK_ORIGIN.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn secs_ceil(ms: u64) -> u64 {
    ms.div_ceil(1000)
}

/// The result of moving a running session to `now`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advance {
    pub phase: Phase,
    pub rounds: u32,
    pub remaining_ms: u64,
    /// The deadline passed, so the phase/remaining values above are new.
    pub expired: bool,
}

/// Pure wall-clock arithmetic for a running session.
///
/// `deadline_ms` is when the *current* phase ends. When `now` is past it, the
/// overshoot is walked through whole focus/break cycles arithmetically, so a
/// laptop that slept for eight hours lands in the right phase after one call
/// rather than looping over thousands of boundaries.
pub fn plan_advance(
    phase: Phase,
    focus_secs: u64,
    break_secs: u64,
    rounds: u32,
    deadline_ms: u64,
    now_ms: u64,
) -> Option<Advance> {
    if phase == Phase::Idle {
        return None;
    }
    if now_ms < deadline_ms {
        return Some(Advance {
            phase,
            rounds,
            remaining_ms: deadline_ms - now_ms,
            expired: false,
        });
    }

    let focus_ms = focus_secs.saturating_mul(1000);
    let break_ms = break_secs.saturating_mul(1000);
    let cycle_ms = focus_ms.saturating_add(break_ms);
    if focus_ms == 0 || cycle_ms == 0 {
        return Some(Advance {
            phase: Phase::Idle,
            rounds,
            remaining_ms: 0,
            expired: true,
        });
    }

    let overshoot = now_ms - deadline_ms;
    // Phase-specific arithmetic:
    // - a focus completes `focus_ms` after the focus started, then every cycle;
    // - a break's next focus completes one full cycle after the break started.
    let (completions, pos) = match phase {
        Phase::Focus => {
            let since_start = focus_ms.saturating_add(overshoot);
            let pos = since_start % cycle_ms;
            (since_start / cycle_ms + u64::from(pos >= focus_ms), pos)
        }
        Phase::Break => (overshoot / cycle_ms, overshoot % cycle_ms),
        Phase::Idle => return None,
    };
    let next_phase = if pos < focus_ms {
        Phase::Focus
    } else {
        Phase::Break
    };
    let remaining_ms = if pos < focus_ms {
        focus_ms - pos
    } else {
        cycle_ms - pos
    };

    Some(Advance {
        phase: next_phase,
        rounds: rounds.saturating_add(completions.min(u32::MAX as u64) as u32),
        remaining_ms,
        expired: true,
    })
}

/// The running/paused fields after a toggle press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TogglePlan {
    pub running: bool,
    pub deadline_ms: Option<u64>,
    pub remaining_ms: u64,
}

/// Pause exactly where the clock is, or resume with a fresh wall-clock deadline.
pub fn plan_toggle(
    running: bool,
    deadline_ms: Option<u64>,
    remaining_ms: u64,
    now_ms: u64,
) -> TogglePlan {
    if running {
        let left = deadline_ms.unwrap_or(now_ms).saturating_sub(now_ms);
        TogglePlan {
            running: false,
            deadline_ms: None,
            remaining_ms: left,
        }
    } else {
        TogglePlan {
            running: true,
            deadline_ms: Some(now_ms.saturating_add(remaining_ms)),
            remaining_ms,
        }
    }
}

/// End the session in place, returning the motion values Focus Flow owns.
///
/// The generation is bumped first, so any worker that was ticking this session
/// stops instead of transitioning a later one.
pub fn end_session(inner: &mut FocusInner) -> Option<MotionBackup> {
    inner.generation = inner.generation.wrapping_add(1);
    let hand_back = inner.motion.take();
    let generation = inner.generation;
    *inner = FocusInner {
        generation,
        ..FocusInner::default()
    };
    hand_back
}

/// Validate the durations a session may start with.
pub fn validate_durations(focus_secs: u64, break_secs: u64) -> Result<(), String> {
    if !(MIN_FOCUS_SECS..=MAX_FOCUS_SECS).contains(&focus_secs) {
        return Err(format!(
            "focus length must be between {} and {} seconds",
            MIN_FOCUS_SECS, MAX_FOCUS_SECS
        ));
    }
    if break_secs > MAX_BREAK_SECS {
        return Err(format!(
            "break length must be between 0 and {MAX_BREAK_SECS} seconds"
        ));
    }
    Ok(())
}

/// Pick the unique scene named `Focus`, if the user saved one.
///
/// Names are compared case-insensitively. A corrupt document with two matches is
/// an honest error rather than an arbitrary pick.
pub fn select_focus_scene(scenes: &[scenes::SceneSummary]) -> Result<Option<String>, String> {
    let matches: Vec<&scenes::SceneSummary> = scenes
        .iter()
        .filter(|s| s.name.trim().eq_ignore_ascii_case(FOCUS_SCENE_NAME))
        .collect();
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches[0].id.clone())),
        _ => Err(format!(
            "more than one scene is named '{FOCUS_SCENE_NAME}'; rename one before starting focus"
        )),
    }
}

fn focus_scene_id(app: &AppHandle) -> Result<Option<String>, String> {
    let Some(state) = app.try_state::<scenes::SceneState>() else {
        return Ok(None);
    };
    let guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
    select_focus_scene(&guard.list())
}

// ---------- motion ownership ----------

/// The motion values to write when focus starts, and the values to hand back.
pub fn calm_motion(live: &FloatSettings) -> (FloatSettings, MotionBackup) {
    let backup = MotionBackup {
        animation_mode: live.animation_mode.clone(),
        animated_ratio: live.animated_ratio,
    };
    let mut calm = live.clone();
    calm.animation_mode = "static".to_string();
    calm.animated_ratio = 0.0;
    (calm, backup)
}

/// Decide what to hand back when focus ends.
///
/// Each field is restored only when the live value still equals the calm value
/// Focus Flow wrote. A value the user changed during focus stays theirs.
pub fn restored_motion(backup: &MotionBackup, live: &FloatSettings) -> Option<(String, f64)> {
    let mut mode = live.animation_mode.clone();
    let mut ratio = live.animated_ratio;
    let mut changed = false;
    if live.animation_mode == "static" {
        mode = backup.animation_mode.clone();
        changed = true;
    }
    if live.animated_ratio == 0.0 {
        ratio = backup.animated_ratio;
        changed = true;
    }
    changed.then_some((mode, ratio))
}

fn motion_backup_file(app: &AppHandle) -> std::path::PathBuf {
    store::app_data_dir(app).join("focus-motion-backup.json")
}

fn save_motion_backup_file(app: &AppHandle, backup: &MotionBackup) {
    if let Ok(json) = serde_json::to_string_pretty(backup) {
        let _ = store::write_text_atomic(&motion_backup_file(app), &json);
    }
}

fn clear_motion_backup_file(app: &AppHandle) {
    let _ = std::fs::remove_file(motion_backup_file(app));
}

/// Restore any motion backup left on disk if the app crashed or exited while
/// Focus Flow had calmed desktop motion.
pub(crate) fn restore_stale_backup(app: &AppHandle) {
    let path = motion_backup_file(app);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    if let Ok(backup) = serde_json::from_str::<MotionBackup>(&text) {
        hand_back_motion(app, &backup);
        log_line(
            app,
            "focus: restored motion settings left from previous session",
        );
    }
    let _ = std::fs::remove_file(&path);
}

fn capture_calm(app: &AppHandle) -> Option<MotionBackup> {
    let (calm, (backup, changed)) = modify_settings(app, |live| {
        let (calm, backup) = calm_motion(live);
        let changed = calm.animation_mode != live.animation_mode
            || calm.animated_ratio != live.animated_ratio;
        if changed {
            save_motion_backup_file(app, &backup);
            *live = calm;
        }
        (backup, changed)
    });
    if changed {
        app.emit("floaty-settings-changed", &calm).ok();
    }
    Some(backup)
}

fn hand_back_motion(app: &AppHandle, backup: &MotionBackup) {
    let (updated, changed) = modify_settings(app, |live| {
        if let Some((mode, ratio)) = restored_motion(backup, live) {
            live.animation_mode = mode;
            live.animated_ratio = ratio;
            true
        } else {
            false
        }
    });
    if changed {
        app.emit("floaty-settings-changed", &updated).ok();
    }
    clear_motion_backup_file(app);
}

/// Serializes focus lifecycle transitions (start / pause / stop / timer advance) so
/// settings calm/restore never interleaves with a concurrent stop or phase switch.
static FOCUS_TRANSITION_LOCK: Mutex<()> = Mutex::new(());

// ---------- session transitions ----------

fn refresh(app: &AppHandle, owner_generation: Option<u64>) -> Option<FocusView> {
    let _op = FOCUS_TRANSITION_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    refresh_locked(app, owner_generation)
}

fn refresh_locked(app: &AppHandle, owner_generation: Option<u64>) -> Option<FocusView> {
    let state = app.try_state::<FocusState>()?;
    let view;
    let mut need_calm = false;
    let mut to_restore: Option<MotionBackup> = None;
    let now = now_ms();
    {
        let mut inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(generation) = owner_generation {
            if inner.generation != generation {
                return None;
            }
        }
        if inner.phase == Phase::Idle {
            return Some(inner.view(now));
        }
        if !inner.running {
            return Some(inner.view(now));
        }
        let deadline = inner.deadline_ms.unwrap_or(now);
        let plan = plan_advance(
            inner.phase,
            inner.focus_secs,
            inner.break_secs,
            inner.rounds,
            deadline,
            now,
        )?;
        if !plan.expired {
            return Some(inner.view(now));
        }

        let previous = inner.phase;
        inner.phase = plan.phase;
        inner.rounds = plan.rounds;
        inner.remaining_ms = plan.remaining_ms;
        inner.deadline_ms = Some(now.saturating_add(plan.remaining_ms));

        if inner.phase != previous {
            match inner.phase {
                Phase::Focus if inner.motion.is_none() => {
                    need_calm = true;
                }
                Phase::Break => {
                    to_restore = inner.motion.take();
                }
                _ => {}
            }
        }
        view = inner.view(now);
    }

    // Release FocusState before performing disk/settings I/O.
    if need_calm {
        if let Some(backup) = capture_calm(app) {
            if let Ok(mut inner) = state.0.lock() {
                if inner.phase == Phase::Focus && inner.motion.is_none() {
                    inner.motion = Some(backup);
                }
            }
        }
    } else if let Some(backup) = to_restore {
        hand_back_motion(app, &backup);
    }

    app.emit("floaty-focus-changed", &view).ok();
    Some(view)
}

fn spawn_worker(app: AppHandle, generation: u64) {
    std::thread::spawn(move || loop {
        if crate::wait_or_shutdown(Duration::from_millis(200)) {
            return;
        }
        if refresh(&app, Some(generation)).is_none() {
            return;
        }
    });
}

/// Start a session. Fails when one is already active rather than resetting it.
pub(crate) fn start_session(
    app: &AppHandle,
    focus_secs: u64,
    break_secs: u64,
) -> Result<FocusView, String> {
    validate_durations(focus_secs, break_secs)?;
    let _op = FOCUS_TRANSITION_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    {
        let state = app.state::<FocusState>();
        let inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
        if inner.phase != Phase::Idle {
            return Err("a focus session is already running".to_string());
        }
    }

    // The user's `Focus` scene is applied once, before the session exists: if it
    // cannot be applied, the start is refused rather than half-done.
    if let Some(id) = focus_scene_id(app)? {
        floaty_scene_apply(id, app.clone())?;
    }

    // Capture calm motion while holding FOCUS_TRANSITION_LOCK so stop/refresh cannot interleave.
    let backup = capture_calm(app);
    let generation;
    let view = {
        let state = app.state::<FocusState>();
        let mut inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.generation = inner.generation.wrapping_add(1);
        generation = inner.generation;
        inner.phase = Phase::Focus;
        inner.running = true;
        inner.focus_secs = focus_secs;
        inner.break_secs = break_secs;
        inner.rounds = 0;
        inner.remaining_ms = focus_secs.saturating_mul(1000);
        let now = now_ms();
        inner.deadline_ms = Some(now.saturating_add(inner.remaining_ms));
        inner.motion = backup;
        inner.view(now)
    };

    spawn_worker(app.clone(), generation);
    app.emit("floaty-focus-changed", &view).ok();
    Ok(view)
}

fn current_view(app: &AppHandle) -> FocusView {
    refresh(app, None).unwrap_or(FocusView {
        phase: "idle".to_string(),
        running: false,
        remaining_secs: 0,
        focus_secs: 0,
        break_secs: 0,
        rounds: 0,
    })
}

/// Pause a running session, or resume a paused one. Errors when idle.
pub(crate) fn pause_or_resume(app: &AppHandle) -> Result<FocusView, String> {
    let _op = FOCUS_TRANSITION_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    {
        let state = app.state::<FocusState>();
        let inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
        if inner.phase == Phase::Idle {
            return Err("no focus session is running".to_string());
        }
    }
    // Fold in any deadline that passed before pausing.
    let _ = refresh_locked(app, None);

    let view;
    let now = now_ms();
    {
        let state = app.state::<FocusState>();
        let mut inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
        if inner.phase == Phase::Idle {
            return Err("no focus session is running".to_string());
        }
        let plan = plan_toggle(inner.running, inner.deadline_ms, inner.remaining_ms, now);
        inner.running = plan.running;
        inner.deadline_ms = plan.deadline_ms;
        inner.remaining_ms = plan.remaining_ms;
        view = inner.view(now);
    }
    app.emit("floaty-focus-changed", &view).ok();
    Ok(view)
}

/// End the session (idle is a no-op) and hand back the motion values it owns.
pub(crate) fn stop_session(app: &AppHandle) -> FocusView {
    let _op = FOCUS_TRANSITION_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let view;
    let backup = {
        let state = app.state::<FocusState>();
        let mut inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
        let hand_back = end_session(&mut inner);
        view = inner.view(now_ms());
        hand_back
    };
    if let Some(backup) = backup {
        hand_back_motion(app, &backup);
    }
    app.emit("floaty-focus-changed", &view).ok();
    view
}

/// The clock's toggle: start when idle, pause when running, resume when paused.
pub(crate) fn toggle_session(
    app: &AppHandle,
    focus_secs: u64,
    break_secs: u64,
) -> Result<FocusView, String> {
    let idle = {
        let state = app.state::<FocusState>();
        let inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.phase == Phase::Idle
    };
    if idle {
        start_session(app, focus_secs, break_secs)
    } else {
        pause_or_resume(app)
    }
}

/// Is a session active (running or paused)?
pub(crate) fn is_active(app: &AppHandle) -> bool {
    let state = app.state::<FocusState>();
    let inner = state.0.lock().unwrap_or_else(|e| e.into_inner());
    inner.phase != Phase::Idle
}

// ---------- commands ----------

#[tauri::command]
pub(crate) fn floaty_focus_state(app: AppHandle) -> FocusView {
    current_view(&app)
}

#[tauri::command]
pub(crate) fn floaty_focus_toggle(
    focus_secs: u64,
    break_secs: u64,
    app: AppHandle,
) -> Result<FocusView, String> {
    toggle_session(&app, focus_secs, break_secs)
}

#[tauri::command]
pub(crate) fn floaty_focus_stop(app: AppHandle) -> FocusView {
    stop_session(&app)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings value with only the two motion fields set, the way a real
    /// `floaty-settings.json` is read (every other field has a serde default).
    fn motion_settings(mode: &str, ratio: f64) -> FloatSettings {
        serde_json::from_value(serde_json::json!({
            "animation_mode": mode,
            "animated_ratio": ratio,
        }))
        .expect("settings with defaults")
    }

    fn calmed() -> FloatSettings {
        motion_settings("static", 0.0)
    }

    #[test]
    fn duration_bounds_are_enforced() {
        assert!(validate_durations(MIN_FOCUS_SECS, 300).is_ok());
        assert!(validate_durations(MAX_FOCUS_SECS, MAX_BREAK_SECS).is_ok());
        assert!(validate_durations(MIN_FOCUS_SECS, 0).is_ok());
        assert!(validate_durations(59, 300).is_err());
        assert!(validate_durations(MAX_FOCUS_SECS + 1, 300).is_err());
        assert!(validate_durations(25 * 60, MAX_BREAK_SECS + 1).is_err());
    }

    #[test]
    fn focus_end_enters_break_and_counts_the_round() {
        let plan = plan_advance(Phase::Focus, 25 * 60, 5 * 60, 0, 1_000_000, 1_000_000)
            .expect("running plan");
        assert!(plan.expired);
        assert_eq!(plan.phase, Phase::Break);
        assert_eq!(plan.rounds, 1);
        assert_eq!(plan.remaining_ms, 5 * 60 * 1000);
    }

    #[test]
    fn break_end_enters_focus_without_another_round() {
        let plan = plan_advance(Phase::Break, 25 * 60, 5 * 60, 1, 1_000_000, 1_000_000)
            .expect("running plan");
        assert_eq!(plan.phase, Phase::Focus);
        assert_eq!(plan.rounds, 1);
        assert_eq!(plan.remaining_ms, 25 * 60 * 1000);
    }

    #[test]
    fn before_the_deadline_nothing_transitions() {
        let plan = plan_advance(Phase::Focus, 60, 60, 0, 50_000, 20_000).expect("running plan");
        assert!(!plan.expired);
        assert_eq!(plan.phase, Phase::Focus);
        assert_eq!(plan.remaining_ms, 30_000);
    }

    #[test]
    fn overshoot_walks_whole_cycles_deterministically() {
        // 25m focus + 5m break, woken 40 minutes after the focus was due to end.
        let focus = 25 * 60 * 1000u64;
        let now = 1_000_000 + 40 * 60 * 1000;
        let plan =
            plan_advance(Phase::Focus, 25 * 60, 5 * 60, 0, 1_000_000, now).expect("running plan");
        // deadline + 40m = two full cycles (60m) + 5m into the next focus.
        assert_eq!(plan.phase, Phase::Focus);
        assert_eq!(plan.rounds, 2);
        assert_eq!(plan.remaining_ms, focus - 5 * 60 * 1000);
    }

    #[test]
    fn a_zero_break_does_not_loop_forever() {
        let plan = plan_advance(Phase::Focus, 60, 0, 0, 61_000, 62_000).expect("running plan");
        assert_eq!(plan.phase, Phase::Focus);
        assert_eq!(plan.rounds, 1);
        assert_eq!(plan.remaining_ms, 59_000);
    }

    #[test]
    fn idle_has_no_plan() {
        assert!(plan_advance(Phase::Idle, 60, 60, 0, 0, 1).is_none());
    }

    #[test]
    fn a_duplicate_focus_scene_is_an_honest_error() {
        let one = scenes::SceneSummary {
            id: "scene-1".into(),
            name: "focus".into(),
            count: 1,
            updated_at: 1,
        };
        let other = scenes::SceneSummary {
            id: "scene-2".into(),
            name: "Focus".into(),
            count: 2,
            updated_at: 2,
        };
        assert_eq!(
            select_focus_scene(std::slice::from_ref(&one)).unwrap(),
            Some("scene-1".to_string())
        );
        assert!(select_focus_scene(&[]).unwrap().is_none());
        assert!(select_focus_scene(&[one, other]).is_err());
    }

    #[test]
    fn pause_keeps_the_exact_remaining_time_and_resume_sets_a_new_deadline() {
        // 4m32s left when pause is pressed.
        let paused = plan_toggle(true, Some(1_272_000), 0, 1_000_000);
        assert!(!paused.running);
        assert_eq!(paused.deadline_ms, None);
        assert_eq!(paused.remaining_ms, 272_000);

        // A resume later is measured from *now*, not from the old deadline.
        let resumed = plan_toggle(false, None, paused.remaining_ms, 9_000_000);
        assert!(resumed.running);
        assert_eq!(resumed.remaining_ms, 272_000);
        assert_eq!(resumed.deadline_ms, Some(9_272_000));
    }

    #[test]
    fn stopping_in_focus_hands_motion_back_and_clears_the_session() {
        let mut inner = FocusInner {
            phase: Phase::Focus,
            running: true,
            focus_secs: 25 * 60,
            break_secs: 5 * 60,
            rounds: 2,
            deadline_ms: Some(1_000),
            remaining_ms: 0,
            generation: 7,
            motion: Some(MotionBackup {
                animation_mode: "wave".into(),
                animated_ratio: 42.0,
            }),
        };
        let hand_back = end_session(&mut inner).expect("focus owned motion");
        assert_eq!(hand_back.animation_mode, "wave");
        assert_eq!(inner.phase, Phase::Idle);
        assert!(!inner.running);
        assert_eq!(inner.rounds, 0);
        assert!(inner.motion.is_none());
        // The stale worker's generation no longer matches.
        assert_eq!(inner.generation, 8);
    }

    #[test]
    fn stopping_in_break_has_no_motion_to_hand_back() {
        let mut inner = FocusInner {
            phase: Phase::Break,
            running: true,
            focus_secs: 25 * 60,
            break_secs: 5 * 60,
            rounds: 1,
            deadline_ms: Some(1_000),
            remaining_ms: 0,
            generation: 3,
            motion: None,
        };
        assert!(end_session(&mut inner).is_none());
        assert_eq!(inner.generation, 4);
        assert_eq!(inner.phase, Phase::Idle);
    }

    #[test]
    fn calm_motion_remembers_what_it_replaced() {
        let live = motion_settings("wave", 42.0);
        let (calm, backup) = calm_motion(&live);
        assert_eq!(calm.animation_mode, "static");
        assert_eq!(calm.animated_ratio, 0.0);
        assert_eq!(backup.animation_mode, "wave");
        assert_eq!(backup.animated_ratio, 42.0);
    }

    #[test]
    fn hand_back_restores_only_values_focus_still_owns() {
        let backup = MotionBackup {
            animation_mode: "wave".into(),
            animated_ratio: 42.0,
        };
        // Untouched calm values come back.
        assert_eq!(
            restored_motion(&backup, &calmed()),
            Some(("wave".to_string(), 42.0))
        );

        // The user picked a different motion during focus: theirs stays.
        let mut mine = calmed();
        mine.animation_mode = "gentle".into();
        mine.animated_ratio = 30.0;
        assert_eq!(restored_motion(&backup, &mine), None);

        // One field changed by the user, the other still ours.
        let mut partly = calmed();
        partly.animated_ratio = 30.0;
        assert_eq!(
            restored_motion(&backup, &partly),
            Some(("wave".to_string(), 30.0))
        );
    }
}
