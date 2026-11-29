//! The software and settings this computer's package set has, kept as a
//! list Slipway can read in a moment.
//!
//! Slipway asks Nix what there is once, keeps the answer in a cache folder,
//! and reads it from there afterwards. Asking takes about twenty-five
//! seconds; reading takes a moment, works with the network unplugged, and
//! is what makes searching worth offering at all. `docs/package-index.md`
//! records what the alternatives cost and why this is the one.
//!
//! Nothing here is the last word on what exists. Overlays and the
//! collections inside the package set (`python3Packages` and friends) are
//! not listed, so a name missing from the list may still be a package. The
//! list is how a person *finds* software; [`crate::package::PackageSet`]
//! stays the gate that is asked just before anything is written.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::{
    config::{AttrPath, Channel},
    package::PackageName,
};

mod wire;

pub mod build;
pub mod kind;
pub mod nixpkgs;
pub mod search;
pub mod store;
pub mod unfree;

pub use kind::OptionType;
pub use nixpkgs::Dialect;
pub use search::Hit;
pub use store::Cache;
pub use unfree::Licences;

/// The layout of the cache. Slipway rebuilds a list written by a newer
/// version rather than guessing what it means: unlike the state file, this
/// one can always be thrown away.
pub const FORMAT: u64 = 1;

/// Where NixOS's own settings are documented. Slipway links here rather
/// than copying the documentation, so the link is always as current as the
/// user's browser.
const OPTIONS_DOCS: &str = "https://search.nixos.org/options?query=";

/// Where packages are documented.
const PACKAGES_DOCS: &str = "https://search.nixos.org/packages?query=";

/// One piece of software in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The name Slipway installs it by, as in `slipway add firefox`.
    pub attr: PackageName,
    /// What the package calls itself, which is what NixOS checks a licence
    /// against and so what an allow-list has to name.
    pub pname: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    /// The licence's short name, such as `mpl20` or `unfree`.
    pub license: Option<String>,
    /// Whether this isn't free software, which NixOS refuses to build
    /// unless it has been told to allow it.
    pub unfree: bool,
    /// Whether nixpkgs marks it as broken, meaning it is known not to build.
    pub broken: bool,
    /// The command it installs, when it says.
    pub main_program: Option<String>,
    /// Settings NixOS has that look like they set this package up, best
    /// first. Worked out by [`Index::from_parts`].
    pub modules: Vec<AttrPath>,
}

impl Package {
    /// The setting Slipway would turn on for this package, if NixOS has one.
    #[must_use]
    pub fn module(&self) -> Option<&AttrPath> {
        self.modules.first()
    }

    /// Where this package is documented.
    #[must_use]
    pub fn doc_url(&self) -> String {
        format!("{PACKAGES_DOCS}{}", self.attr)
    }

    /// The first sentence of its description, for a one-line listing.
    #[must_use]
    pub fn summary(&self) -> Option<&str> {
        self.description.as_deref().map(first_sentence)
    }
}

/// One setting NixOS has, as NixOS documents it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionDoc {
    pub path: AttrPath,
    /// The kind of value it takes, in nixpkgs' own words, such as `boolean`
    /// or `16 bit unsigned integer; between 0 and 65535 (both inclusive)`.
    /// Kept as written: [`crate::index::kind`] reads it, and anything it
    /// doesn't recognise is still worth showing a person.
    pub type_text: String,
    pub description: Option<String>,
    /// What NixOS uses when nobody sets it, written as Nix.
    pub default_text: Option<String>,
    pub example_text: Option<String>,
    /// The files in nixpkgs that declare it, with the store path trimmed
    /// off, such as `nixos/modules/programs/steam.nix`.
    pub declared_in: Vec<String>,
    /// Whether NixOS works this out itself and won't be told otherwise.
    pub read_only: bool,
}

impl OptionDoc {
    /// Where this setting is documented.
    #[must_use]
    pub fn doc_url(&self) -> String {
        doc_url(&self.path)
    }

    /// The first sentence of its description, for a one-line listing.
    #[must_use]
    pub fn summary(&self) -> Option<&str> {
        self.description.as_deref().map(first_sentence)
    }
}

/// Where a NixOS setting is documented. One place, so the generated Nix,
/// the listings and every refusal all point at the same page.
#[must_use]
pub fn doc_url(path: &AttrPath) -> String {
    format!("{OPTIONS_DOCS}{path}")
}

/// The first sentence of `text`, which is as much of a description as a
/// line of a listing has room for. A description that runs onto a second
/// line without finishing its sentence stops at the line break: a listing
/// has one line per thing listed.
fn first_sentence(text: &str) -> &str {
    let text = text.split('\n').next().unwrap_or(text);
    let end = text
        .char_indices()
        .find(|&(at, c)| {
            c == '.'
                && text[at + 1..]
                    .chars()
                    .next()
                    .is_none_or(|next| next.is_whitespace())
        })
        .map_or(text.len(), |(at, _)| at);
    text[..end].trim()
}

/// How Slipway tells one copy of a package set from another, so a list
/// built from one is never read as the other's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key(String);

impl Key {
    pub(crate) fn new(name: String) -> Self {
        Self(name)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether a [`Key`] is one Slipway can trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyedBy {
    /// The package set is in the Nix store, whose names are made from the
    /// contents: a different package set is always a different name, so a
    /// list under this key is either right or missing.
    Contents,
    /// It isn't in the store — someone is pointing `nixpkgs` at a working
    /// copy — so the best Slipway has is where it is and when it last
    /// changed. Edits that keep the timestamp go unnoticed, which is why
    /// this is said out loud rather than relied on.
    PathAndTime,
}

/// What a list is, where it came from and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub format: u64,
    pub key: Key,
    pub keyed_by: KeyedBy,
    pub channel: Channel,
    /// The package set this was read from.
    pub nixpkgs: PathBuf,
    /// Which revision of it, when the system's lock file names one.
    pub revision: Option<String>,
    pub built: SystemTime,
    /// The version of Slipway that built it.
    pub built_by: String,
    pub packages: usize,
    pub options: usize,
    /// Settings nixpkgs documents under a name Slipway can't write, such as
    /// `boot.kernel.sysctl."net.core.rmem_max"`. There are a few dozen, all
    /// of them examples inside a larger group of settings, and leaving them
    /// out is better than writing a name that means something else.
    pub skipped: usize,
}

impl About {
    /// Whether this list might be out of date without Slipway being able to
    /// tell, which is worth saying to whoever reads it.
    #[must_use]
    pub fn might_be_stale(&self) -> bool {
        self.keyed_by == KeyedBy::PathAndTime
    }
}

/// The software in the list, plus the settings that turn something on.
///
/// This is what searching and adding need, and it is kept apart from the
/// settings themselves because there are four times as many of those: a
/// search shouldn't pay to read what it never looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalogue {
    about: About,
    /// Sorted by name, so a name is found by halving.
    packages: Vec<Package>,
    /// Every `programs.<x>` and `services.<x>` NixOS can turn on, sorted.
    modules: Vec<AttrPath>,
}

impl Catalogue {
    pub(super) fn new(about: About, packages: Vec<Package>, modules: Vec<AttrPath>) -> Self {
        Self {
            about,
            packages,
            modules,
        }
    }

    #[must_use]
    pub fn about(&self) -> &About {
        &self.about
    }

    #[must_use]
    pub fn packages(&self) -> &[Package] {
        &self.packages
    }

    /// The package listed under `name`, if the list has one.
    #[must_use]
    pub fn package(&self, name: &PackageName) -> Option<&Package> {
        self.packages
            .binary_search_by(|package| package.attr.cmp(name))
            .ok()
            .map(|at| &self.packages[at])
    }

    /// Whether NixOS has a setting called `module` that turns something on.
    #[must_use]
    pub fn module_exists(&self, module: &AttrPath) -> bool {
        self.modules.binary_search(module).is_ok()
    }

    #[must_use]
    pub fn modules(&self) -> &[AttrPath] {
        &self.modules
    }
}

/// The settings NixOS has, as NixOS documents them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    about: About,
    /// Sorted by path, which also puts every setting of one module
    /// together.
    options: Vec<OptionDoc>,
}

impl Options {
    pub(super) fn new(about: About, options: Vec<OptionDoc>) -> Self {
        Self { about, options }
    }

    #[must_use]
    pub fn about(&self) -> &About {
        &self.about
    }

    #[must_use]
    pub fn all(&self) -> &[OptionDoc] {
        &self.options
    }

    /// The setting at `path`, if NixOS has one.
    #[must_use]
    pub fn get(&self, path: &AttrPath) -> Option<&OptionDoc> {
        self.options
            .binary_search_by(|option| option.path.cmp(path))
            .ok()
            .map(|at| &self.options[at])
    }

    /// Every setting of `module`, which is one run of the list: sorting by
    /// path puts a module's own settings straight after it and before
    /// anything else, since `services.openssh.ports` sorts below
    /// `services.openssh2` segment by segment.
    #[must_use]
    pub fn under(&self, module: &AttrPath) -> &[OptionDoc] {
        let from = self
            .options
            .partition_point(|option| option.path <= *module);
        let to = from
            + self.options[from..]
                .iter()
                .take_while(|option| is_under(&option.path, module))
                .count();
        &self.options[from..to]
    }

    /// The module `option` belongs to — the longest part of its path that
    /// NixOS can turn on — and the rest of the path, which is the name of
    /// the setting on it.
    ///
    /// `services.openssh.settings.PermitRootLogin` comes back as
    /// `services.openssh` and `settings.PermitRootLogin`.
    #[must_use]
    pub fn enclosing_module(&self, option: &AttrPath) -> Option<(AttrPath, String)> {
        let segments = option.segments();
        for split in (1..segments.len()).rev() {
            let module: AttrPath = segments[..split].join(".").parse().ok()?;
            let switch: AttrPath = format!("{module}.enable").parse().ok()?;
            if self.get(&switch).is_some() {
                return Some((module, segments[split..].join(".")));
            }
        }
        None
    }
}

/// Both halves of the list, which is what building and saving work with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub catalogue: Catalogue,
    pub options: Options,
}

impl Index {
    /// Puts a list together: sorts both halves, and works out which of
    /// NixOS's settings sets up which package.
    ///
    /// This is also how a test builds a list without going near Nix.
    #[must_use]
    pub fn from_parts(
        about: About,
        mut packages: Vec<Package>,
        mut options: Vec<OptionDoc>,
    ) -> Self {
        packages.sort_by(|a, b| a.attr.cmp(&b.attr));
        packages.dedup_by(|a, b| a.attr == b.attr);
        options.sort_by(|a, b| a.path.cmp(&b.path));
        options.dedup_by(|a, b| a.path == b.path);

        let modules = switches(&options);
        for package in &mut packages {
            package.modules = modules_for(package, &modules);
        }

        let mut names: Vec<AttrPath> = modules.into_values().flatten().collect();
        names.sort();
        names.dedup();

        let mut about = about;
        about.packages = packages.len();
        about.options = options.len();

        Self {
            catalogue: Catalogue {
                about: about.clone(),
                packages,
                modules: names,
            },
            options: Options { about, options },
        }
    }
}

/// Every `programs.<x>.enable` and `services.<x>.enable` NixOS has, keyed
/// on `<x>` so a package name can be looked up in it.
///
/// `programs.<x>` comes before `services.<x>` for the same `<x>`: turning
/// on a program means "make this available and set up what it needs", while
/// turning on a service means "run it in the background", and someone
/// asking for software by name usually wants the former. The other is kept
/// so it can be offered.
fn switches(options: &[OptionDoc]) -> BTreeMap<String, Vec<AttrPath>> {
    let mut found: BTreeMap<String, Vec<(u8, AttrPath)>> = BTreeMap::new();

    for option in options {
        let segments = option.path.segments();
        let (kind, name) = match segments {
            [kind, name, last] if last == "enable" => (kind.as_str(), name.as_str()),
            _ => continue,
        };
        let rank = match kind {
            "programs" => 0,
            "services" => 1,
            _ => continue,
        };
        let Ok(module) = format!("{kind}.{name}").parse::<AttrPath>() else {
            continue;
        };
        found
            .entry(name.to_owned())
            .or_default()
            .push((rank, module));
    }

    found
        .into_iter()
        .map(|(name, mut candidates)| {
            candidates.sort();
            (
                name,
                candidates.into_iter().map(|(_, module)| module).collect(),
            )
        })
        .collect()
}

/// Whether `path` names a setting of `module` rather than the module itself.
fn is_under(path: &AttrPath, module: &AttrPath) -> bool {
    path.segments().len() > module.segments().len()
        && path.segments().starts_with(module.segments())
}

/// The settings that look like they set `package` up.
///
/// Matching is by name: the package's own name first, then what the package
/// calls itself. That is a guess, not a fact — `programs.fuse` installs
/// nothing called fuse — which is why Slipway shows what it is about to do
/// rather than quietly swapping one for the other.
///
/// Only top-level names are considered. Nothing inside a collection such as
/// `python3Packages` has a NixOS setting of its own.
fn modules_for(package: &Package, switches: &BTreeMap<String, Vec<AttrPath>>) -> Vec<AttrPath> {
    if package.attr.as_str().contains('.') {
        return Vec::new();
    }

    let mut by_name = switches
        .get(package.attr.as_str())
        .cloned()
        .unwrap_or_default();
    if let Some(pname) = &package.pname
        && pname != package.attr.as_str()
        && let Some(also) = switches.get(pname)
    {
        by_name.extend(also.iter().cloned());
    }
    by_name.dedup();
    by_name
}

/// How far along a build is, for a front-end to show. Building the list
/// takes long enough that saying nothing would look like a hang.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// About to start, with how many questions it will take.
    Starting {
        steps: usize,
    },
    /// One question answered.
    Step {
        done: usize,
        of: usize,
        what: String,
    },
    Done {
        packages: usize,
        options: usize,
    },
}

/// What to do when there is no list yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenMissing {
    /// Build it, which takes about twenty-five seconds.
    Build,
    /// Don't: say there is none and stop. For a script that would rather
    /// fail than wait.
    Refuse,
}

/// Somewhere a list can come from: Nix on this computer, or a made-up one
/// in a test.
pub trait Source {
    /// Which package set this would read, and under what name to file it.
    /// Must be cheap: it is asked before every read to see whether the list
    /// on disk is still the right one.
    fn nixpkgs(&self) -> anyhow::Result<Named>;

    /// Reads the whole list, saying how far along it is as it goes.
    fn build(&self, progress: &mut dyn FnMut(Progress)) -> anyhow::Result<Index>;
}

/// A package set, named so a list built from it can be filed and found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub path: PathBuf,
    pub key: Key,
    pub keyed_by: KeyedBy,
    pub channel: Channel,
    pub revision: Option<String>,
}

impl Named {
    /// Names the package set at `path`, by its place in the Nix store where
    /// it has one.
    #[must_use]
    pub fn new(path: PathBuf, channel: Channel, revision: Option<String>) -> Self {
        let (key, keyed_by) = key_for(&path);
        Self {
            path,
            key,
            keyed_by,
            channel,
            revision,
        }
    }

    /// What a list read from this package set would say about itself.
    #[must_use]
    pub fn about(&self) -> About {
        About {
            format: FORMAT,
            key: self.key.clone(),
            keyed_by: self.keyed_by,
            channel: self.channel.clone(),
            nixpkgs: self.path.clone(),
            revision: self.revision.clone(),
            // Whole seconds, which is what the cache keeps: a list in
            // memory should be the same list it reads back as.
            built: whole_seconds(SystemTime::now()),
            built_by: env!("CARGO_PKG_VERSION").to_owned(),
            packages: 0,
            options: 0,
            skipped: 0,
        }
    }
}

/// `when` with any part of a second dropped.
fn whole_seconds(when: SystemTime) -> SystemTime {
    match when.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(since.as_secs()),
        Err(_) => when,
    }
}

/// What to file a list read from `path` under.
///
/// A path in the Nix store is named after its contents, so the store name
/// is the whole answer and nothing needs re-checking. Anything else is
/// filed under where it is and when it last changed, and said to be.
fn key_for(path: &Path) -> (Key, KeyedBy) {
    if let Some(name) = store_name(path) {
        return (Key(name), KeyedBy::Contents);
    }

    let when = path
        .metadata()
        .and_then(|at| at.modified())
        .ok()
        .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    let mut hash = hashed(path.to_string_lossy().as_bytes());
    hash ^= hashed(&when.to_le_bytes());
    (Key(format!("elsewhere-{hash:016x}")), KeyedBy::PathAndTime)
}

/// The part of a Nix store path that is made from its contents:
/// `/nix/store/7sa2x9…-source` is `7sa2x9…`.
fn store_name(path: &Path) -> Option<String> {
    let name = path.strip_prefix("/nix/store").ok()?.components().next()?;
    let name = name.as_os_str().to_str()?;
    let (hash, _) = name.split_once('-')?;
    // Store hashes are 32 characters of Nix's own base32 alphabet.
    let plausible = hash.len() == 32 && hash.chars().all(|c| c.is_ascii_alphanumeric());
    plausible.then(|| hash.to_owned())
}

/// FNV-1a, which is enough to tell two paths apart in a cache folder's name
/// and small enough not to be worth a dependency.
fn hashed(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A list to read: either the one already written down, or one just built.
enum Ready {
    Written(Key),
    Built(Box<Index>),
}

/// Makes sure there is a list to read, building it when there isn't one.
///
/// A list that was just built is handed back as it stands even if it
/// couldn't be written down, so a computer whose cache folder can't be
/// written still answers the question it was asked — it just has to build
/// the list again next time. [`rebuild`] is the command that says so out
/// loud, because somebody asking for the list to be built wants to know
/// whether it was.
fn ready(
    source: &dyn Source,
    cache: &Cache,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> anyhow::Result<Ready> {
    let named = source.nixpkgs()?;
    if cache.about(&named.key).is_some() {
        return Ok(Ready::Written(named.key));
    }

    if when_missing == WhenMissing::Refuse {
        anyhow::bail!(
            "slipway hasn't gone through the software on this computer yet; run `slipway index` to do that first"
        );
    }

    let index = source.build(progress)?;
    let _ = cache.save(&index);
    Ok(Ready::Built(Box::new(index)))
}

/// The software this computer can install.
pub fn catalogue(
    source: &dyn Source,
    cache: &Cache,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> anyhow::Result<Catalogue> {
    match ready(source, cache, when_missing, progress)? {
        Ready::Written(key) => cache.catalogue(&key).ok_or_else(unreadable),
        Ready::Built(index) => Ok(index.catalogue),
    }
}

/// The settings NixOS has on this computer.
pub fn options(
    source: &dyn Source,
    cache: &Cache,
    when_missing: WhenMissing,
    progress: &mut dyn FnMut(Progress),
) -> anyhow::Result<Options> {
    match ready(source, cache, when_missing, progress)? {
        Ready::Written(key) => cache.options(&key).ok_or_else(unreadable),
        Ready::Built(index) => Ok(index.options),
    }
}

/// Builds the list again whether or not there is one, and says what it came
/// to.
pub fn rebuild(
    source: &dyn Source,
    cache: &Cache,
    progress: &mut dyn FnMut(Progress),
) -> anyhow::Result<About> {
    let named = source.nixpkgs()?;
    cache.forget(&named.key)?;
    let index = source.build(progress)?;
    cache.save(&index)?;
    Ok(index.catalogue.about().clone())
}

/// What Slipway has already gone through for this computer, if anything.
pub fn status(source: &dyn Source, cache: &Cache) -> anyhow::Result<Option<About>> {
    Ok(cache.about(&source.nixpkgs()?.key))
}

fn unreadable() -> anyhow::Error {
    anyhow::anyhow!(
        "slipway's list of software couldn't be read back; run `slipway index --rebuild` to build it again"
    )
}
