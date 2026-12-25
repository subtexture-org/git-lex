//! Qwen Code harness adapter.
//!
//! Qwen Code natively reads `AGENTS.md` and project skills from
//! `.agents/skills/<name>/SKILL.md` (with `.qwen/skills/` shadowing
//! `.agents/skills/` on name collision). To avoid drift between two copies,
//! this adapter syncs skills solely into `.agents/skills/` via the shared
//! `gemini::sync_skills` pass and never writes `.qwen/skills/`.
//!
//! Project settings live in committed `.qwen/settings.json`. This adapter
//! reconciles only the git-identity `env` keys and git-lex-managed hook
//! registrations from kit `harness/.qwen/hooks/` directories, leaving every
//! other key untouched. Qwen Code does not load a `.qwen/settings.local.json`
//! file, so no local-settings conflict check is required.

use std::fs;
use std::path::Path;

use git_lex::kit::read_repo_yml_fields;
use git_lex::{Failure, Outcome};

/// Valid Qwen Code hook event names.
const QWEN_HOOK_EVENTS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "SessionStart",
    "SessionEnd",
    "SessionDelete",
    "MessageDisplay",
    "Stop",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "PostCompact",
    "Notification",
    "PermissionRequest",
    "PermissionDenied",
    "TodoCreated",
    "TodoCompleted",
    "InstructionsLoaded",
    "FileChanged",
];

/// Sync soul skills into `.agents/skills/` so Qwen-only souls receive skills
/// without creating a shadowing copy under `.qwen/skills/`.
pub fn sync_all(root: &Path) {
    super::gemini::sync_skills(root);
}

/// Set up Qwen Code substrate: copy kit hook scripts from
/// `.lex/kit/*/*/harness/.qwen/hooks/` into `.qwen/hooks/` and reconcile
/// `.qwen/settings.json` (git identity `env` + managed hook registrations).
pub(crate) fn setup_substrate_qwen(root: &Path, agent_name: &str) -> Outcome {
    let qwen_dir = root.join(".qwen");
    let settings_path = qwen_dir.join("settings.json");
    if let Err(e) = fs::create_dir_all(&qwen_dir) {
        return Err(Failure::new(format!(
            "ERROR: could not create .qwen/ under {}: {e} — substrate setup cannot proceed.",
            root.display()
        )));
    }

    let mut settings: serde_json::Value = if settings_path.exists() {
        let content = fs::read_to_string(&settings_path).unwrap_or_default();
        match serde_json::from_str(&content) {
            Ok(v) => v,
            Err(e) => {
                return Err(Failure::new(format!(
                    "ERROR: {} exists but is not valid JSON ({e}).\n\
                     Refusing to overwrite it — that would wipe your hand-authored \
                     settings. Fix the JSON (or move the file aside), then re-run \
                     `git lex kit-update`.",
                    settings_path.display()
                )));
            }
        }
    } else {
        serde_json::json!({})
    };

    let wrong_shape = |msg: String| -> Failure {
        Failure::new(format!(
            "ERROR: in {}, {msg}.\n\
             Refusing to replace it — that would wipe a value you wrote. Give it \
             the shape above (or remove it), then re-run `git lex kit-update`.",
            settings_path.display()
        ))
    };
    if !settings.is_object() {
        return Err(wrong_shape(format!(
            "the file as a whole is {} (expected an object, like {{}})",
            json_kind(&settings)
        )));
    }

    settings["_comment"] = serde_json::json!(
        "MANAGED BY git-lex — do not hand-edit the git identity env keys or \
         git-lex-managed hook registrations. They are reconciled from your \
         installed kits on every `git lex kit-update`. Other keys in this file \
         are left untouched."
    );

    let repo_yml = read_repo_yml_fields(&git_lex::layout::repo_yml(root));
    let email = repo_yml
        .get("agent_email")
        .cloned()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{}@lex.local", agent_name.to_lowercase()));
    let env = match settings_block(&mut settings, "env", r#"an object, like {"NAME": "value"}"#) {
        Ok(env) => env,
        Err(msg) => return Err(wrong_shape(msg)),
    };
    env.insert("GIT_AUTHOR_NAME".to_string(), serde_json::json!(agent_name));
    env.insert("GIT_AUTHOR_EMAIL".to_string(), serde_json::json!(email));
    env.insert("GIT_COMMITTER_NAME".to_string(), serde_json::json!(agent_name));
    env.insert("GIT_COMMITTER_EMAIL".to_string(), serde_json::json!(email));

    let hooks_dir = qwen_dir.join("hooks");
    copy_kit_qwen_hooks(root, &hooks_dir);
    reap_orphan_hook_registrations(&mut settings, &hooks_dir);

    if let Ok(entries) = fs::read_dir(&hooks_dir) {
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        for name in names {
            let event = match hook_event_for(&name) {
                Ok(Some(event)) => event,
                Ok(None) => continue,
                Err(msg) => return Err(Failure::new(format!("error: {msg}"))),
            };
            let cmd = format!(r#"bash "$QWEN_PROJECT_DIR/.qwen/hooks/{name}""#);
            if let Err(msg) = register_hook_in_settings(&mut settings, event, &cmd) {
                return Err(wrong_shape(msg));
            }
        }
    }

    let json_str = serde_json::to_string_pretty(&settings).unwrap();
    match fs::write(&settings_path, json_str + "\n") {
        Ok(()) => {
            println!("Qwen Code: identity and hooks written to .qwen/settings.json");
            Ok(())
        }
        Err(e) => Err(Failure::new(format!(
            "ERROR: could not write {}: {e}\n\
             Identity env and hook registrations did NOT land. Fix the \
             underlying problem (permissions/disk), then re-run `git lex kit-update`.",
            settings_path.display()
        ))),
    }
}

/// Copy any kit-shipped hook scripts from `.lex/kit/*/*/harness/.qwen/hooks/`
/// into `.qwen/hooks/`. Kits opt in by shipping that directory.
fn copy_kit_qwen_hooks(root: &Path, dst_hooks: &Path) {
    let lex_kit = git_lex::layout::kits_dir(root);
    let Ok(orgs) = fs::read_dir(&lex_kit) else {
        return;
    };
    for org_entry in orgs.flatten() {
        let Ok(kits) = fs::read_dir(org_entry.path()) else {
            continue;
        };
        for kit_entry in kits.flatten() {
            let src_hooks = kit_entry.path().join("harness").join(".qwen").join("hooks");
            if !src_hooks.is_dir() {
                continue;
            }
            let _ = fs::create_dir_all(dst_hooks);
            if let Ok(files) = fs::read_dir(&src_hooks) {
                for hf in files.flatten() {
                    if hf.path().is_file() {
                        let dst = dst_hooks.join(hf.file_name());
                        let _ = fs::copy(hf.path(), dst);
                    }
                }
            }
        }
    }
}

/// Map a hook script filename `<Event>-<kit>-<purpose>.sh` to its Qwen Code
/// hook event. Non-`.sh` files and dotfiles return `Ok(None)`. A `.sh` file
/// whose leading segment is not a valid Qwen Code event is a hard error.
fn hook_event_for(filename: &str) -> Result<Option<&'static str>, String> {
    if filename.starts_with('.') || !filename.ends_with(".sh") {
        return Ok(None);
    }
    let Some((first, _)) = filename.split_once('-') else {
        return Err(format!(
            "hook file '.qwen/hooks/{filename}' must be named '<Event>-<kit>-<purpose>.sh'"
        ));
    };
    if let Some(&event) = QWEN_HOOK_EVENTS.iter().find(|&&e| e == first) {
        return Ok(Some(event));
    }
    Err(format!(
        "hook file '.qwen/hooks/{filename}' has unknown Qwen Code event '{first}' (valid events: {})",
        QWEN_HOOK_EVENTS.join(", ")
    ))
}

fn managed_hook_basename(command: &str) -> Option<&str> {
    const PREFIX: &str = r#"bash "$QWEN_PROJECT_DIR/.qwen/hooks/"#;
    const SUFFIX: &str = r#"""#;
    let inner = command.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    if inner.is_empty() || inner.contains('/') || !inner.ends_with(".sh") {
        return None;
    }
    Some(inner)
}

/// Prune git-lex-managed hook registrations whose `.qwen/hooks/<name>.sh`
/// target no longer exists. Hand-authored entries are never touched.
fn reap_orphan_hook_registrations(settings: &mut serde_json::Value, hooks_dir: &Path) {
    let Some(hooks_obj) = settings.get_mut("hooks").and_then(|h| h.as_object_mut()) else {
        return;
    };
    let mut empty_events: Vec<String> = Vec::new();
    for (event, entries) in hooks_obj.iter_mut() {
        let Some(arr) = entries.as_array_mut() else {
            continue;
        };
        arr.retain(|entry| {
            let commands = entry
                .get("hooks")
                .and_then(|h| h.as_array())
                .map(|hooks| {
                    hooks
                        .iter()
                        .filter_map(|h| h.get("command").and_then(|c| c.as_str()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if commands.is_empty() {
                return true;
            }
            let all_managed_and_missing = commands.iter().all(|cmd| match managed_hook_basename(cmd) {
                Some(name) => !hooks_dir.join(name).exists(),
                None => false,
            });
            !all_managed_and_missing
        });
        if arr.is_empty() {
            empty_events.push(event.clone());
        }
    }
    for event in empty_events {
        hooks_obj.remove(&event);
    }
}

fn register_hook_in_settings(
    settings: &mut serde_json::Value,
    event: &str,
    command: &str,
) -> Result<(), String> {
    let hooks_obj = settings_block(settings, "hooks", r#"an object, like {"SessionStart": [...]}"#)?;
    let event_val = hooks_obj
        .entry(event.to_string())
        .or_insert_with(|| serde_json::json!([]));
    let Some(arr) = event_val.as_array_mut() else {
        return Err(format!(
            "hooks.{event} is {} (expected an array of hook blocks)",
            json_kind(event_val)
        ));
    };
    let already_present = arr.iter().any(|entry| {
        entry
            .get("hooks")
            .and_then(|h| h.as_array())
            .is_some_and(|hooks| {
                hooks
                    .iter()
                    .any(|h| h.get("command").and_then(|c| c.as_str()) == Some(command))
            })
    });
    if !already_present {
        arr.push(serde_json::json!({
            "hooks": [{
                "type": "command",
                "command": command
            }]
        }));
    }
    Ok(())
}

fn settings_block<'a>(
    settings: &'a mut serde_json::Value,
    key: &str,
    expected: &str,
) -> Result<&'a mut serde_json::Map<String, serde_json::Value>, String> {
    let obj = settings.as_object_mut().expect("settings checked as object");
    let entry = obj
        .entry(key.to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !entry.is_object() {
        return Err(format!("{key} is {} (expected {expected})", json_kind(entry)));
    }
    Ok(entry.as_object_mut().unwrap())
}

fn json_kind(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "a boolean",
        serde_json::Value::Number(_) => "a number",
        serde_json::Value::String(_) => "a string",
        serde_json::Value::Array(_) => "an array",
        serde_json::Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn scratch_repo() -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("git-lex-qwen-test-{pid}-{secs}-{n}"));
        fs::create_dir_all(dir.join(".lex")).unwrap();
        dir
    }

    #[test]
    fn sync_all_writes_agents_skills_and_never_qwen_skills() {
        let root = scratch_repo();
        let skill_dir = root.join("Soul").join("Skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("example-skill.md"),
            "---\nsoul.Skill.description: \"Example skill\"\n---\n\n# Example\n",
        )
        .unwrap();

        sync_all(&root);

        assert!(root.join(".agents/skills/example-skill/SKILL.md").is_file());
        assert!(!root.join(".qwen/skills").exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn setup_writes_identity_and_preserves_other_keys() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".qwen")).unwrap();
        fs::write(
            root.join(".lex/repo.yml"),
            "name: demo\nagent_name: demo\nagent_email: demo@example.org\n",
        )
        .unwrap();
        fs::write(
            root.join(".qwen/settings.json"),
            r#"{"model":{"name":"qwen-example"},"env":{"CUSTOM_FLAG":"1"}}"#,
        )
        .unwrap();

        setup_substrate_qwen(&root, "demo").expect("setup should succeed");

        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(root.join(".qwen/settings.json")).unwrap())
                .unwrap();
        assert_eq!(v["model"]["name"], "qwen-example");
        assert_eq!(v["env"]["CUSTOM_FLAG"], "1");
        assert_eq!(v["env"]["GIT_AUTHOR_NAME"], "demo");
        assert_eq!(v["env"]["GIT_AUTHOR_EMAIL"], "demo@example.org");
        assert_eq!(v["env"]["GIT_COMMITTER_NAME"], "demo");
        assert_eq!(v["env"]["GIT_COMMITTER_EMAIL"], "demo@example.org");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn setup_refuses_malformed_settings_json() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".qwen")).unwrap();
        let broken = "{ not valid json";
        fs::write(root.join(".qwen/settings.json"), broken).unwrap();

        let err = setup_substrate_qwen(&root, "demo").expect_err("must refuse malformed JSON");
        assert!(err.to_string().contains("not valid JSON"));
        assert_eq!(
            fs::read_to_string(root.join(".qwen/settings.json")).unwrap(),
            broken
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn setup_copies_registers_and_reaps_hooks_preserving_hand_authored() {
        let root = scratch_repo();
        let kit_hooks = root.join(".lex/kit/org/kit-a/harness/.qwen/hooks");
        fs::create_dir_all(&kit_hooks).unwrap();
        fs::write(kit_hooks.join("SessionStart-demo-init.sh"), "#!/bin/sh\n").unwrap();

        fs::create_dir_all(root.join(".qwen")).unwrap();
        fs::write(
            root.join(".qwen/settings.json"),
            serde_json::json!({
                "hooks": {
                    "Stop": [
                        {"hooks": [{"type": "command", "command": r#"bash "$QWEN_PROJECT_DIR/.qwen/hooks/Stop-old-gone.sh""#}]},
                        {"hooks": [{"type": "command", "command": "echo user-hook"}]}
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();

        setup_substrate_qwen(&root, "demo").expect("setup should succeed");

        assert!(root.join(".qwen/hooks/SessionStart-demo-init.sh").is_file());
        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(root.join(".qwen/settings.json")).unwrap())
                .unwrap();
        let stop_entries = v["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop_entries.len(), 1, "orphan managed hook reaped, user hook kept");
        assert_eq!(stop_entries[0]["hooks"][0]["command"], "echo user-hook");

        let start_entries = v["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(start_entries.len(), 1);
        assert_eq!(
            start_entries[0]["hooks"][0]["command"],
            r#"bash "$QWEN_PROJECT_DIR/.qwen/hooks/SessionStart-demo-init.sh""#
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn unknown_qwen_hook_event_is_hard_error() {
        let root = scratch_repo();
        let hooks = root.join(".qwen/hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::write(hooks.join("NotARealEvent-demo-bad.sh"), "#!/bin/sh\n").unwrap();

        let err = setup_substrate_qwen(&root, "demo").expect_err("unknown event must fail");
        assert!(err.to_string().contains("NotARealEvent"));
        fs::remove_dir_all(&root).ok();
    }
}
