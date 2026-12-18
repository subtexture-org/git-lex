//! gitlexd — the git-lex query and sync service.
//!
//! One gitlexd per machine. It holds every registered soul's store
//! (`~/.lex/repos.json`), keys each soul by its genesis (first-commit) hash,
//! runs the sync when a soul's HEAD moves, and answers SPARQL over HTTP on
//! localhost.
//!
//! `daemon` is the process state and the sync loop, `http` the endpoint,
//! `client` what the git-lex command line uses to reach a running gitlexd.

pub mod access;
pub mod client;
pub mod daemon;
pub mod gitroutes;
pub mod http;
pub mod session;

use std::path::PathBuf;

/// gitlexd's port when the machine's configuration names none: its place
/// in the stack's block of daemon ports.
pub const DEFAULT_PORT: u16 = 7401;

/// The port gitlexd listens on, localhost only, and the one the command
/// line reaches it at: `[ports] gitlex` (or `git-lex`) in the stack's
/// `config.toml`, else [`DEFAULT_PORT`]. Read once per process, so a
/// running gitlexd keeps its port until it is restarted.
pub fn port() -> u16 {
    static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *PORT.get_or_init(|| {
        let Ok(paths) = tessera::SubtexturePaths::from_env() else {
            return DEFAULT_PORT;
        };
        let file = paths.global_config_file();
        match std::fs::read_to_string(&file) {
            Ok(text) => port_in(&text).unwrap_or_else(|why| {
                eprintln!("warning: {}: {why}; using port {DEFAULT_PORT}", file.display());
                DEFAULT_PORT
            }),
            Err(_) => DEFAULT_PORT,
        }
    })
}

/// The port `[ports]` names for gitlexd in this `config.toml` text, or
/// [`DEFAULT_PORT`] when it names none. A value that is not a port is an
/// error, not a silent default.
fn port_in(text: &str) -> Result<u16, String> {
    let doc: toml::Table = text.parse().map_err(|e| format!("not readable as TOML: {e}"))?;
    let Some(ports) = doc.get("ports").and_then(|p| p.as_table()) else {
        return Ok(DEFAULT_PORT);
    };
    match ports.get("gitlex").or_else(|| ports.get("git-lex")) {
        None => Ok(DEFAULT_PORT),
        Some(v) => v
            .as_integer()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n != 0)
            .ok_or_else(|| format!("[ports] gitlex = {v} is not a port")),
    }
}

pub fn base_url() -> String {
    format!("http://127.0.0.1:{}", port())
}

#[cfg(test)]
mod port_tests {
    use super::*;

    #[test]
    fn the_configured_port_wins_and_the_default_fills_in() {
        assert_eq!(port_in("[ports]\ngitlex = 7880\n"), Ok(7880));
        assert_eq!(port_in("[ports]\n\"git-lex\" = 7999\n"), Ok(7999));
        assert_eq!(port_in("[ports]\ngitlex = 7402\n\"git-lex\" = 7999\n"), Ok(7402));
        assert_eq!(port_in("auth_mode = \"permissive\"\n[ports]\npan = 7402\n"), Ok(DEFAULT_PORT));
        assert_eq!(port_in("auth_mode = \"permissive\"\n"), Ok(DEFAULT_PORT));
        assert_eq!(port_in(""), Ok(DEFAULT_PORT));
        assert_eq!(DEFAULT_PORT, 7401);
    }

    #[test]
    fn a_value_that_is_not_a_port_is_an_error() {
        for bad in ["[ports]\ngitlex = 0\n", "[ports]\ngitlex = 70000\n", "[ports]\ngitlex = \"7401\"\n", "[ports\n"] {
            assert!(port_in(bad).is_err(), "{bad}");
        }
    }
}

/// `~/.lex` — the machine-level git-lex directory the registry lives in.
pub fn lex_home() -> Option<PathBuf> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|h| PathBuf::from(h).join(".lex"))
}

/// `~/.lex/logs/gitlexd.log`, appended across starts.
pub fn log_path() -> Option<PathBuf> {
    lex_home().map(|h| h.join("logs").join("gitlexd.log"))
}
