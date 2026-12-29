//! The parts every harness integration shares.
//!
//! A harness file says where things go and in which format; the work is done
//! here, once: the soul's git identity, hook files named for the harness's
//! events, and a JSON settings file reconciled so that only the keys git-lex
//! owns change. See `docs/git-lex/2026_12_28_HARNESS_CONTRACT.md` in
//! subtexture-docs for the seven steps.

use std::fs;
use std::path::Path;

use git_lex::kit::read_repo_yml_fields;
use git_lex::{Failure, Outcome};

/// The soul's git name and email, written wherever a harness reads
/// environment for the commands it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    pub name: String,
    pub email: String,
}

impl Identity {
    /// `agent_email:` in `.lex/repo.yml` when set (a soul may use a real
    /// address), else `<name>@lex.local`.
    pub fn for_soul(root: &Path, agent_name: &str) -> Self {
        let fields = read_repo_yml_fields(&git_lex::layout::repo_yml(root));
        let email = fields
            .get("agent_email")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}@lex.local", agent_name.to_lowercase()));
        Identity {
            name: agent_name.to_string(),
            email,
        }
    }

    /// The four variables git reads, in a fixed order.
    pub fn env(&self) -> [(&'static str, &str); 4] {
        [
            ("GIT_AUTHOR_NAME", self.name.as_str()),
            ("GIT_AUTHOR_EMAIL", self.email.as_str()),
            ("GIT_COMMITTER_NAME", self.name.as_str()),
            ("GIT_COMMITTER_EMAIL", self.email.as_str()),
        ]
    }
}

/// How one harness runs hook scripts: the folder kits put them in, the
/// harness's event names, and the exact command git-lex registers.
pub(crate) struct HookStyle {
    /// The harness's name as a person knows it, for messages.
    pub harness: &'static str,
    /// Repo-relative folder holding the scripts, such as `.claude/hooks`.
    pub dir: &'static str,
    /// Every event the harness accepts a shell hook for.
    pub events: &'static [&'static str],
    /// The registered command is `prefix + file name + suffix`. A command of
    /// exactly that shape is git-lex's; any other command is the soul's and
    /// is never touched.
    pub prefix: &'static str,
    pub suffix: &'static str,
}

impl HookStyle {
    pub fn command(&self, name: &str) -> String {
        format!("{}{}{}", self.prefix, name, self.suffix)
    }

    /// The script name inside a command git-lex registered, or None for a
    /// command someone else wrote.
    pub fn managed_name<'a>(&self, command: &'a str) -> Option<&'a str> {
        let inner = command.strip_prefix(self.prefix)?.strip_suffix(self.suffix)?;
        if inner.is_empty() || inner.contains('/') || !inner.ends_with(".sh") {
            return None;
        }
        Some(inner)
    }

    /// The event a hook file is for. A file is named
    /// `<Event>-<kit>-<purpose>.sh`; the event is the part before the first
    /// `-` (no harness has a `-` in an event name). A file that is not a
    /// `.sh` script, or a dotfile, is not a hook: `Ok(None)`. A script whose
    /// event the harness does not know is an error, since it would never run.
    pub fn event_for(&self, filename: &str) -> Result<Option<&'static str>, String> {
        let Some(stem) = filename.strip_suffix(".sh") else {
            return Ok(None);
        };
        if stem.is_empty() || stem.starts_with('.') {
            return Ok(None);
        }
        let candidate = stem.split('-').next().unwrap_or(stem);
        match self.events.iter().find(|&&e| e == candidate) {
            Some(&event) => Ok(Some(event)),
            None => Err(format!(
                "hook '{}/{filename}': '{candidate}' is not a {} event. \
                 Hook files must be named <Event>-<kit>-<purpose>.sh where <Event> is \
                 one of: {}. Refusing to register a hook that would never fire.",
                self.dir,
                self.harness,
                self.events.join(", ")
            )),
        }
    }

    /// Every hook script in the folder with its event, sorted by name.
    pub fn scripts(&self, root: &Path) -> Result<Vec<(String, &'static str)>, String> {
        let Ok(entries) = fs::read_dir(root.join(self.dir)) else {
            return Ok(Vec::new());
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        let mut out = Vec::new();
        for name in names {
            if let Some(event) = self.event_for(&name)? {
                out.push((name, event));
            }
        }
        Ok(out)
    }
}

/// A harness's JSON settings file, read so that a damaged file is refused,
/// never replaced: it holds settings someone wrote by hand.
pub(crate) fn load_json_settings(path: &Path) -> Result<serde_json::Value, Failure> {
    if !path.exists() {
        return Ok(serde_json::json!({}));
    }
    let content = fs::read_to_string(path).unwrap_or_default();
    let value: serde_json::Value = serde_json::from_str(&content).map_err(|e| {
        Failure::new(format!(
            "ERROR: {} exists but is not valid JSON ({e}).\n\
             Refusing to overwrite it — that would wipe your hand-authored \
             settings. Fix the JSON (or move the file aside), then re-run \
             `git lex kit-update`.",
            path.display()
        ))
    })?;
    if !value.is_object() {
        return Err(wrong_shape(
            path,
            wrong_shape_msg("the file as a whole", &value, "an object, like {}"),
        ));
    }
    Ok(value)
}

/// The error for a value of the wrong shape in a settings file: reported,
/// never replaced.
pub(crate) fn wrong_shape(path: &Path, msg: String) -> Failure {
    Failure::new(format!(
        "ERROR: in {}, {msg}.\n\
         Refusing to replace it — that would wipe a value you wrote. Give it \
         the shape above (or remove it), then re-run `git lex kit-update`.",
        path.display()
    ))
}

/// "`env` is a string, but it has to be an object, like {...}".
pub(crate) fn wrong_shape_msg(what: &str, found: &serde_json::Value, wanted: &str) -> String {
    let kind = match found {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "true or false",
        serde_json::Value::Number(_) => "a number",
        serde_json::Value::String(_) => "a string",
        serde_json::Value::Array(_) => "a list",
        serde_json::Value::Object(_) => "an object",
    };
    format!("{what} is {kind}, but it has to be {wanted}")
}

/// The object under `key`, created empty when absent. `Err` when the
/// settings value, or what already sits under `key`, is not an object.
pub(crate) fn settings_block<'a>(
    settings: &'a mut serde_json::Value,
    key: &str,
    wanted: &str,
) -> Result<&'a mut serde_json::Map<String, serde_json::Value>, String> {
    let top = match settings {
        serde_json::Value::Object(top) => top,
        other => return Err(wrong_shape_msg("the file as a whole", other, "an object, like {}")),
    };
    match top.entry(key.to_string()).or_insert_with(|| serde_json::json!({})) {
        serde_json::Value::Object(block) => Ok(block),
        other => Err(wrong_shape_msg(&format!("`{key}`"), other, wanted)),
    }
}

/// Write the four git variables into the settings file's `env` object,
/// leaving its other variables alone.
pub(crate) fn set_identity_env(settings: &mut serde_json::Value, id: &Identity) -> Result<(), String> {
    let env = settings_block(settings, "env", r#"an object, like {"NAME": "value"}"#)?;
    for (k, v) in id.env() {
        env.insert(k.to_string(), serde_json::json!(v));
    }
    Ok(())
}

/// Bring the settings file's `hooks` object in line with the scripts on
/// disk, for harnesses whose hooks block has Claude Code's shape
/// (`{"Event": [{"hooks": [{"type": "command", "command": ...}]}]}`):
/// remove git-lex's registrations whose script is gone, then register every
/// script. `time_limit` gives the seconds to ask for on an event, if any.
pub(crate) fn reconcile_json_hooks(
    settings: &mut serde_json::Value,
    root: &Path,
    style: &HookStyle,
    time_limit: fn(&str) -> Option<u64>,
) -> Result<(), HookError> {
    reap_orphan_json_hooks(settings, &root.join(style.dir), style);
    for (name, event) in style.scripts(root).map_err(HookError::Name)? {
        register_json_hook(settings, event, &style.command(&name), time_limit(event))
            .map_err(HookError::Shape)?;
    }
    Ok(())
}

/// Why hooks could not be reconciled.
pub(crate) enum HookError {
    /// A script is named for an event the harness does not have.
    Name(String),
    /// A value in the settings file has the wrong shape.
    Shape(String),
}

impl HookError {
    pub fn into_failure(self, settings_path: &Path) -> Failure {
        match self {
            HookError::Name(msg) => Failure::new(format!("error: {msg}")),
            HookError::Shape(msg) => wrong_shape(settings_path, msg),
        }
    }
}

/// Remove every registration git-lex made whose script is gone. An entry is
/// dropped only when every command in it is git-lex's and points at a
/// missing file; an event list left empty is removed.
fn reap_orphan_json_hooks(settings: &mut serde_json::Value, hooks_dir: &Path, style: &HookStyle) {
    let Some(hooks_obj) = settings.get_mut("hooks").and_then(|h| h.as_object_mut()) else {
        return;
    };
    let mut empty_events: Vec<String> = Vec::new();
    for (event, entries) in hooks_obj.iter_mut() {
        let Some(arr) = entries.as_array_mut() else { continue };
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
            let all_ours_and_gone = commands.iter().all(|cmd| match style.managed_name(cmd) {
                Some(name) => !hooks_dir.join(name).exists(),
                None => false,
            });
            !all_ours_and_gone
        });
        if arr.is_empty() {
            empty_events.push(event.clone());
        }
    }
    for event in empty_events {
        hooks_obj.remove(&event);
    }
}

/// Add one hook command under `event` unless it is already there. An entry
/// registered without a time limit gets one; a limit set by hand stays.
fn register_json_hook(
    settings: &mut serde_json::Value,
    event: &str,
    command: &str,
    limit: Option<u64>,
) -> Result<(), String> {
    let mut hook = serde_json::json!({"type": "command", "command": command});
    if let Some(secs) = limit {
        hook["timeout"] = serde_json::json!(secs);
    }
    let hooks_obj = settings_block(settings, "hooks", r#"an object, like {"Stop": []}"#)?;
    let event_hooks = match hooks_obj.entry(event.to_string()).or_insert_with(|| serde_json::json!([])) {
        serde_json::Value::Array(list) => list,
        other => return Err(wrong_shape_msg(&format!("`hooks.{event}`"), other, "a list, like []")),
    };
    let mut already = false;
    for registered in event_hooks
        .iter_mut()
        .filter_map(|entry| entry.get_mut("hooks").and_then(|h| h.as_array_mut()))
        .flatten()
        .filter(|h| h.get("command").and_then(|c| c.as_str()) == Some(command))
    {
        already = true;
        if let (Some(secs), Some(obj)) = (limit, registered.as_object_mut()) {
            obj.entry("timeout").or_insert_with(|| serde_json::json!(secs));
        }
    }
    if !already {
        event_hooks.push(serde_json::json!({ "hooks": [hook] }));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn register_json_hook_for_tests(
    settings: &mut serde_json::Value,
    event: &str,
    command: &str,
    limit: Option<u64>,
) -> Result<(), String> {
    register_json_hook(settings, event, command, limit)
}

/// Write a JSON settings file. A failed write is an error: printing success
/// over it would leave a repo that looks set up with no identity and no
/// hooks.
pub(crate) fn write_json_settings(path: &Path, settings: &serde_json::Value, harness: &str) -> Outcome {
    let json_str = serde_json::to_string_pretty(settings).unwrap_or_default();
    fs::write(path, json_str + "\n").map_err(|e| {
        Failure::new(format!(
            "ERROR: could not write {}: {e}\n\
             Identity env and hook registrations did NOT land — commits may \
             attribute to the wrong author and kit hooks will not fire. Fix the \
             underlying problem (permissions/disk), then re-run `git lex kit-update`.",
            path.display()
        ))
    })?;
    let rel = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|d| format!("{}/{}", d.to_string_lossy(), path.file_name().unwrap_or_default().to_string_lossy()))
        .unwrap_or_else(|| path.display().to_string());
    println!("{harness}: identity and hooks written to {rel}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: HookStyle = HookStyle {
        harness: "Example",
        dir: ".example/hooks",
        events: &["Start", "Stop"],
        prefix: "bash $DIR/.example/hooks/",
        suffix: "",
    };

    #[test]
    fn event_is_the_part_before_the_first_dash() {
        assert_eq!(STYLE.event_for("Start-kit-purpose.sh"), Ok(Some("Start")));
        assert_eq!(STYLE.event_for("Stop.sh"), Ok(Some("Stop")));
        assert_eq!(STYLE.event_for("README.md"), Ok(None));
        assert_eq!(STYLE.event_for(".hidden.sh"), Ok(None));
        let err = STYLE.event_for("Nope-kit-x.sh").unwrap_err();
        assert!(err.contains("not a Example event"), "{err}");
    }

    #[test]
    fn only_commands_of_the_exact_shape_are_ours() {
        assert_eq!(STYLE.managed_name("bash $DIR/.example/hooks/Start-k-p.sh"), Some("Start-k-p.sh"));
        assert_eq!(STYLE.managed_name("echo hi"), None);
        assert_eq!(STYLE.managed_name("bash $DIR/.example/hooks/a/b.sh"), None);
    }
}
