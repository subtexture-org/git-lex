//! Harness adapters — push soul documents into substrate-specific locations.
//!
//! Soul directories (Skill/, Subagent/, …) are the source of truth; harness
//! targets (.claude/skills/, .claude/agents/, …) are derived artifacts that
//! get overwritten on every sync.
//!
//! ## Substrate selection
//!
//! The active substrate list is, in order of precedence:
//!
//! 1. Explicit `substrates:` list in `.lex/repo.yml` (declarative override)
//! 2. Auto-detection from on-disk markers (.claude/, .hermes/, .gemini/)
//! 3. Back-compat fallback: `[Claude]` if nothing detected
//!
//! Multiple substrates can be active in the same repo — the adapter runs
//! each in turn. This is how a soul gets to be usable from both Claude Code
//! and Hermes against the same Skill/ source files.

pub mod claude;
pub(crate) mod common;
pub mod gemini;
pub mod hermes;
pub mod qwen;

use std::path::Path;

use git_lex::kit::read_repo_yml_substrates;

/// A specific agent harness git-lex knows how to write to.
///
/// To add a harness: add the variant here and its names to `parse`, write
/// its module using the shared parts in `common` (identity, hook files,
/// settings reconciling), wire it into `sync`, `run_substrate_setup` and,
/// if it has checks before a save, `check_before_save`, add its on-disk
/// marker, and its ignore lines in `kit::HARNESS_SCRATCH_IGNORE`. User docs:
/// `docs/using/harnesses.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Substrate {
    Claude,
    Hermes,
    Gemini,
    Qwen,
}

impl Substrate {
    /// Parse a substrate name from `repo.yml`. Returns None on unknown
    /// (caller decides whether to warn or skip silently).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "claude" | "claude-code" => Some(Substrate::Claude),
            "hermes" => Some(Substrate::Hermes),
            "gemini" | "antigravity" => Some(Substrate::Gemini),
            "qwen" | "qwen-code" => Some(Substrate::Qwen),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(&self) -> &'static str {
        match self {
            Substrate::Claude => "claude",
            Substrate::Hermes => "hermes",
            Substrate::Gemini => "gemini",
            Substrate::Qwen => "qwen",
        }
    }

    /// On-disk presence check. Substrate-specific files/dirs at the repo
    /// root that signal this substrate is in use in this repo. Used by
    /// `auto_detect`. Not by itself authoritative — `repo.yml`'s
    /// `substrates:` list takes precedence.
    fn is_present_on_disk(&self, root: &Path) -> bool {
        match self {
            Substrate::Claude => {
                root.join(".claude").is_dir()
                    || root.join(".claude").join("settings.json").is_file()
            }
            Substrate::Hermes => {
                root.join(".hermes").is_dir()
                    || root.join("hermes-config.yaml").is_file()
                    || root.join("hermes-config.yml").is_file()
            }
            Substrate::Gemini => {
                root.join(".agents").is_dir()
                    || root.join(".gemini").is_dir()
                    || root.join(".antigravity").is_dir()
            }
            Substrate::Qwen => {
                root.join(".qwen").is_dir()
                    || root.join(".qwen").join("settings.json").is_file()
            }
        }
    }

    /// Run this substrate's sync adapter. Soul → harness translation.
    pub fn sync(&self, root: &Path) {
        match self {
            Substrate::Claude => claude::sync_all(root),
            Substrate::Hermes => hermes::sync_all(root),
            Substrate::Gemini => gemini::sync_all(root),
            Substrate::Qwen => qwen::sync_all(root),
        }
    }

    /// Every substrate variant. Used for auto-detect iteration. If you add
    /// a variant above, add it here too.
    fn all() -> &'static [Substrate] {
        &[
            Substrate::Claude,
            Substrate::Hermes,
            Substrate::Gemini,
            Substrate::Qwen,
        ]
    }
}

/// Detect substrates from on-disk markers. Returns every substrate that
/// has its signature files at the repo root. Order is canonical
/// (Claude/Hermes/Gemini) for stable iteration.
pub fn auto_detect(root: &Path) -> Vec<Substrate> {
    Substrate::all()
        .iter()
        .copied()
        .filter(|s| s.is_present_on_disk(root))
        .collect()
}

/// Resolve the active substrate list for a repo:
///
/// 1. If `.lex/repo.yml` has a non-empty `substrates:` list, use it.
/// 2. Otherwise auto-detect from on-disk markers.
/// 3. If detection finds nothing, fall back to `[Claude]` for back-compat
///    (every git-lex repo prior to this commit was Claude-only).
///
/// Unknown substrate names in `repo.yml` are warned-on-stderr and skipped.
pub fn active_substrates(root: &Path) -> Vec<Substrate> {
    let repo_yml = git_lex::layout::repo_yml(root);
    let declared = read_repo_yml_substrates(&repo_yml);
    if !declared.is_empty() {
        let mut out = Vec::new();
        for name in &declared {
            match Substrate::parse(name) {
                Some(s) if !out.contains(&s) => out.push(s),
                Some(_) => { /* dedup */ }
                None => {
                    eprintln!(
                        "warning: unknown substrate '{}' in .lex/repo.yml substrates: — skipping",
                        name
                    );
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }

    let detected = auto_detect(root);
    if !detected.is_empty() {
        return detected;
    }
    if git_lex::soul_md::soul_kit_installed(root) {
        // Back-compat: every pre-multi-substrate soul repo was Claude.
        vec![Substrate::Claude]
    } else {
        vec![]
    }
}

/// Run every active substrate's sync adapter. Called from `git lex save`
/// and from `run_substrate_setup` (init, kit-add, kit-update, kit-remove).
pub fn sync_all(root: &Path) {
    for substrate in active_substrates(root) {
        substrate.sync(root);
    }
}

/// The ONE substrate-setup pass: resolve the agent name and
/// run every active substrate's identity/hook injection — the pass that
/// registers hooks and writes the identity env block into settings.json,
/// i.e. the thing that makes hooks FIRE. The gate used to be triplicated
/// across init, kit-add, and kit-update; the #67 loud-skip fix landed in
/// two of the three copies while init's kept skipping in total silence —
/// exactly how triplication bites. `agent_name`: Some(name) when the
/// caller just collected it (init — repo.yml may not carry the line yet);
/// None reads .lex/repo.yml.
pub fn run_substrate_setup(root: &Path, agent_name: Option<&str>) -> git_lex::Outcome {
    // Skills and subagents go out first, and need no identity: a kit that
    // ships a skill should show it in every harness after kit-update, not
    // only after the next save.
    sync_all(root);
    // Kit-owned, substrate-independent, and not gated on identity: the
    // union of every installed kit's `.agents/hooks.json` (#40).
    let composed = git_lex::kit::compose_agents_hooks(root);
    if composed.written {
        println!(
            "Composed .agents/hooks.json from {} kit(s): {}",
            composed.kits.len(),
            composed.kits.join(", ")
        );
    }
    for (hook, kept, dropped) in &composed.collisions {
        eprintln!(
            "⚠ kit CONFLICT: hook `{hook}` is declared by both {dropped} and {kept} — \
             {kept}'s entry is in .agents/hooks.json, {dropped}'s is not. Two kits must \
             not use one hook name. Report it to the kit owners."
        );
    }
    let name = match agent_name {
        Some(n) => n.trim().to_string(),
        None => git_lex::RepoYml::load(root)
            .agent_name
            .unwrap_or_default()
            .trim()
            .to_string(),
    };
    if name.is_empty() {
        eprintln!(
            "warning: no `agent_name:` in .lex/repo.yml — SKIPPED substrate setup \
             (settings.json hooks + identity env were NOT written/reconciled).\n\
             Your hooks will not fire and kit hook changes will not converge until \
             this is fixed. Add a line to .lex/repo.yml:\n\
             \x20   agent_name: <your-name>\n\
             then re-run `git lex kit-update`."
        );
        return Ok(());
    }
    for substrate in active_substrates(root) {
        match substrate {
            Substrate::Claude => claude::setup_substrate_claude(root, &name)?,
            Substrate::Gemini => gemini::setup_substrate_gemini(root, &name),
            Substrate::Qwen => qwen::setup_substrate_qwen(root, &name)?,
            Substrate::Hermes => hermes::setup_substrate_hermes(root, &name)?,
        }
    }
    Ok(())
}

/// Step 7 of the harness contract: what must stop a save, for every active
/// harness. `staged` is the list of paths about to be committed.
pub fn check_before_save(root: &Path, staged: &[String]) -> git_lex::Outcome {
    for substrate in active_substrates(root) {
        if substrate == Substrate::Hermes {
            hermes::check_before_save(root, staged)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_tmp_root() -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        // Mix in a coarse epoch-second from SystemTime so concurrent test
        // processes don't collide across runs.
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let dir = std::env::temp_dir()
            .join(format!("git-lex-substrate-test-{}-{}-{}", pid, secs, n));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn substrate_parse_accepts_canonical_and_aliases() {
        assert_eq!(Substrate::parse("claude"), Some(Substrate::Claude));
        assert_eq!(Substrate::parse("Claude"), Some(Substrate::Claude));
        assert_eq!(Substrate::parse("claude-code"), Some(Substrate::Claude));
        assert_eq!(Substrate::parse("hermes"), Some(Substrate::Hermes));
        assert_eq!(Substrate::parse("gemini"), Some(Substrate::Gemini));
        assert_eq!(Substrate::parse("antigravity"), Some(Substrate::Gemini));
        assert_eq!(Substrate::parse("qwen"), Some(Substrate::Qwen));
        assert_eq!(Substrate::parse("qwen-code"), Some(Substrate::Qwen));
        assert_eq!(Substrate::parse("nonsense"), None);
    }

    #[test]
    fn auto_detect_empty_root_returns_nothing() {
        let root = unique_tmp_root();
        assert!(auto_detect(&root).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn auto_detect_finds_claude_via_dir() {
        let root = unique_tmp_root();
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        assert_eq!(auto_detect(&root), vec![Substrate::Claude]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn auto_detect_finds_hermes_via_config_file() {
        let root = unique_tmp_root();
        std::fs::write(root.join("hermes-config.yaml"), "").unwrap();
        assert_eq!(auto_detect(&root), vec![Substrate::Hermes]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn auto_detect_finds_multiple_in_canonical_order() {
        let root = unique_tmp_root();
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::create_dir_all(root.join(".hermes")).unwrap();
        std::fs::create_dir_all(root.join(".gemini")).unwrap();
        assert_eq!(
            auto_detect(&root),
            vec![Substrate::Claude, Substrate::Hermes, Substrate::Gemini]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn active_substrates_falls_back_to_claude_when_soul_kit_present() {
        let root = unique_tmp_root();
        std::fs::create_dir_all(git_lex::layout::lex_dir(&root)).unwrap();
        std::fs::write(
            git_lex::layout::repo_yml(&root),
            "name: test\nkit: repolex-ai/git-lex-kit-soul\n",
        ).unwrap();
        // Soul repo with no substrates declared falls back to Claude for back-compat
        assert_eq!(active_substrates(&root), vec![Substrate::Claude]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn active_substrates_empty_when_generic_repo() {
        let root = unique_tmp_root();
        // Vanilla repo with no markers has no active substrates
        assert_eq!(active_substrates(&root), Vec::<Substrate>::new());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn active_substrates_uses_repo_yml_when_present() {
        let root = unique_tmp_root();
        // Detection would only find Claude (.claude/ exists), but repo.yml
        // says hermes — the explicit declaration should win.
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::create_dir_all(git_lex::layout::lex_dir(&root)).unwrap();
        std::fs::write(
            git_lex::layout::repo_yml(&root),
            "name: TEST\nsubstrates:\n  - hermes\n",
        ).unwrap();
        assert_eq!(active_substrates(&root), vec![Substrate::Hermes]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn active_substrates_skips_unknown_names() {
        let root = unique_tmp_root();
        std::fs::create_dir_all(git_lex::layout::lex_dir(&root)).unwrap();
        std::fs::write(
            git_lex::layout::repo_yml(&root),
            "name: TEST\nsubstrates:\n  - nonsense\n  - claude\n",
        ).unwrap();
        // The "nonsense" line is warned-and-skipped; claude survives.
        assert_eq!(active_substrates(&root), vec![Substrate::Claude]);
        std::fs::remove_dir_all(&root).ok();
    }
}

/// `git lex start <harness>`: run a harness from the soul repo's root with
/// the soul's own settings.
pub fn start(harness: &str, args: &[String]) -> git_lex::Outcome {
    let root = git_lex::require_git_root()?;
    git_lex::require_lex_repo(&root)?;
    match Substrate::parse(harness) {
        Some(Substrate::Hermes) => {
            if !active_substrates(&root).contains(&Substrate::Hermes) {
                return Err(git_lex::Failure::new(
                    "Hermes is not turned on for this repo. Add `hermes` to `substrates:` in \
                     .lex/repo.yml, run `git lex kit-update`, then start again.",
                ));
            }
            let _ = std::fs::create_dir_all(root.join(hermes::HOME));
            hermes::link_shared_installs(&root);
            let mut cmd = std::process::Command::new("hermes");
            cmd.args(args).current_dir(&root).env("HERMES_HOME", root.join(hermes::HOME));
            run_in_place(cmd, "hermes")
        }
        Some(_) => Err(git_lex::Failure::new(format!(
            "{harness} needs no launcher: start it in {}.",
            root.display()
        ))),
        None => Err(git_lex::Failure::new(format!(
            "unknown harness `{harness}`. `git lex start` knows: hermes."
        ))),
    }
}

/// Replace this process with the harness, so it owns the terminal and its
/// exit code is the command's.
#[cfg(unix)]
fn run_in_place(mut cmd: std::process::Command, name: &str) -> git_lex::Outcome {
    use std::os::unix::process::CommandExt;
    let err = cmd.exec();
    Err(git_lex::Failure::new(format!("could not start {name}: {err}")))
}

#[cfg(not(unix))]
fn run_in_place(mut cmd: std::process::Command, name: &str) -> git_lex::Outcome {
    let status = cmd
        .status()
        .map_err(|e| git_lex::Failure::new(format!("could not start {name}: {e}")))?;
    std::process::exit(status.code().unwrap_or(1));
}
