//! Where the list is kept between runs.
//!
//! The list belongs to one copy of nixpkgs, so it is filed under that
//! copy's own name (see [`super::Key`]): a changed channel is a list
//! Slipway hasn't built yet rather than a list it has to notice is stale.
//! Only one is kept — the others can only be the wrong answer to a question
//! nobody will ask again — so the folder stays about fifteen megabytes.
//!
//! The whole folder is disposable. A file that can't be read, or one a
//! newer Slipway wrote, counts as "no list yet" and is built again; that is
//! the opposite of [`crate::state`], which refuses rather than guess,
//! because losing the state file would lose what the user asked for.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};

use crate::index::{
    About, Catalogue, Index, Key, Named, OptionDoc, Options, Package,
    wire::{WireAbout, WireCatalogue, WireNamed, WireOption, WirePackage},
};

/// Slipway's cache folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cache {
    dir: PathBuf,
}

const ABOUT: &str = "about.json";
const CATALOGUE: &str = "catalogue.json";
const OPTIONS: &str = "options.json";
const WHICH_NIXPKGS: &str = "nixpkgs.json";

impl Cache {
    /// A cache folder at `dir`, which is how a test puts one somewhere it
    /// can throw away afterwards.
    #[must_use]
    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// This user's cache folder.
    pub fn for_user() -> Result<Self> {
        Ok(Self::at(crate::cache_dir()?))
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the list built from the package set named `key` is kept,
    /// whether or not it's there.
    #[must_use]
    pub fn folder(&self, key: &Key) -> PathBuf {
        self.dir.join("index").join(key.as_str())
    }

    /// What the list filed under `key` says about itself, or `None` when
    /// there isn't one Slipway can read.
    #[must_use]
    pub fn about(&self, key: &Key) -> Option<About> {
        let about: WireAbout = self.read(&self.folder(key).join(ABOUT))?;
        if about.format > super::FORMAT {
            return None;
        }
        about.read()
    }

    /// The software in the list filed under `key`.
    #[must_use]
    pub fn catalogue(&self, key: &Key) -> Option<Catalogue> {
        let about = self.about(key)?;
        let catalogue: WireCatalogue = self.read(&self.folder(key).join(CATALOGUE))?;
        let packages: Vec<Package> = catalogue
            .packages
            .into_iter()
            .filter_map(WirePackage::read)
            .collect();
        let mut modules: Vec<_> = catalogue
            .modules
            .iter()
            .filter_map(|module| module.parse().ok())
            .collect();
        modules.sort();
        Some(Catalogue::new(about, packages, modules))
    }

    /// The NixOS settings in the list filed under `key`.
    #[must_use]
    pub fn options(&self, key: &Key) -> Option<Options> {
        let about = self.about(key)?;
        let options: Vec<WireOption> = self.read(&self.folder(key).join(OPTIONS))?;
        let mut options: Vec<OptionDoc> =
            options.into_iter().filter_map(WireOption::read).collect();
        options.sort_by(|a, b| a.path.cmp(&b.path));
        Some(Options::new(about, options))
    }

    /// Writes `index`, replacing whatever was there, and forgets every
    /// other list.
    ///
    /// The three files are written into a folder of their own and that
    /// folder is moved into place in one step, so a run that is interrupted
    /// leaves either the list that was there or the new one — never half of
    /// each.
    pub fn save(&self, index: &Index) -> Result<()> {
        let about = index.catalogue.about();
        let final_dir = self.folder(&about.key);
        let working = self
            .dir
            .join("index")
            .join(format!(".{}.tmp", about.key.as_str()));

        if working.exists() {
            fs::remove_dir_all(&working)
                .with_context(|| format!("couldn't clear {}", working.display()))?;
        }
        fs::create_dir_all(&working)
            .with_context(|| format!("couldn't create {}", working.display()))?;

        self.write(
            &working.join(ABOUT),
            &serde_json::to_value(WireAbout::of(about))?,
        )?;
        self.write(
            &working.join(CATALOGUE),
            &serde_json::to_value(WireCatalogue {
                packages: index
                    .catalogue
                    .packages()
                    .iter()
                    .map(WirePackage::of)
                    .collect(),
                modules: index
                    .catalogue
                    .modules()
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
            })?,
        )?;
        self.write(
            &working.join(OPTIONS),
            &serde_json::to_value(
                index
                    .options
                    .all()
                    .iter()
                    .map(WireOption::of)
                    .collect::<Vec<_>>(),
            )?,
        )?;

        if final_dir.exists() {
            fs::remove_dir_all(&final_dir)
                .with_context(|| format!("couldn't clear {}", final_dir.display()))?;
        }
        fs::rename(&working, &final_dir)
            .with_context(|| format!("couldn't put the list in {}", final_dir.display()))?;

        self.forget_all_but(&about.key);
        Ok(())
    }

    /// Throws the list filed under `key` away, so the next question builds
    /// it again.
    pub fn forget(&self, key: &Key) -> Result<()> {
        let folder = self.folder(key);
        match fs::remove_dir_all(&folder) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err).with_context(|| format!("couldn't remove {}", folder.display())),
        }
    }

    /// Which package set Slipway found when it last looked, if the stamp it
    /// looked under is still the same.
    ///
    /// On a system built from a flake, finding out costs Nix an evaluation
    /// of a second or more, which would be the slowest part of a search
    /// that is supposed to answer in under a second.
    #[must_use]
    pub fn remembered(&self, stamp: &str) -> Option<Named> {
        let named: WireNamed = self.read(&self.dir.join(WHICH_NIXPKGS))?;
        if named.stamp != stamp {
            return None;
        }
        named.read()
    }

    /// Remembers which package set this computer is built from, under a
    /// stamp that changes whenever the answer might have.
    pub fn remember(&self, stamp: &str, named: &Named) -> Result<()> {
        fs::create_dir_all(&self.dir)
            .with_context(|| format!("couldn't create {}", self.dir.display()))?;
        self.write(
            &self.dir.join(WHICH_NIXPKGS),
            &serde_json::to_value(WireNamed::of(stamp, named))?,
        )
    }

    /// Reads one file of the cache, treating anything unreadable as nothing
    /// at all: the cache is Slipway's own and can always be built again.
    fn read<T: serde::de::DeserializeOwned>(&self, path: &Path) -> Option<T> {
        let text = fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn write(&self, path: &Path, value: &serde_json::Value) -> Result<()> {
        let text = serde_json::to_string(value)?;
        fs::write(path, text).with_context(|| format!("couldn't write {}", path.display()))
    }

    /// Removes every list but `keep`, and any folder a previous run was
    /// interrupted part way through writing.
    fn forget_all_but(&self, keep: &Key) {
        let Ok(entries) = fs::read_dir(self.dir.join("index")) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_str() == Some(keep.as_str()) {
                continue;
            }
            // Nothing here is worth failing a build over: the cache is
            // only ever a copy of what Nix would say again.
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// This user's cache folder, which is where things Slipway can work out
/// again belong: `$XDG_CACHE_HOME/slipway`, or `~/.cache/slipway`.
pub(crate) fn user_cache_dir() -> io::Result<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_CACHE_HOME")
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg).join("slipway"));
    }
    let home = env::var_os("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(PathBuf::from(home).join(".cache/slipway"))
}
