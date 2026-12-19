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
///
/// A configuration that is there but cannot be read, or names a value
/// that is not a port, ends the process: the other daemons of the stack
/// refuse the same file, and a gitlexd on the default port would be one
/// nothing else is looking for.
pub fn port() -> u16 {
    static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *PORT.get_or_init(|| {
        let found = tessera::SubtexturePaths::from_env()
            .map_err(|e| format!("cannot find the stack's config.toml: {e}"))
            .and_then(|paths| {
                let file = paths.global_config_file();
                port_from(std::fs::read_to_string(&file)).map_err(|why| format!("{}: {why}", file.display()))
            });
        found.unwrap_or_else(|why| {
            eprintln!("git-lex: {why}");
            eprintln!("  set [ports] gitlex to a port from 1 to 65535, or remove it for the default, {DEFAULT_PORT}.");
            std::process::exit(2);
        })
    })
}

/// The port for what reading `config.toml` gave: no file is the default,
/// and a file that could not be read is an error, as a bad value in it is.
fn port_from(read: std::io::Result<String>) -> Result<u16, String> {
    match read {
        Ok(text) => port_in(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DEFAULT_PORT),
        Err(e) => Err(format!("cannot be read: {e}")),
    }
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

    #[test]
    fn only_a_missing_file_falls_back_to_the_default() {
        use std::io::{Error, ErrorKind};
        assert_eq!(port_from(Err(Error::from(ErrorKind::NotFound))), Ok(DEFAULT_PORT));
        assert!(port_from(Err(Error::from(ErrorKind::PermissionDenied))).is_err());
        assert!(port_from(Ok("[ports]\ngitlex = 0\n".into())).is_err());
        assert_eq!(port_from(Ok("[ports]\ngitlex = 7880\n".into())), Ok(7880));
    }
}
