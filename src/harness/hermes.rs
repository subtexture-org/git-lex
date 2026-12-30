//! Hermes harness adapter.
//!
//! A soul runs Hermes with its home in the soul repo:
//! `HERMES_HOME=$PWD/.hermes hermes`. Hermes keeps everything in that one
//! folder, settings and working files alike, so the managed `.gitignore`
//! block ignores `.hermes/*` and lets back only what belongs to the soul:
//! `config.yaml`, `SOUL.md` and `hooks/`.
//!
//! What this adapter writes:
//! - `.hermes/SOUL.md`: a link to the soul's own `../SOUL.md`, so there is
//!   one identity file. Made before Hermes first starts, since Hermes seeds
//!   its own default when the file is missing.
//! - `.hermes/config.yaml`: git-lex's hook registrations and `curator.enabled:
//!   false` (Hermes's curator archives skills in its home skills folder,
//!   where git-lex writes the soul's skills). Every other key is the soul's.
//!   A new file also starts with `memory.memory_enabled: false`, which the
//!   soul may change.
//! - `.hermes/.env`: the four git identity variables. Hermes loads this file
//!   into its environment and its terminal tool passes them to commands. The
//!   file also holds the soul's API keys and is ignored; only the four lines
//!   git-lex owns change.
//! - `.hermes/skills/`: the soul's skills. Hermes loads its home skills
//!   folder with no trust step, which project folders need.
//!
//! Before a save it refuses an API key in the tracked `config.yaml`, a staged
//! `.env` or `auth.json`, and an instructions file Hermes would block.

use std::fs;
use std::path::Path;
use std::process::Command;

use git_lex::{Failure, Outcome};

use super::common::{HookStyle, Identity};

/// Hermes events a shell hook can be registered for (Hermes 0.21:
/// `VALID_HOOKS` less the plugin-only ones).
const HERMES_HOOK_EVENTS: &[&str] = &[
    "agent_loop_stopped",
    "api_request_error",
    "gateway_platform_event",
    "kanban_task_blocked",
    "kanban_task_claimed",
    "kanban_task_completed",
    "on_interim_message",
    "on_kanban_dispatch_tick",
    "on_kanban_task_updated",
    "on_kanban_worker_exited",
    "on_kanban_worker_spawned",
    "on_kanban_worker_stale_claim",
    "on_room_member_activity",
    "on_session_end",
    "on_session_finalize",
    "on_session_reset",
    "on_session_start",
    "on_skill_lifecycle",
    "on_stream_delta",
    "on_stream_end",
    "on_stream_start",
    "post_api_request",
    "post_approval_response",
    "post_llm_call",
    "post_tool_call",
    "pre_api_request",
    "pre_approval_request",
    "pre_command",
    "pre_gateway_dispatch",
    "pre_llm_call",
    "pre_tool_call",
    "pre_transcription",
    "pre_verify",
    "subagent_start",
    "subagent_stop",
    "transform_llm_output",
    "transform_terminal_output",
    "transform_tool_result",
];

/// Hermes has no project-dir variable for hook commands, so the command is
/// relative to the soul repo, where the soul starts Hermes. A relative
/// command is also the same on every machine, which keeps Hermes's
/// once-per-hook approval stable.
const HERMES_HOOKS: HookStyle = HookStyle {
    harness: "Hermes",
    dir: ".hermes/hooks",
    events: HERMES_HOOK_EVENTS,
    prefix: "bash .hermes/hooks/",
    suffix: "",
};

pub(crate) const HOME: &str = ".hermes";

/// Skills go into Hermes's own home skills folder.
pub fn sync_all(root: &Path) {
    super::gemini::sync_skills_into(root, ".hermes/skills", "Hermes");
}

/// Set up Hermes: the SOUL.md link, owned keys in `config.yaml`, and the git
/// identity in `.env`.
pub(crate) fn setup_substrate_hermes(root: &Path, agent_name: &str) -> Outcome {
    let home = root.join(HOME);
    fs::create_dir_all(&home).map_err(|e| {
        Failure::new(format!(
            "ERROR: could not create {HOME}/ under {}: {e} — Hermes setup cannot proceed.",
            root.display()
        ))
    })?;
    link_soul_md(root);
    link_shared_installs(root);
    reconcile_config(root)?;
    write_identity_env(root, &Identity::for_soul(root, agent_name))?;
    Ok(())
}

/// Make `.hermes/SOUL.md` a link to `../SOUL.md`. A file already there that
/// is not that link is left alone and reported: it may hold words someone
/// wrote.
fn link_soul_md(root: &Path) {
    let link = root.join(HOME).join("SOUL.md");
    let target = Path::new("../SOUL.md");
    match fs::read_link(&link) {
        Ok(t) if t == target => return,
        Ok(_) | Err(_) if link.symlink_metadata().is_ok() => {
            eprintln!(
                "warning: {HOME}/SOUL.md is not a link to ../SOUL.md, so Hermes reads an \
                 identity that is not the soul's. If it holds nothing you want, delete it \
                 and run `git lex sync`; git-lex will link it."
            );
            return;
        }
        _ => {}
    }
    #[cfg(unix)]
    if let Err(e) = std::os::unix::fs::symlink(target, &link) {
        eprintln!("warning: could not link {HOME}/SOUL.md to ../SOUL.md: {e}");
    }
}

/// What the soul's Hermes home borrows from the machine's `~/.hermes`.
/// Hermes 1.1 keeps its Python dependencies under `<home>/installs/` and
/// its managed Python and tools (node, ripgrep, ffmpeg) under
/// `<home>/tools/`. Profiles share the machine's; any other home either
/// refuses to start or builds its own copy, hundreds of MB per soul repo.
const SHARED_WITH_MACHINE: [&str; 2] = ["installs", "tools"];

/// Link `.hermes/installs` and `.hermes/tools` to the machine's copies. A
/// machine with no copy gets no link. A real folder already there is left
/// alone and reported, since it is a second copy the soul repo does not
/// need.
pub(crate) fn link_shared_installs(root: &Path) {
    let Some(home) = std::env::var_os("HOME") else { return };
    let machine = Path::new(&home).join(".hermes");
    for name in SHARED_WITH_MACHINE {
        if let Some(warning) = link_from_machine(root, name, &machine.join(name)) {
            eprintln!("warning: {warning}");
        }
    }
}

/// Make `<soul>/.hermes/<name>` a link to `machine`, or say why not.
fn link_from_machine(root: &Path, name: &str, machine: &Path) -> Option<String> {
    let link = root.join(HOME).join(name);
    if !machine.is_dir() {
        return None;
    }
    match link.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() => return None,
        Ok(_) => {
            return Some(format!(
                "{HOME}/{name} is a folder of its own, a second copy of what Hermes keeps in {}. \
                 Delete {HOME}/{name} and run `git lex kit-update` to link the machine's copy.",
                machine.display()
            ));
        }
        Err(_) => {}
    }
    #[cfg(unix)]
    if let Err(e) = std::os::unix::fs::symlink(machine, &link) {
        return Some(format!("could not link {HOME}/{name} to {}: {e}", machine.display()));
    }
    None
}

/// Bring git-lex's keys in `config.yaml` up to date. The file is rewritten
/// only when one of them changed, since rewriting drops its comments.
fn reconcile_config(root: &Path) -> Outcome {
    let path = root.join(HOME).join("config.yaml");
    let existed = path.exists();
    let original: serde_yaml::Value = if existed {
        let text = fs::read_to_string(&path).unwrap_or_default();
        match serde_yaml::from_str(&text) {
            Ok(serde_yaml::Value::Null) => serde_yaml::Value::Mapping(Default::default()),
            Ok(v) => v,
            Err(e) => {
                return Err(Failure::new(format!(
                    "ERROR: {} exists but is not valid YAML ({e}).\n\
                     Refusing to overwrite it — that would wipe your settings. Fix the \
                     YAML (or move the file aside), then re-run `git lex sync`.",
                    path.display()
                )))
            }
        }
    } else {
        serde_yaml::Value::Mapping(Default::default())
    };
    let mut config = original.clone();
    let shape = |msg: String| -> Failure {
        Failure::new(format!(
            "ERROR: in {}, {msg}.\n\
             Refusing to replace it — that would wipe a value you wrote. Fix it, \
             then re-run `git lex sync`.",
            path.display()
        ))
    };
    let top = config
        .as_mapping_mut()
        .ok_or_else(|| shape("the file as a whole is not a mapping".to_string()))?;

    set_nested_bool(top, "curator", "enabled", false).map_err(shape)?;
    if !existed {
        set_nested_bool(top, "memory", "memory_enabled", false).map_err(shape)?;
    }

    let scripts = HERMES_HOOKS
        .scripts(root)
        .map_err(|msg| Failure::new(format!("error: {msg}")))?;
    reconcile_yaml_hooks(top, root, &scripts).map_err(shape)?;
    if top.get("hooks").and_then(|h| h.as_mapping()).is_some_and(|m| m.is_empty()) {
        top.remove("hooks");
    }

    if existed && config == original {
        return Ok(());
    }
    let text = serde_yaml::to_string(&config).unwrap_or_default();
    fs::write(&path, text).map_err(|e| {
        Failure::new(format!(
            "ERROR: could not write {}: {e}\nHermes hooks and settings did NOT land.",
            path.display()
        ))
    })?;
    println!("Hermes: hooks and settings written to {HOME}/config.yaml");
    Ok(())
}

fn key(s: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(s.to_string())
}

/// Set `outer.inner` to a boolean, creating `outer` when absent.
fn set_nested_bool(top: &mut serde_yaml::Mapping, outer: &str, inner: &str, value: bool) -> Result<(), String> {
    let block = top
        .entry(key(outer))
        .or_insert_with(|| serde_yaml::Value::Mapping(Default::default()));
    if block.is_null() {
        *block = serde_yaml::Value::Mapping(Default::default());
    }
    let map = block
        .as_mapping_mut()
        .ok_or_else(|| format!("`{outer}` is not a mapping"))?;
    map.insert(key(inner), serde_yaml::Value::Bool(value));
    Ok(())
}

/// Remove git-lex's hook entries whose script is gone, then add one entry
/// per script. Hermes's shape: `hooks: {event: [{command: ...}]}`. Entries
/// someone else wrote are left as they are.
fn reconcile_yaml_hooks(
    top: &mut serde_yaml::Mapping,
    root: &Path,
    scripts: &[(String, &'static str)],
) -> Result<(), String> {
    let hooks_dir = root.join(HERMES_HOOKS.dir);
    let hooks = top
        .entry(key("hooks"))
        .or_insert_with(|| serde_yaml::Value::Mapping(Default::default()));
    if hooks.is_null() {
        *hooks = serde_yaml::Value::Mapping(Default::default());
    }
    let hooks = hooks
        .as_mapping_mut()
        .ok_or_else(|| "`hooks` is not a mapping".to_string())?;

    let mut empty = Vec::new();
    for (event, entries) in hooks.iter_mut() {
        let Some(list) = entries.as_sequence_mut() else { continue };
        list.retain(|entry| {
            match entry.get("command").and_then(|c| c.as_str()).and_then(|c| HERMES_HOOKS.managed_name(c)) {
                Some(name) => hooks_dir.join(name).exists(),
                None => true,
            }
        });
        if list.is_empty() {
            empty.push(event.clone());
        }
    }
    for event in empty {
        hooks.remove(&event);
    }

    for (name, event) in scripts {
        let command = HERMES_HOOKS.command(name);
        let list = hooks
            .entry(key(event))
            .or_insert_with(|| serde_yaml::Value::Sequence(Vec::new()));
        if list.is_null() {
            *list = serde_yaml::Value::Sequence(Vec::new());
        }
        let list = list
            .as_sequence_mut()
            .ok_or_else(|| format!("`hooks.{event}` is not a list"))?;
        let present = list
            .iter()
            .any(|e| e.get("command").and_then(|c| c.as_str()) == Some(command.as_str()));
        if !present {
            let mut entry = serde_yaml::Mapping::new();
            entry.insert(key("command"), key(&command));
            list.push(serde_yaml::Value::Mapping(entry));
        }
    }
    Ok(())
}

/// Write the four git variables into `.hermes/.env`, keeping every other
/// line (the soul's keys) as it is. A new file is readable by its owner
/// only.
fn write_identity_env(root: &Path, id: &Identity) -> Outcome {
    let path = root.join(HOME).join(".env");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let ours: Vec<&str> = id.env().iter().map(|(k, _)| *k).collect();
    let mut lines: Vec<String> = existing
        .lines()
        .filter(|l| {
            let name = l.trim_start().trim_start_matches("export ").split('=').next().unwrap_or("").trim();
            !ours.contains(&name)
        })
        .map(str::to_string)
        .collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    for (k, v) in id.env() {
        lines.push(format!("{k}={}", dotenv_quote(v)));
    }
    let text = lines.join("\n") + "\n";
    if text == existing {
        return Ok(());
    }
    let is_new = !path.exists();
    fs::write(&path, &text).map_err(|e| {
        Failure::new(format!(
            "ERROR: could not write {}: {e}\nThe git identity for Hermes did NOT land.",
            path.display()
        ))
    })?;
    #[cfg(unix)]
    if is_new {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    let _ = is_new;
    println!("Hermes: git identity written to {HOME}/.env");
    Ok(())
}

/// Quote a dotenv value when it holds anything beyond plain characters.
fn dotenv_quote(v: &str) -> String {
    if v.chars().all(|c| c.is_ascii_alphanumeric() || "@._-+".contains(c)) {
        v.to_string()
    } else {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// What must stop a save. `staged` is the list of paths about to be
/// committed.
pub(crate) fn check_before_save(root: &Path, staged: &[String]) -> Outcome {
    for secret in [".hermes/.env", ".hermes/auth.json"] {
        if staged.iter().any(|p| p == secret) {
            return Err(Failure::new(format!(
                "refusing to save: {secret} is staged. It holds API keys and must stay on \
                 this machine. Run `git rm --cached {secret}`, check that the git-lex block \
                 in .gitignore still ignores .hermes/*, then save again."
            )));
        }
    }
    let config = root.join(HOME).join("config.yaml");
    if let Ok(text) = fs::read_to_string(&config)
        && let Ok(v) = serde_yaml::from_str::<serde_yaml::Value>(&text)
        && let Some(path) = find_api_key(&v, String::new())
    {
        return Err(Failure::new(format!(
            "refusing to save: {HOME}/config.yaml has a key at `{path}`. This file is \
             committed; keys belong in {HOME}/.env, which is not. Move the key there \
             (and empty the value in config.yaml), then save again."
        )));
    }
    block_check(root)
}

/// The first non-empty `api_key` value in the file, by its dotted path.
fn find_api_key(v: &serde_yaml::Value, at: String) -> Option<String> {
    match v {
        serde_yaml::Value::Mapping(m) => m.iter().find_map(|(k, val)| {
            let name = k.as_str()?;
            let here = if at.is_empty() { name.to_string() } else { format!("{at}.{name}") };
            if name == "api_key" && val.as_str().is_some_and(|s| !s.trim().is_empty()) {
                return Some(here);
            }
            find_api_key(val, here)
        }),
        serde_yaml::Value::Sequence(s) => s
            .iter()
            .enumerate()
            .find_map(|(i, val)| find_api_key(val, format!("{at}[{i}]"))),
        _ => None,
    }
}

/// Ask Hermes whether it would drop `AGENTS.md` or `SOUL.md`: build the
/// prompt offline (`hermes prompt-size`, no model call) and read what it
/// appended to its log. Hermes blocks a matching file without saying so in
/// the session, so a block stops the save here. Runs only when one of the
/// two files changed since the last clean check; a check that cannot run is
/// a warning.
fn block_check(root: &Path) -> Outcome {
    let stamp_path = root.join(HOME).join("git-lex-scan");
    let stamp = files_stamp(root);
    if fs::read_to_string(&stamp_path).ok().as_deref() == Some(stamp.as_str()) {
        return Ok(());
    }
    link_shared_installs(root);
    let log = root.join(HOME).join("logs").join("agent.log");
    let before = fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    let ran = Command::new("hermes")
        .arg("prompt-size")
        .current_dir(root)
        .env("HERMES_HOME", root.join(HOME))
        .output();
    match ran {
        Ok(out) if out.status.success() => {}
        Ok(_) | Err(_) => {
            eprintln!(
                "warning: could not ask Hermes whether it would block AGENTS.md or SOUL.md \
                 (`hermes prompt-size` did not run). Saving anyway."
            );
            return Ok(());
        }
    }
    let Ok(all) = fs::read(&log) else {
        eprintln!("warning: Hermes ran but left no {HOME}/logs/agent.log to check. Saving anyway.");
        return Ok(());
    };
    let new = String::from_utf8_lossy(all.get(before as usize..).unwrap_or(&[])).to_string();
    let blocked = dropped_files(&new);
    if !blocked.is_empty() {
        return Err(Failure::new(format!(
            "refusing to save: Hermes would not load an instructions file:\n  {}\n\
             Hermes drops the whole file when a line looks like a prompt injection. \
             Reword the line it names, then save again.",
            blocked.join("\n  ")
        )));
    }
    let _ = fs::write(&stamp_path, stamp);
    Ok(())
}

/// The log lines where Hermes dropped a context file: `Context file X
/// blocked: <rule>`. A flagged SOUL.md in HERMES_HOME is loaded anyway and
/// logged without that word, so it does not stop the save.
fn dropped_files(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|l| l.contains("Context file") && l.contains(" blocked:"))
        .collect()
}

/// A fingerprint of the two files Hermes scans.
fn files_stamp(root: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in ["AGENTS.md", "SOUL.md"] {
        fs::read(root.join(f)).unwrap_or_default().hash(&mut h);
    }
    format!("{:016x}\n", h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn scratch_repo() -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("git-lex-hermes-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".lex")).unwrap();
        fs::write(dir.join(".lex/repo.yml"), "agent_name: demo\nagent_email: demo@example.org\n").unwrap();
        fs::write(dir.join("SOUL.md"), "# demo\n").unwrap();
        dir
    }

    #[test]
    fn setup_links_soul_md_and_writes_owned_config_keys() {
        let root = scratch_repo();
        setup_substrate_hermes(&root, "demo").unwrap();
        assert_eq!(fs::read_link(root.join(".hermes/SOUL.md")).unwrap(), Path::new("../SOUL.md"));
        assert_eq!(fs::read_to_string(root.join(".hermes/SOUL.md")).unwrap(), "# demo\n");
        let v: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(root.join(".hermes/config.yaml")).unwrap()).unwrap();
        assert_eq!(v["curator"]["enabled"], serde_yaml::Value::Bool(false));
        assert_eq!(v["memory"]["memory_enabled"], serde_yaml::Value::Bool(false));
        assert!(v.get("hooks").is_none(), "no empty hooks block");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn existing_config_keeps_the_souls_keys_and_memory_choice() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".hermes")).unwrap();
        fs::write(
            root.join(".hermes/config.yaml"),
            "model:\n  default: example-model\nmemory:\n  memory_enabled: true\n",
        )
        .unwrap();
        setup_substrate_hermes(&root, "demo").unwrap();
        let v: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(root.join(".hermes/config.yaml")).unwrap()).unwrap();
        assert_eq!(v["model"]["default"].as_str(), Some("example-model"));
        assert_eq!(v["memory"]["memory_enabled"], serde_yaml::Value::Bool(true));
        assert_eq!(v["curator"]["enabled"], serde_yaml::Value::Bool(false));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn broken_config_is_refused_and_left_alone() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".hermes")).unwrap();
        fs::write(root.join(".hermes/config.yaml"), "model: [unclosed\n").unwrap();
        let err = setup_substrate_hermes(&root, "demo").unwrap_err();
        assert!(err.to_string().contains("not valid YAML"), "{err}");
        assert_eq!(fs::read_to_string(root.join(".hermes/config.yaml")).unwrap(), "model: [unclosed\n");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn identity_lines_replace_old_ones_and_keep_keys() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".hermes")).unwrap();
        fs::write(root.join(".hermes/.env"), "EXAMPLE_API_KEY=abc\nGIT_AUTHOR_NAME=old\n").unwrap();
        setup_substrate_hermes(&root, "demo").unwrap();
        let env = fs::read_to_string(root.join(".hermes/.env")).unwrap();
        assert!(env.contains("EXAMPLE_API_KEY=abc"));
        assert!(!env.contains("GIT_AUTHOR_NAME=old"));
        assert!(env.contains("GIT_AUTHOR_NAME=demo"));
        assert!(env.contains("GIT_COMMITTER_EMAIL=demo@example.org"));
        // Running again changes nothing.
        setup_substrate_hermes(&root, "demo").unwrap();
        assert_eq!(fs::read_to_string(root.join(".hermes/.env")).unwrap(), env);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn hooks_are_registered_relative_and_orphans_reaped() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".hermes/hooks")).unwrap();
        fs::write(root.join(".hermes/hooks/on_session_start-demo-wake.sh"), "#!/bin/sh\n").unwrap();
        fs::write(
            root.join(".hermes/config.yaml"),
            "hooks:\n  on_session_end:\n  - command: bash .hermes/hooks/on_session_end-demo-gone.sh\n  - command: echo mine\n",
        )
        .unwrap();
        setup_substrate_hermes(&root, "demo").unwrap();
        let v: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(root.join(".hermes/config.yaml")).unwrap()).unwrap();
        let end = v["hooks"]["on_session_end"].as_sequence().unwrap();
        assert_eq!(end.len(), 1);
        assert_eq!(end[0]["command"].as_str(), Some("echo mine"));
        assert_eq!(
            v["hooks"]["on_session_start"][0]["command"].as_str(),
            Some("bash .hermes/hooks/on_session_start-demo-wake.sh")
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn unknown_event_is_an_error() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".hermes/hooks")).unwrap();
        fs::write(root.join(".hermes/hooks/SessionStart-demo-x.sh"), "#!/bin/sh\n").unwrap();
        let err = setup_substrate_hermes(&root, "demo").unwrap_err();
        assert!(err.to_string().contains("not a Hermes event"), "{err}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_key_in_config_or_a_staged_env_stops_the_save() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(".hermes")).unwrap();
        // A stamp matching the files skips the Hermes run.
        fs::write(root.join(".hermes/git-lex-scan"), files_stamp(&root)).unwrap();
        assert!(check_before_save(&root, &[]).is_ok());
        let err = check_before_save(&root, &[".hermes/.env".to_string()]).unwrap_err();
        assert!(err.to_string().contains(".hermes/.env is staged"), "{err}");
        fs::write(root.join(".hermes/config.yaml"), "model:\n  api_key: sk-example\n").unwrap();
        let err = check_before_save(&root, &[]).unwrap_err();
        assert!(err.to_string().contains("model.api_key"), "{err}");
        fs::write(root.join(".hermes/config.yaml"), "model:\n  api_key: ''\n").unwrap();
        assert!(check_before_save(&root, &[]).is_ok());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn skills_go_into_the_hermes_home() {
        let root = scratch_repo();
        fs::create_dir_all(root.join("Soul/Skill")).unwrap();
        fs::write(
            root.join("Soul/Skill/example-skill.md"),
            "---\nsoul.Skill.description: \"Example skill\"\n---\n\n# Example\n",
        )
        .unwrap();
        sync_all(&root);
        assert!(root.join(".hermes/skills/example-skill/SKILL.md").is_file());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_setup_pass_kit_update_runs_also_writes_skills() {
        let root = scratch_repo();
        fs::write(
            root.join(".lex/repo.yml"),
            "agent_name: demo\nagent_email: demo@example.org\nsubstrates: [hermes]\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("Soul/Skill")).unwrap();
        fs::write(
            root.join("Soul/Skill/example-skill.md"),
            "---\nsoul.Skill.description: \"Example skill\"\n---\n\n# Example\n",
        )
        .unwrap();
        crate::harness::run_substrate_setup(&root, None).unwrap();
        assert!(root.join(".hermes/skills/example-skill/SKILL.md").is_file());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn only_a_dropped_file_counts_as_blocked() {
        let log = "WARNING Context file AGENTS.md blocked: identity_override\n\
                   WARNING Context file SOUL.md matched injection pattern(s) role_pretend; \
                   loaded anyway because it is the user's own file in HERMES_HOME\n\
                   INFO kanban_task_blocked hook registered\n";
        assert_eq!(dropped_files(log), vec!["WARNING Context file AGENTS.md blocked: identity_override"]);
    }

    #[test]
    fn installs_and_tools_link_to_the_machine_copy() {
        let root = scratch_repo();
        fs::create_dir_all(root.join(HOME)).unwrap();
        let machine = root.join("machine-tools");
        assert_eq!(link_from_machine(&root, "tools", &machine), None);
        assert!(root.join(".hermes/tools").symlink_metadata().is_err(), "no machine copy, no link");
        fs::create_dir_all(&machine).unwrap();
        assert_eq!(link_from_machine(&root, "tools", &machine), None);
        assert_eq!(fs::read_link(root.join(".hermes/tools")).unwrap(), machine);
        // A folder of the soul's own is left alone, and reported.
        fs::remove_file(root.join(".hermes/tools")).unwrap();
        fs::create_dir_all(root.join(".hermes/tools")).unwrap();
        let warning = link_from_machine(&root, "tools", &machine).unwrap();
        assert!(warning.contains(".hermes/tools is a folder of its own"), "{warning}");
        assert!(fs::read_link(root.join(".hermes/tools")).is_err());
        fs::remove_dir_all(&root).ok();
    }
}
