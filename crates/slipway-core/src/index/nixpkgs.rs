//! Which copy of nixpkgs this computer is built from.
//!
//! The list of software is only true of one copy of nixpkgs, so Slipway has
//! to find out which before it can file a list or read one back. The answer
//! is a plain path to a tree, so the questions in [`super::build`] are the
//! same either way and only the `nix` command they go to differs.
//!
//! Finding out has to be cheap, because it happens before every search to
//! see whether the list on disk is still the right one. On a system built
//! from channels it is: Nix prints the path without evaluating anything. On
//! a flake it usually is, but the first time after an update Nix may have
//! to unpack nixpkgs into the store, which took eighteen seconds on one
//! laptop. So the answer is remembered against the lock file that decided
//! it, and looked up again only once that changes.

use std::{fs, path::PathBuf};

use anyhow::{Context as _, Result, anyhow};

use crate::{
    index::{Cache, Named},
    nix::{cli, eval::Target},
    system::System,
};

/// Which `nix` command line to ask. A machine with the new one turned off
/// still has the old commands, which is the only reason this is a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// `nix eval`, on a machine with `nix-command` turned on.
    NixCommand,
    /// `nix-instantiate`, which every machine has.
    Older,
}

impl Dialect {
    /// Which commands to use for `target`.
    #[must_use]
    pub fn for_target(target: &Target) -> Self {
        match target {
            Target::Flake { .. } => Self::NixCommand,
            Target::Channels { .. } => Self::Older,
        }
    }
}

/// Finds the package set `system` is built from, remembering the answer in
/// `cache` so that looking again costs a file read.
pub fn find(system: &System, target: &Target, cache: &Cache) -> Result<Named> {
    let stamp = stamp(system);

    if let Some(stamp) = &stamp
        && let Some(remembered) = cache.remembered(stamp)
    {
        return Ok(remembered);
    }

    let found = ask(system, target)?;
    if let Some(stamp) = &stamp {
        // Not being able to write the cache is no reason to refuse an
        // answer Slipway already has; it only means asking again next time.
        let _ = cache.remember(stamp, &found);
    }
    Ok(found)
}

/// Asks Nix, without looking at or writing the cache.
pub fn ask(system: &System, target: &Target) -> Result<Named> {
    let path = match target {
        Target::Flake { dir, .. } => input_of_flake(dir).or_else(|flake| {
            // A flake Slipway can't read the inputs of may still have
            // `nixpkgs` on Nix's search path, and that is the same copy on
            // a system Nix built.
            on_search_path().map_err(|_| flake)
        })?,
        Target::Channels { .. } => on_search_path()?,
    };

    let revision = system
        .config
        .dir
        .join("flake.lock")
        .exists()
        .then(|| crate::system::flake_lock_revision(&system.config.dir.join("flake.lock")))
        .flatten();

    Ok(Named::new(path, system.channel.clone(), revision))
}

/// The nixpkgs the flake at `dir` locks.
///
/// `nix flake archive` is the one question that answers this without
/// evaluating anything and without copying nixpkgs: it prints where each
/// input already is. Working it out from the configuration instead — asking
/// for `pkgs.path` — costs a 323 MB copy of nixpkgs into the store, because
/// that attribute is a relative path that Nix has to make a store path of.
fn input_of_flake(dir: &std::path::Path) -> Result<PathBuf> {
    let json = cli::nix(&[
        "flake",
        "archive",
        "--json",
        "--no-write-lock-file",
        &dir.display().to_string(),
    ])?;
    let archive: serde_json::Value =
        serde_json::from_str(&json).context("`nix flake archive --json` printed invalid JSON")?;

    named_nixpkgs(&archive["inputs"])
        .map(PathBuf::from)
        .ok_or_else(|| {
            anyhow!(
                "{} doesn't say which copy of nixpkgs it uses",
                dir.join("flake.nix").display()
            )
        })
}

/// The input called `nixpkgs`, wherever it is in the tree of inputs: a
/// configuration may take nixpkgs through another flake rather than
/// directly.
fn named_nixpkgs(inputs: &serde_json::Value) -> Option<String> {
    let inputs = inputs.as_object()?;

    if let Some(path) = inputs.get("nixpkgs").and_then(|node| node["path"].as_str()) {
        return Some(path.to_owned());
    }
    inputs
        .values()
        .find_map(|node| named_nixpkgs(&node["inputs"]))
}

/// The nixpkgs on Nix's own search path, which on a system built from
/// channels is the one it was built from.
fn on_search_path() -> Result<PathBuf> {
    let path = cli::older("nix-instantiate", &["--find-file", "nixpkgs"])?;
    if path.is_empty() {
        return Err(anyhow!("Nix couldn't say where its copy of nixpkgs is"));
    }
    Ok(PathBuf::from(path))
}

/// What to remember the answer under: anything that changes when the answer
/// might have. A flake's lock file decides which nixpkgs it uses, so its
/// size, time and contents are enough; a system built from channels is
/// asked afresh every time, since asking is free.
fn stamp(system: &System) -> Option<String> {
    let lock = system.config.dir.join("flake.lock");
    let contents = fs::read(&lock).ok()?;
    let when = fs::metadata(&lock)
        .and_then(|at| at.modified())
        .ok()
        .and_then(|at| at.duration_since(std::time::SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());

    Some(format!(
        "{} {} {when} {:016x}",
        lock.display(),
        contents.len(),
        super::hashed(&contents)
    ))
}
