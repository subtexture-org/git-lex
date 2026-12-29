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

use git_lex::{Failure, Outcome};

use super::common::{self, HookStyle, Identity};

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

/// How Qwen Code runs hook scripts. Qwen replaces `$QWEN_PROJECT_DIR` with a
/// shell-quoted path before bash sees the command, so the variable is left
/// unquoted here: quoting it again would break a path with a space.
const QWEN_HOOKS: HookStyle = HookStyle {
    harness: "Qwen Code",
    dir: ".qwen/hooks",
    events: QWEN_HOOK_EVENTS,
    prefix: "bash $QWEN_PROJECT_DIR/.qwen/hooks/",
    suffix: "",
};

/// Set up Qwen Code substrate: reconcile `.qwen/settings.json` (git identity
/// `env` + registrations for the hook scripts kits installed in
/// `.qwen/hooks/`), leaving every other key untouched.
pub(crate) fn setup_substrate_qwen(root: &Path, agent_name: &str) -> Outcome {
    let qwen_dir = root.join(".qwen");
    let settings_path = qwen_dir.join("settings.json");
    if let Err(e) = fs::create_dir_all(&qwen_dir) {
        return Err(Failure::new(format!(
            "ERROR: could not create .qwen/ under {}: {e} — substrate setup cannot proceed.",
            root.display()
        )));
    }
    let mut settings = common::load_json_settings(&settings_path)?;

    settings["_comment"] = serde_json::json!(
        "MANAGED BY git-lex — do not hand-edit the git identity env keys or \
         git-lex-managed hook registrations. They are reconciled from your \
         installed kits on every `git lex kit-update`. Other keys in this file \
         are left untouched."
    );

    let id = Identity::for_soul(root, agent_name);
    if let Err(msg) = common::set_identity_env(&mut settings, &id) {
        return Err(common::wrong_shape(&settings_path, msg));
    }
    if let Err(e) = common::reconcile_json_hooks(&mut settings, root, &QWEN_HOOKS, |_| None) {
        return Err(e.into_failure(&settings_path));
    }
    common::write_json_settings(&settings_path, &settings, "Qwen Code")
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
    fn setup_registers_exact_command_and_reaps_hooks_preserving_hand_authored() {
        let root = scratch_repo();
        let hooks_dir = root.join(".qwen/hooks");
        fs::create_dir_all(&hooks_dir).unwrap();
        fs::write(hooks_dir.join("SessionStart-demo-init.sh"), "#!/bin/sh\n").unwrap();

        fs::write(
            root.join(".qwen/settings.json"),
            serde_json::json!({
                "hooks": {
                    "Stop": [
                        {"hooks": [{"type": "command", "command": "bash $QWEN_PROJECT_DIR/.qwen/hooks/Stop-old-gone.sh"}]},
                        {"hooks": [{"type": "command", "command": "echo user-hook"}]}
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();

        setup_substrate_qwen(&root, "demo").expect("setup should succeed");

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
            "bash $QWEN_PROJECT_DIR/.qwen/hooks/SessionStart-demo-init.sh"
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
