//! Palette command mode: explicit `>` query parsing, command-hit construction,
//! and whitelisted action execution.
//!
//! Ordinary launcher search delegates here only when the trimmed query begins with `>`.
//! Only backend-generated, typed `PaletteAction` payloads are runnable.

use crate::launcher_palette::PaletteRun;
use crate::palette::{PaletteAction, PaletteHit};
use crate::scenes::{validate_scene_name, SceneState, SceneSummary};
use crate::*;
use tauri::{AppHandle, Emitter, Manager};

/// Possible outcomes when resolving a scene name against existing scenes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneResolution {
    Exact(SceneSummary),
    Ambiguous(Vec<String>),
    NotFound,
}

/// Resolves a scene name query case-insensitively against available scene summaries.
///
/// Priority:
///
/// 1. Exact case-insensitive match.
/// 2. Unique prefix match.
///
/// Multiple matches in either step are treated as ambiguous.
pub fn resolve_scene_name(query: &str, scenes: &[SceneSummary]) -> SceneResolution {
    let q = query.trim();
    if q.is_empty() {
        return SceneResolution::NotFound;
    }

    // 1. Exact case-insensitive match
    let exact_matches: Vec<&SceneSummary> = scenes
        .iter()
        .filter(|s| s.name.trim().eq_ignore_ascii_case(q))
        .collect();

    if exact_matches.len() == 1 {
        return SceneResolution::Exact(exact_matches[0].clone());
    }
    if exact_matches.len() > 1 {
        return SceneResolution::Ambiguous(exact_matches.iter().map(|s| s.name.clone()).collect());
    }

    // 2. Prefix match if no exact match
    let prefix_matches: Vec<&SceneSummary> = scenes
        .iter()
        .filter(|s| {
            s.name
                .trim()
                .to_lowercase()
                .starts_with(&q.to_lowercase())
        })
        .collect();

    if prefix_matches.len() == 1 {
        return SceneResolution::Exact(prefix_matches[0].clone());
    }
    if prefix_matches.len() > 1 {
        return SceneResolution::Ambiguous(prefix_matches.iter().map(|s| s.name.clone()).collect());
    }

    SceneResolution::NotFound
}

/// Create a non-runnable command-mode usage or error row.
fn command_usage_hit(title: impl Into<String>, subtitle: impl Into<String>) -> PaletteHit {
    PaletteHit {
        kind: "command".to_string(),
        title: title.into(),
        subtitle: subtitle.into(),
        icon: String::new(),
        id: None,
        path: None,
        command: None,
    }
}

/// Create a runnable command-mode hit.
fn command_action_hit(
    title: impl Into<String>,
    subtitle: impl Into<String>,
    action: PaletteAction,
) -> PaletteHit {
    PaletteHit {
        kind: "command".to_string(),
        title: title.into(),
        subtitle: subtitle.into(),
        icon: String::new(),
        id: None,
        path: None,
        command: Some(action),
    }
}

/// Available non-focus commands listed for bare `>`.
fn available_commands_list() -> Vec<PaletteHit> {
    vec![
        command_action_hit(
            "> tidy",
            "tidy desktop floaties onto grid",
            PaletteAction::new("tidy", None),
        ),
        command_action_hit(
            "> undo",
            "undo the last desktop change",
            PaletteAction::new("undo", None),
        ),
        command_action_hit(
            "> redo",
            "redo the last undone desktop change",
            PaletteAction::new("redo", None),
        ),
        command_usage_hit(
            "> note <text>",
            "create a new sticky note with text",
        ),
        command_usage_hit(
            "> scene save <name>",
            "save current desktop layout as a named scene",
        ),
        command_usage_hit(
            "> scene <name>",
            "apply a saved desktop scene",
        ),
        command_action_hit(
            "> focus",
            "start a 25-minute focus session",
            PaletteAction::new("focus_start", None),
        ),
        command_usage_hit(
            "> focus <minutes>",
            "start a focus session of 1 to 180 minutes",
        ),
        command_usage_hit("> focus pause", "pause or resume the focus session"),
        command_usage_hit("> focus stop", "end the focus session"),
    ]
}

/// Pure parser that turns a command-mode query starting with `>` into command rows.
///
/// Returns empty if the trimmed query does not begin with `>`.
pub fn parse_command_query(query: &str, scenes: &[SceneSummary]) -> Vec<PaletteHit> {
    let trimmed = query.trim();
    let Some(after_gt) = trimmed.strip_prefix('>') else {
        return Vec::new();
    };

    let rest = after_gt.trim_start();
    if rest.is_empty() {
        return available_commands_list();
    }

    // Split off the command verb (e.g. "tidy", "undo", "redo", "note", "scene")
    let mut parts = rest.splitn(2, char::is_whitespace);
    let verb = parts.next().unwrap_or("");
    let raw_tail = parts.next();

    match verb.to_lowercase().as_str() {
        "tidy" => {
            if let Some(extra) = raw_tail {
                if !extra.trim().is_empty() {
                    return vec![command_usage_hit(
                        "> tidy",
                        "unexpected argument; usage: > tidy",
                    )];
                }
            }
            vec![command_action_hit(
                "> tidy",
                "tidy desktop floaties onto grid",
                PaletteAction::new("tidy", None),
            )]
        }
        "undo" => {
            if let Some(extra) = raw_tail {
                if !extra.trim().is_empty() {
                    return vec![command_usage_hit(
                        "> undo",
                        "unexpected argument; usage: > undo",
                    )];
                }
            }
            vec![command_action_hit(
                "> undo",
                "undo the last desktop change",
                PaletteAction::new("undo", None),
            )]
        }
        "redo" => {
            if let Some(extra) = raw_tail {
                if !extra.trim().is_empty() {
                    return vec![command_usage_hit(
                        "> redo",
                        "unexpected argument; usage: > redo",
                    )];
                }
            }
            vec![command_action_hit(
                "> redo",
                "redo the last undone desktop change",
                PaletteAction::new("redo", None),
            )]
        }
        "note" => {
            let Some(tail) = raw_tail else {
                return vec![command_usage_hit(
                    "> note <text>",
                    "note text cannot be blank; usage: > note <text>",
                )];
            };
            if tail.trim().is_empty() {
                return vec![command_usage_hit(
                    "> note <text>",
                    "note text cannot be blank; usage: > note <text>",
                )];
            }
            // Preserve exact text without trimming interior/leading intent beyond
            // trimming line-ending whitespace from the input query.
            let text = tail.trim_end();
            vec![command_action_hit(
                format!("> note {text}"),
                "create a new sticky note with this text",
                PaletteAction::new("note", Some(text.to_string())),
            )]
        }
        "scene" => {
            let Some(tail) = raw_tail else {
                // Bare "> scene"
                if scenes.is_empty() {
                    return vec![command_usage_hit(
                        "> scene <name>",
                        "no saved scenes; usage: > scene save <name>",
                    )];
                }
                return scenes
                    .iter()
                    .take(crate::palette::MAX_HITS)
                    .map(|s| {
                        let noun = if s.count == 1 { "floatie" } else { "floaties" };
                        command_action_hit(
                            format!("> scene {}", s.name),
                            format!("apply scene '{}' ({} {noun})", s.name, s.count),
                            PaletteAction::new("scene_apply", Some(s.id.clone())),
                        )
                    })
                    .collect();
            };

            let tail_trimmed = tail.trim_start();
            if tail_trimmed.is_empty() {
                if scenes.is_empty() {
                    return vec![command_usage_hit(
                        "> scene <name>",
                        "no saved scenes; usage: > scene save <name>",
                    )];
                }
                return scenes
                    .iter()
                    .take(crate::palette::MAX_HITS)
                    .map(|s| {
                        let noun = if s.count == 1 { "floatie" } else { "floaties" };
                        command_action_hit(
                            format!("> scene {}", s.name),
                            format!("apply scene '{}' ({} {noun})", s.name, s.count),
                            PaletteAction::new("scene_apply", Some(s.id.clone())),
                        )
                    })
                    .collect();
            }

            // Check if sub-command is "save"
            let mut sub_parts = tail_trimmed.splitn(2, char::is_whitespace);
            let sub_verb = sub_parts.next().unwrap_or("");
            let save_tail = sub_parts.next();

            if sub_verb.eq_ignore_ascii_case("save") {
                let Some(name_raw) = save_tail else {
                    return vec![command_usage_hit(
                        "> scene save <name>",
                        "scene name cannot be blank; usage: > scene save <name>",
                    )];
                };
                let name = name_raw.trim();
                if name.is_empty() {
                    return vec![command_usage_hit(
                        "> scene save <name>",
                        "scene name cannot be blank; usage: > scene save <name>",
                    )];
                }

                // Check basic validation against existing scene names
                let existing_entries: Vec<scenes::SceneEntry> = scenes
                    .iter()
                    .map(|s| scenes::SceneEntry {
                        id: s.id.clone(),
                        name: s.name.clone(),
                        updated_at: s.updated_at,
                        items: Vec::new(),
                    })
                    .collect();

                match validate_scene_name(name, &existing_entries, None) {
                    Ok(valid_name) => vec![command_action_hit(
                        format!("> scene save {valid_name}"),
                        format!("save current desktop layout as '{valid_name}'"),
                        PaletteAction::new("scene_save", Some(valid_name)),
                    )],
                    Err(err) => vec![command_usage_hit(
                        format!("> scene save {name}"),
                        err,
                    )],
                }
            } else {
                // "> scene <name>"
                let scene_name = tail_trimmed.trim();
                match resolve_scene_name(scene_name, scenes) {
                    SceneResolution::Exact(scene) => {
                        let noun = if scene.count == 1 { "floatie" } else { "floaties" };
                        vec![command_action_hit(
                            format!("> scene {}", scene.name),
                            format!("apply scene '{}' ({} {noun})", scene.name, scene.count),
                            PaletteAction::new("scene_apply", Some(scene.id)),
                        )]
                    }
                    SceneResolution::Ambiguous(names) => vec![command_usage_hit(
                        format!("> scene {scene_name}"),
                        format!(
                            "ambiguous scene name '{scene_name}'; matches: {}",
                            names.join(", ")
                        ),
                    )],
                    SceneResolution::NotFound => vec![command_usage_hit(
                        format!("> scene {scene_name}"),
                        format!("scene '{scene_name}' not found"),
                    )],
                }
            }
        }
        "focus" => {
            let tail = raw_tail.map(str::trim).unwrap_or("");
            if tail.is_empty() {
                return vec![command_action_hit(
                    "> focus",
                    "start a 25-minute focus session",
                    PaletteAction::new("focus_start", None),
                )];
            }
            if tail.eq_ignore_ascii_case("pause") {
                return vec![command_action_hit(
                    "> focus pause",
                    "pause or resume the focus session",
                    PaletteAction::new("focus_pause", None),
                )];
            }
            if tail.eq_ignore_ascii_case("stop") {
                return vec![command_action_hit(
                    "> focus stop",
                    "end the focus session",
                    PaletteAction::new("focus_stop", None),
                )];
            }
            match tail.parse::<u64>() {
                Ok(minutes) if (1..=180).contains(&minutes) => vec![command_action_hit(
                    format!("> focus {minutes}"),
                    format!("start a {minutes}-minute focus session"),
                    PaletteAction::new("focus_start", Some(minutes.to_string())),
                )],
                _ => vec![command_usage_hit(
                    format!("> focus {tail}"),
                    "focus length must be a whole number of minutes from 1 to 180",
                )],
            }
        }
        _ => vec![command_usage_hit(
            format!("> {rest}"),
            format!("unknown command '{rest}'; type > to see available commands"),
        )],
    }
}

/// Search handler for command queries starting with `>`.
pub(crate) fn search_actions(app: &AppHandle, query: &str) -> Vec<PaletteHit> {
    let scenes = if let Some(state) = app.try_state::<SceneState>() {
        let guard = state.0.lock().unwrap_or_else(|e| e.into_inner());
        guard.list()
    } else {
        Vec::new()
    };
    parse_command_query(query, &scenes)
}

/// Execute a whitelisted command action.
pub(crate) async fn run_action(app: &AppHandle, hit: PaletteHit) -> Result<PaletteRun, String> {
    if hit.kind != "command" {
        return Err(format!("cannot run hit of kind '{}'", hit.kind));
    }
    let action = hit
        .command
        .as_ref()
        .ok_or_else(|| "this command row is not runnable".to_string())?;

    match action.kind.as_str() {
        "tidy" => {
            if action.payload.is_some() {
                return Err("tidy takes no arguments".to_string());
            }
            app.emit("floaty-tidy-requested", ())
                .map_err(|e| format!("failed to request tidy: {e}"))?;
            Ok(PaletteRun {
                note: "tidied desktop".to_string(),
            })
        }
        "undo" => {
            if action.payload.is_some() {
                return Err("undo takes no arguments".to_string());
            }
            let report = undo_commands::floaty_undo(app.clone()).await?;
            Ok(PaletteRun {
                note: format!("undid {}", report.label),
            })
        }
        "redo" => {
            if action.payload.is_some() {
                return Err("redo takes no arguments".to_string());
            }
            let report = undo_commands::floaty_redo(app.clone()).await?;
            Ok(PaletteRun {
                note: format!("redid {}", report.label),
            })
        }
        "note" => {
            let text = match &action.payload {
                Some(t) if !t.trim().is_empty() => t,
                _ => return Err("note text cannot be blank".to_string()),
            };
            let mut data = plugins::default_data("note");
            if let Some(obj) = data.as_object_mut() {
                obj.insert("text".to_string(), serde_json::Value::String(text.clone()));
            }
            let rec = desktop_windows::create_record_with(app, "note", data, None)?;
            Ok(PaletteRun {
                note: format!("created note {}", rec.id),
            })
        }
        "scene_save" => {
            let name = match &action.payload {
                Some(n) if !n.trim().is_empty() => n.trim(),
                _ => return Err("scene name cannot be blank".to_string()),
            };
            let summary = scenes::floaty_scene_save(name.to_string(), app.clone())?;
            let noun = if summary.count == 1 { "floatie" } else { "floaties" };
            Ok(PaletteRun {
                note: format!("saved scene '{}' ({} {noun})", summary.name, summary.count),
            })
        }
        "scene_apply" => {
            let id = match &action.payload {
                Some(id) if !id.trim().is_empty() => id.trim(),
                _ => return Err("scene id cannot be blank".to_string()),
            };
            let report = scenes::floaty_scene_apply(id.to_string(), app.clone())?;
            Ok(PaletteRun {
                note: format!(
                    "applied scene '{}' ({} applied, {} missing)",
                    report.name, report.applied, report.missing
                ),
            })
        }
        "focus_start" => {
            let minutes = match &action.payload {
                Some(p) => p
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "focus length must be a whole number of minutes".to_string())?,
                None => focus::PALETTE_FOCUS_MINS,
            };
            if !(1..=180).contains(&minutes) {
                return Err("focus length must be a whole number of minutes from 1 to 180".to_string());
            }
            let view = focus::start_session(app, minutes * 60, focus::PALETTE_BREAK_SECS)?;
            Ok(PaletteRun {
                note: format!(
                    "focus started: {} minutes, with a {} minute break",
                    view.focus_secs / 60,
                    view.break_secs / 60
                ),
            })
        }
        "focus_pause" => {
            if action.payload.is_some() {
                return Err("focus pause takes no arguments".to_string());
            }
            let view = focus::pause_or_resume(app)?;
            let left = format!(
                "{}:{:02}",
                view.remaining_secs / 60,
                view.remaining_secs % 60
            );
            Ok(PaletteRun {
                note: if view.running {
                    format!("focus resumed with {left} left")
                } else {
                    format!("focus paused with {left} left")
                },
            })
        }
        "focus_stop" => {
            if action.payload.is_some() {
                return Err("focus stop takes no arguments".to_string());
            }
            if !focus::is_active(app) {
                return Err("no focus session is running".to_string());
            }
            let _ = focus::stop_session(app);
            Ok(PaletteRun {
                note: "focus session ended".to_string(),
            })
        }
        other => Err(format!("unknown action kind '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_scenes() -> Vec<SceneSummary> {
        vec![
            SceneSummary {
                id: "scene-1".to_string(),
                name: "Work".to_string(),
                count: 4,
                updated_at: 1000,
            },
            SceneSummary {
                id: "scene-2".to_string(),
                name: "Gaming".to_string(),
                count: 2,
                updated_at: 2000,
            },
        ]
    }

    #[test]
    fn non_command_queries_return_empty() {
        let scenes = sample_scenes();
        assert!(parse_command_query("arc", &scenes).is_empty());
        assert!(parse_command_query("  arc  ", &scenes).is_empty());
        assert!(parse_command_query("", &scenes).is_empty());
        assert!(parse_command_query("   ", &scenes).is_empty());
        assert!(parse_command_query("note", &scenes).is_empty());
    }

    #[test]
    fn bare_gt_lists_available_commands() {
        let scenes = sample_scenes();
        let hits = parse_command_query(">", &scenes);
        assert_eq!(hits.len(), 10);
        let titles: Vec<&str> = hits.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "> tidy",
                "> undo",
                "> redo",
                "> note <text>",
                "> scene save <name>",
                "> scene <name>",
                "> focus",
                "> focus <minutes>",
                "> focus pause",
                "> focus stop"
            ]
        );

        // Surrounding whitespace for bare `>`
        let ws_hits = parse_command_query("   >   ", &scenes);
        assert_eq!(ws_hits.len(), 10);
        assert_eq!(ws_hits[0].title, "> tidy");
        assert_eq!(
            ws_hits[0].command,
            Some(PaletteAction::new("tidy", None))
        );
    }

    #[test]
    fn tidy_grammar_and_extra_arguments() {
        let scenes = sample_scenes();
        let hits = parse_command_query("> tidy", &scenes);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "> tidy");
        assert_eq!(
            hits[0].command,
            Some(PaletteAction::new("tidy", None))
        );

        // Surrounding whitespace
        let ws = parse_command_query("  >   tidy   ", &scenes);
        assert_eq!(ws.len(), 1);
        assert_eq!(ws[0].title, "> tidy");
        assert_eq!(ws[0].command, Some(PaletteAction::new("tidy", None)));

        // Extra argument is rejected as error/usage
        let extra = parse_command_query("> tidy now", &scenes);
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].title, "> tidy");
        assert!(extra[0].subtitle.contains("unexpected argument"));
        assert_eq!(extra[0].command, None);
    }

    #[test]
    fn undo_and_redo_grammar_and_extra_arguments() {
        let scenes = sample_scenes();

        // Undo
        let undo = parse_command_query(" > undo ", &scenes);
        assert_eq!(undo.len(), 1);
        assert_eq!(undo[0].title, "> undo");
        assert_eq!(undo[0].command, Some(PaletteAction::new("undo", None)));

        let undo_bad = parse_command_query("> undo all", &scenes);
        assert_eq!(undo_bad[0].command, None);
        assert!(undo_bad[0].subtitle.contains("unexpected argument"));

        // Redo
        let redo = parse_command_query(" > redo ", &scenes);
        assert_eq!(redo.len(), 1);
        assert_eq!(redo[0].title, "> redo");
        assert_eq!(redo[0].command, Some(PaletteAction::new("redo", None)));

        let redo_bad = parse_command_query("> redo 1", &scenes);
        assert_eq!(redo_bad[0].command, None);
        assert!(redo_bad[0].subtitle.contains("unexpected argument"));
    }

    #[test]
    fn note_grammar_exact_text_and_blank_rejection() {
        let scenes = sample_scenes();

        // Blank note rejection
        let blank1 = parse_command_query("> note", &scenes);
        assert_eq!(blank1.len(), 1);
        assert_eq!(blank1[0].command, None);
        assert!(blank1[0].subtitle.contains("cannot be blank"));

        let blank2 = parse_command_query("  >   note    ", &scenes);
        assert_eq!(blank2.len(), 1);
        assert_eq!(blank2[0].command, None);
        assert!(blank2[0].subtitle.contains("cannot be blank"));

        // Normal note
        let normal = parse_command_query("> note test", &scenes);
        assert_eq!(normal.len(), 1);
        assert_eq!(normal[0].title, "> note test");
        assert_eq!(
            normal[0].command,
            Some(PaletteAction::new("note", Some("test".into())))
        );

        // Exact text preserving interior spaces and leading indent
        let exact = parse_command_query("> note   two leading spaces and   three internal", &scenes);
        assert_eq!(exact.len(), 1);
        assert_eq!(
            exact[0].command,
            Some(PaletteAction::new(
                "note",
                Some("  two leading spaces and   three internal".into())
            ))
        );

        // Surrounding whitespace around query
        let ws = parse_command_query("   > note hello world   ", &scenes);
        assert_eq!(
            ws[0].command,
            Some(PaletteAction::new("note", Some("hello world".into())))
        );
    }

    #[test]
    fn scene_save_grammar_and_validation() {
        let scenes = sample_scenes();

        // Blank name rejection
        let blank1 = parse_command_query("> scene save", &scenes);
        assert_eq!(blank1[0].command, None);
        assert!(blank1[0].subtitle.contains("cannot be blank"));

        let blank2 = parse_command_query(" > scene save    ", &scenes);
        assert_eq!(blank2[0].command, None);
        assert!(blank2[0].subtitle.contains("cannot be blank"));

        // Valid new scene save
        let ok = parse_command_query("  > scene save Focus Now  ", &scenes);
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].title, "> scene save Focus Now");
        assert_eq!(
            ok[0].command,
            Some(PaletteAction::new("scene_save", Some("Focus Now".into())))
        );

        // Duplicate scene rejection (case-insensitive)
        let dup = parse_command_query("> scene save work", &scenes);
        assert_eq!(dup.len(), 1);
        assert_eq!(dup[0].command, None);
        assert!(dup[0].subtitle.contains("already exists"));

        // Exceedingly long name
        let long_name = "a".repeat(81);
        let too_long = parse_command_query(&format!("> scene save {long_name}"), &scenes);
        assert_eq!(too_long[0].command, None);
        assert!(too_long[0].subtitle.contains("between 1 and 80"));
    }

    #[test]
    fn scene_apply_resolution_and_case_insensitivity() {
        let scenes = sample_scenes();

        // Exact match case-insensitive
        let hit = parse_command_query("> scene work", &scenes);
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].title, "> scene Work");
        assert_eq!(
            hit[0].command,
            Some(PaletteAction::new("scene_apply", Some("scene-1".into())))
        );

        let hit_caps = parse_command_query("  > scene WORK  ", &scenes);
        assert_eq!(hit_caps[0].command, Some(PaletteAction::new("scene_apply", Some("scene-1".into()))));

        // Prefix match unique
        let hit_gam = parse_command_query("> scene gam", &scenes);
        assert_eq!(hit_gam[0].title, "> scene Gaming");
        assert_eq!(
            hit_gam[0].command,
            Some(PaletteAction::new("scene_apply", Some("scene-2".into())))
        );

        // Scene not found
        let not_found = parse_command_query("> scene nonexistent", &scenes);
        assert_eq!(not_found[0].command, None);
        assert!(not_found[0].subtitle.contains("not found"));
    }

    #[test]
    fn scene_resolution_ambiguous_and_duplicates() {
        let scenes = vec![
            SceneSummary {
                id: "scene-1".to_string(),
                name: "Work".to_string(),
                count: 1,
                updated_at: 100,
            },
            SceneSummary {
                id: "scene-2".to_string(),
                name: "Workspace".to_string(),
                count: 2,
                updated_at: 200,
            },
        ];

        // "w" matches both "Work" and "Workspace"
        let amb = parse_command_query("> scene w", &scenes);
        assert_eq!(amb[0].command, None);
        assert!(amb[0].subtitle.contains("ambiguous scene name 'w'"));
        assert!(amb[0].subtitle.contains("Work, Workspace"));

        // Exact match "Work" still succeeds even when "Workspace" exists
        let exact = parse_command_query("> scene Work", &scenes);
        assert_eq!(
            exact[0].command,
            Some(PaletteAction::new("scene_apply", Some("scene-1".into())))
        );

        // Two scenes with duplicate names
        let dup_scenes = vec![
            SceneSummary {
                id: "scene-1".to_string(),
                name: "Desk".to_string(),
                count: 1,
                updated_at: 100,
            },
            SceneSummary {
                id: "scene-2".to_string(),
                name: "desk".to_string(),
                count: 2,
                updated_at: 200,
            },
        ];
        let dup_res = resolve_scene_name("desk", &dup_scenes);
        assert!(matches!(dup_res, SceneResolution::Ambiguous(_)));
    }

    #[test]
    fn bare_scene_lists_scenes_or_empty_usage() {
        let scenes = sample_scenes();
        let listed = parse_command_query("> scene", &scenes);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].title, "> scene Work");
        assert_eq!(listed[1].title, "> scene Gaming");

        // No scenes
        let empty_scenes = parse_command_query("> scene", &[]);
        assert_eq!(empty_scenes.len(), 1);
        assert_eq!(empty_scenes[0].title, "> scene <name>");
        assert!(empty_scenes[0].subtitle.contains("no saved scenes"));
        assert_eq!(empty_scenes[0].command, None);
    }

    #[test]
    fn focus_grammar_and_duration_validation() {
        let scenes = sample_scenes();

        // Bare > focus starts the default session.
        let start = parse_command_query("  >   focus   ", &scenes);
        assert_eq!(start.len(), 1);
        assert_eq!(start[0].title, "> focus");
        assert_eq!(
            start[0].command,
            Some(PaletteAction::new("focus_start", None))
        );

        // An explicit length is carried as whole minutes.
        let ten = parse_command_query("> focus 10", &scenes);
        assert_eq!(ten[0].title, "> focus 10");
        assert_eq!(
            ten[0].command,
            Some(PaletteAction::new("focus_start", Some("10".into())))
        );

        // Out-of-range and malformed durations are usage rows, never a start.
        for bad in ["> focus 0", "> focus 181", "> focus 12.5", "> focus soon"] {
            let hit = parse_command_query(bad, &scenes);
            assert_eq!(hit.len(), 1, "{bad}");
            assert_eq!(hit[0].command, None, "{bad}");
            assert!(hit[0].subtitle.contains("1 to 180"), "{bad}");
        }

        // Pause and stop are case-insensitive.
        let pause = parse_command_query("> FOCUS PAUSE", &scenes);
        assert_eq!(
            pause[0].command,
            Some(PaletteAction::new("focus_pause", None))
        );
        let stop = parse_command_query("> focus Stop", &scenes);
        assert_eq!(
            stop[0].command,
            Some(PaletteAction::new("focus_stop", None))
        );
    }

    #[test]
    fn unknown_commands_return_error_row() {
        let scenes = sample_scenes();
        let bad1 = parse_command_query("> unknown_cmd", &scenes);
        assert_eq!(bad1.len(), 1);
        assert_eq!(bad1[0].command, None);
        assert!(bad1[0].subtitle.contains("unknown command 'unknown_cmd'"));

        let bad2 = parse_command_query("  >   frobnicate   ", &scenes);
        assert_eq!(bad2.len(), 1);
        assert_eq!(bad2[0].command, None);
        assert!(bad2[0].subtitle.contains("unknown command 'frobnicate'"));
    }
}
