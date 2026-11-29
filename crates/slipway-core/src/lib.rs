//! Everything slipway does lives here, so the CLI, TUI and GUI are thin
//! front-ends over the same logic. Nothing in this crate prints.

use std::{env, fs, io, path::PathBuf};

use anyhow::{Context as _, Result};

pub mod config;
pub mod index;
pub mod managed;
pub mod nix;
pub mod package;
pub mod state;
pub mod system;
pub mod wire;

use index::{About, Catalogue, Options, Progress, Source as _, WhenMissing};
use managed::{Change, Report};
use package::PackageName;
use system::System;

pub fn config_dir() -> io::Result<PathBuf> {
    let home = env::var_os("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(PathBuf::from(home).join(".config/slipway"))
}

/// Where slipway keeps what it can work out again: the list of software
/// read out of this computer's package set.
///
/// Unlike [`config_dir`] this follows `XDG_CACHE_HOME`, because a cache is
/// exactly the kind of thing people point elsewhere. The settings folder
/// stays where it has always been; moving it would move it out from under
/// anyone already using it.
pub fn cache_dir() -> io::Result<PathBuf> {
    index::store::user_cache_dir()
}

/// Creates slipway's config directory if needed and returns its path.
pub fn init_config_dir() -> Result<PathBuf> {
    let config_directory = config_dir().context("couldn't find your home folder")?;
    fs::create_dir_all(&config_directory)
        .with_context(|| format!("couldn't create {}", config_directory.display()))?;
    Ok(config_directory)
}

/// The Nix versions slipway can see; they need not agree.
pub struct NixVersions {
    /// The `nix` command on `PATH`.
    pub on_path: Result<String>,
    /// The Nix daemon/store this machine uses.
    pub store: Result<String>,
}

#[must_use]
pub fn detect() -> NixVersions {
    NixVersions {
        on_path: nix::cli::nix_cli_version(),
        store: nix::cli::store_version(),
    }
}

/// Works out which NixOS this is, where its system configuration lives and
/// which Nix features are on. `config` points at the configuration when it
/// isn't in the usual place.
///
/// Fails with [`system::NotNixos`] when this computer isn't running NixOS.
pub fn detect_system(config: Option<PathBuf>) -> Result<system::System> {
    system::Probe::new(config).system()
}

/// Plans the one edit that connects the system configuration to Slipway's
/// managed folder, or `None` if it's already connected.
///
/// Fails with [`wire::CantWire`] when the configuration is too unusual to
/// edit safely.
pub fn plan_connection(system: &System) -> Result<Option<wire::Wiring>> {
    wire::plan(&system.config, &managed_dir(system))
}

/// Writes Slipway's managed folder if it's missing, then makes the planned
/// edit.
pub fn connect(system: &System, wiring: Option<&wire::Wiring>) -> Result<()> {
    wire::connect(system, &managed_dir(system), wiring)
}

/// Works out what adding `request` would come to: as a package, or by
/// turning on NixOS's own setting for it, and whether saying yes means
/// allowing software that isn't free.
///
/// Nothing is written. [`apply_add`] makes the change, once whoever is
/// asking has shown the plan and had any question in it answered.
///
/// Fails in plain language when the name isn't a package the computer's
/// channel has, suggesting near misses where it can.
pub fn plan_add(
    system: &System,
    request: &PackageName,
    prefer: &managed::Prefer,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> Result<managed::AddPlan> {
    let dir = managed_dir(system);
    managed::require_in_use(&dir, system)?;

    let (target, cache) = package_list(system)?;
    let source = index::build::Nix::new(system, &target, &cache);

    // A list of software is worth having here but not worth failing for:
    // what decides whether a name is a package is Nix, asked directly.
    let catalogue = index::catalogue(&source, &cache, when_missing, progress);
    let catalogue = match (catalogue, when_missing) {
        (Ok(catalogue), _) => Some(catalogue),
        (Err(_), WhenMissing::Refuse) => None,
        (Err(err), WhenMissing::Build) => return Err(err),
    };
    let nixpkgs = source.nixpkgs().ok();
    let licences = nixpkgs
        .as_ref()
        .map(|nixpkgs| index::unfree::AskNix::new(nixpkgs, index::Dialect::for_target(&target)));

    managed::plan_add(
        &dir,
        system,
        &managed::Knowledge {
            available: &target,
            catalogue: catalogue.as_ref(),
            licences: licences.as_ref().map(|ask| ask as &dyn index::Licences),
        },
        request,
        prefer,
    )
}

/// Makes the change a plan describes, and writes the Nix that installs it.
pub fn apply_add(system: &System, plan: &managed::AddPlan) -> Result<Change> {
    managed::apply_add(&managed_dir(system), system, plan)
}

/// Takes something off the ones Slipway looks after, then writes the Nix
/// without it. `name` is whatever [`list`] shows.
pub fn remove(system: &System, name: &str) -> Result<Change> {
    managed::remove(&managed_dir(system), system, name)
}

/// Everything Slipway looks after on this computer. Software the user's
/// own configuration installs isn't Slipway's to list.
pub fn list(system: &System) -> Result<Vec<managed::Looked>> {
    managed::looked_after(&managed_dir(system), system)
}

/// The settings of `module` that Slipway could set, and what each is for.
///
/// `everything` includes the settings of modules inside it, such as
/// `programs.git.lfs`, which are usually their own concern.
pub fn settings_of(
    system: &System,
    module: &config::AttrPath,
    everything: bool,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<index::OptionDoc>> {
    let options = options(system, when_missing, progress)?;
    let under = options.under(module);

    if under.is_empty() {
        anyhow::bail!(
            "NixOS has no settings called `{module}.…`; {} lists the ones it has",
            index::doc_url(module)
        );
    }

    Ok(under
        .iter()
        .filter(|option| {
            let mine = options
                .enclosing_module(&option.path)
                .is_some_and(|(owner, _)| owner == *module);
            everything || mine
        })
        .cloned()
        .collect())
}

/// Sets one of NixOS's settings, turning on whatever it belongs to.
pub fn set_option(
    system: &System,
    option: &config::AttrPath,
    words: &[String],
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> Result<managed::Setting> {
    let dir = managed_dir(system);
    managed::require_in_use(&dir, system)?;
    let options = options(system, when_missing, progress)?;
    managed::set(&dir, system, &options, option, words)
}

/// Puts one back to what NixOS does by default.
pub fn unset_option(
    system: &System,
    option: &config::AttrPath,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> Result<Change> {
    let dir = managed_dir(system);
    managed::require_in_use(&dir, system)?;
    let options = options(system, when_missing, progress)?;
    managed::unset(&dir, system, &options, option)
}

/// Allows software that isn't free software to be built, by name.
pub fn allow(system: &System, package: &PackageName) -> Result<Change> {
    managed::allow(
        &managed_dir(system),
        system,
        package,
        std::collections::BTreeSet::from([package.as_str().to_owned()]),
    )
}

/// Stops allowing it.
pub fn disallow(system: &System, name: &str) -> Result<Change> {
    managed::disallow(&managed_dir(system), system, name)
}

/// Checks Nix can read the user's whole system setup, building nothing,
/// and hands back what it came to.
///
/// [`check`] asks this and [`dry_build`] together, which is cheaper than
/// asking for them one at a time: each call works out afresh how to ask.
pub fn evaluate(system: &System) -> Result<nix::eval::Evaluated, nix::eval::Failure> {
    nix::eval::Target::for_system(system)?.evaluate()
}

/// Works out everything the system would build, building none of it, and
/// hands back what a rebuild would do.
pub fn dry_build(system: &System) -> Result<nix::eval::Planned, nix::eval::Failure> {
    nix::eval::Target::for_system(system)?.dry_build()
}

/// The software this computer can install, with what each piece is for.
///
/// Going through it takes about twenty-five seconds the first time and is
/// then kept until the channel changes, so `progress` is how a front-end
/// says what is happening meanwhile. `when_missing` decides whether a
/// computer with no list yet waits for one or is told there is none.
pub fn catalogue(
    system: &System,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> Result<Catalogue> {
    let (target, cache) = package_list(system)?;
    let source = index::build::Nix::new(system, &target, &cache);
    index::catalogue(&source, &cache, when_missing, progress)
}

/// The settings NixOS has, as NixOS documents them.
pub fn options(
    system: &System,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> Result<Options> {
    let (target, cache) = package_list(system)?;
    let source = index::build::Nix::new(system, &target, &cache);
    index::options(&source, &cache, when_missing, progress)
}

/// Goes through the software again from scratch, whether or not Slipway has
/// already.
pub fn rebuild_index(system: &System, progress: &mut dyn FnMut(Progress)) -> Result<About> {
    let (target, cache) = package_list(system)?;
    let source = index::build::Nix::new(system, &target, &cache);
    index::rebuild(&source, &cache, progress)
}

/// What Slipway has already gone through for this computer, if anything.
pub fn index_status(system: &System) -> Result<Option<About>> {
    let (target, cache) = package_list(system)?;
    let source = index::build::Nix::new(system, &target, &cache);
    index::status(&source, &cache)
}

/// Where Slipway keeps its list of software, and how to ask Nix for it.
fn package_list(system: &System) -> Result<(nix::eval::Target, index::Cache)> {
    Ok((
        nix::eval::Target::for_system(system)?,
        index::Cache::for_user()?,
    ))
}

/// Looks over the whole setup, changing none of it.
#[must_use]
pub fn check(system: &System) -> Report {
    managed::check(&managed_dir(system), system)
}

/// Slipway's folder on this computer, beside the system configuration it
/// found.
fn managed_dir(system: &System) -> PathBuf {
    config::managed_dir(&system.config.dir)
}
