//! What Slipway has been asked to look after on this computer.
//!
//! The list lives beside the Nix it generates, in the managed folder, so a
//! configuration kept in git carries it along and a reinstall finds it
//! again. It is written by Slipway and read by nothing else, so it is the
//! one file here that isn't Nix.
//!
//! It holds the user's choices and nothing worked out from them. In
//! particular the settings NixOS turns on, and the names of software that
//! isn't free, are written down here rather than looked up in Slipway's
//! list of software when the Nix is generated: [`crate::managed::check`]
//! re-generates that Nix and compares it, so generating it must not depend
//! on a list that may not have been built yet.
//!
//! Unlike that list, this file is small, meant to be readable, and not
//! something Slipway could work out again — so it is written out field by
//! field, with a version it refuses to guess at.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

use crate::{
    config::{AttrPath, Config, NixValue},
    package::PackageName,
    system::System,
};

/// The file Slipway keeps its choices in, inside the managed folder.
pub const STATE_FILE: &str = "state.json";

/// The layout of [`STATE_FILE`]. Slipway refuses a file written by a newer
/// version rather than guessing what it means.
///
/// Version 2 added the settings Slipway turns on and the names of software
/// allowed despite not being free. A version 1 file still reads: it simply
/// has neither, which is what an older Slipway could express.
const VERSION: u64 = 2;

/// The choices Slipway is keeping for one computer.
///
/// This is only what the user asked for. Everything else a config needs —
/// which channel, which kind of files to write — comes from the machine, so
/// moving the state to another computer keeps the packages and picks up
/// that computer's channel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// Packages the user asked Slipway for, by name.
    pub packages: BTreeSet<PackageName>,
    /// Settings of NixOS's own that Slipway has turned on, such as
    /// `programs.steam`, and what has been set on each.
    pub modules: BTreeMap<AttrPath, ModuleChoice>,
    /// Software the user has allowed even though it isn't free software:
    /// what was asked for, and the names NixOS has to be told about to
    /// build it. The two differ more often than you would think — allowing
    /// `steam` means allowing `steam-unwrapped` too — and keeping them
    /// together is what lets `slipway remove steam` take the allowance away
    /// with the software.
    pub unfree: BTreeMap<PackageName, BTreeSet<String>>,
}

/// One of NixOS's settings that Slipway has turned on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModuleChoice {
    /// The package this was turned on for, when it was turned on in place
    /// of installing one. `slipway remove firefox` can then take away
    /// `programs.firefox` without the user having to know that is what it
    /// became.
    pub installs: Option<PackageName>,
    /// What Slipway has set on it besides turning it on.
    pub options: BTreeMap<String, NixValue>,
}

impl State {
    /// Where the state file sits inside the managed folder `dir`.
    #[must_use]
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(STATE_FILE)
    }

    /// Reads the state kept in `dir`, treating a missing file as a fresh
    /// start: a folder Slipway has only just written has no choices in it
    /// yet.
    pub fn load(dir: &Path) -> Result<Self> {
        let path = Self::path(dir);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => {
                return Err(err).with_context(|| format!("couldn't read {}", path.display()));
            }
        };

        let saved: serde_json::Value = serde_json::from_str(&text).with_context(|| {
            format!(
                "{} isn't readable any more; Slipway writes it, so something else has changed it",
                path.display()
            )
        })?;

        let version = saved["version"].as_u64().with_context(|| {
            format!(
                "{} doesn't say which version of Slipway wrote it",
                path.display()
            )
        })?;
        if version > VERSION {
            bail!(
                "{} was written by a newer version of Slipway; update Slipway to read it",
                path.display()
            );
        }

        let listed = saved["packages"]
            .as_array()
            .with_context(|| format!("{} has no list of packages in it", path.display()))?;
        let mut packages = BTreeSet::new();
        for entry in listed {
            let name = entry
                .as_str()
                .with_context(|| format!("{} lists a package that isn't a name", path.display()))?;
            let package = name.parse::<PackageName>().with_context(|| {
                format!(
                    "{} lists `{name}`, which isn't a package name",
                    path.display()
                )
            })?;
            packages.insert(package);
        }

        Ok(Self {
            packages,
            modules: modules_in(&saved, &path)?,
            unfree: unfree_in(&saved, &path)?,
        })
    }

    /// Writes the state into `dir`, replacing the file in one step so it is
    /// never left half-written.
    pub fn save(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir).with_context(|| format!("couldn't create {}", dir.display()))?;

        let path = Self::path(dir);
        let contents = format!(
            "{:#}\n",
            json!({
                "version": VERSION,
                "packages": self
                    .packages
                    .iter()
                    .map(PackageName::as_str)
                    .collect::<Vec<_>>(),
                "modules": self
                    .modules
                    .iter()
                    .map(|(path, choice)| (path.to_string(), choice.as_json()))
                    .collect::<serde_json::Map<_, _>>(),
                "unfree": self
                    .unfree
                    .iter()
                    .map(|(package, names)| (package.to_string(), json!(names)))
                    .collect::<serde_json::Map<_, _>>(),
            })
        );

        let temp = dir.join(format!(".{STATE_FILE}.tmp"));
        fs::write(&temp, &contents)
            .with_context(|| format!("couldn't write {}", temp.display()))?;
        fs::rename(&temp, &path).with_context(|| format!("couldn't replace {}", path.display()))?;
        Ok(())
    }

    /// The config this state describes on `system`: the state says what the
    /// user chose, the system says which channel it comes from and which
    /// files to write.
    #[must_use]
    pub fn config(&self, system: &System) -> Config {
        let mut config = Config::new(system.channel.clone(), system.output_mode());
        config.packages = self.packages.clone();
        config.allow_unfree = self.unfree.values().flatten().cloned().collect();

        for (path, choice) in &self.modules {
            let module = config.enable_module_for(path.clone(), choice.installs.clone());
            for (name, value) in &choice.options {
                // Anything in the file was accepted when it was set; a
                // name that isn't a name any more would have to have been
                // edited in by hand, and the generated Nix is no place to
                // report that.
                let _ = module.set(name.clone(), value.clone());
            }
        }
        config
    }
}

impl ModuleChoice {
    fn as_json(&self) -> Value {
        let mut out = serde_json::Map::new();
        if let Some(installs) = &self.installs {
            out.insert("for".to_owned(), json!(installs.as_str()));
        }
        out.insert(
            "options".to_owned(),
            Value::Object(
                self.options
                    .iter()
                    .map(|(name, value)| (name.clone(), as_json(value)))
                    .collect(),
            ),
        );
        Value::Object(out)
    }
}

/// The settings a state file says Slipway has turned on. A file from
/// version 1 has none, which is not the same as a file whose list of them
/// is broken.
fn modules_in(saved: &Value, path: &Path) -> Result<BTreeMap<AttrPath, ModuleChoice>> {
    let Some(listed) = saved.get("modules") else {
        return Ok(BTreeMap::new());
    };
    let listed = listed.as_object().with_context(|| {
        format!(
            "{} has something other than a list of settings in it",
            path.display()
        )
    })?;

    let mut modules = BTreeMap::new();
    for (name, choice) in listed {
        let module = name.parse::<AttrPath>().with_context(|| {
            format!(
                "{} turns on `{name}`, which isn't the name of a setting",
                path.display()
            )
        })?;

        let installs = match choice.get("for") {
            None | Some(Value::Null) => None,
            Some(installs) => Some(
                installs
                    .as_str()
                    .with_context(|| {
                        format!(
                            "{} says `{name}` installs something unnameable",
                            path.display()
                        )
                    })?
                    .parse::<PackageName>()
                    .with_context(|| {
                        format!(
                            "{} says `{name}` installs something unnameable",
                            path.display()
                        )
                    })?,
            ),
        };

        let mut options = BTreeMap::new();
        if let Some(set) = choice.get("options") {
            let set = set.as_object().with_context(|| {
                format!(
                    "{} has something other than settings under `{name}`",
                    path.display()
                )
            })?;
            for (option, value) in set {
                options.insert(
                    option.clone(),
                    from_json(value).with_context(|| {
                        format!(
                            "{} sets `{name}.{option}` to something Slipway can't write",
                            path.display()
                        )
                    })?,
                );
            }
        }

        modules.insert(module, ModuleChoice { installs, options });
    }
    Ok(modules)
}

/// The software the user has allowed despite its licence, and the names
/// NixOS wants told about for each.
fn unfree_in(saved: &Value, path: &Path) -> Result<BTreeMap<PackageName, BTreeSet<String>>> {
    let Some(listed) = saved.get("unfree") else {
        return Ok(BTreeMap::new());
    };
    let listed = listed.as_object().with_context(|| {
        format!(
            "{} has something other than allowed software in it",
            path.display()
        )
    })?;

    let unnameable = || format!("{} allows something that isn't a name", path.display());
    listed
        .iter()
        .map(|(package, names)| {
            let package = package.parse::<PackageName>().with_context(unnameable)?;
            let names = names
                .as_array()
                .with_context(unnameable)?
                .iter()
                .map(|name| name.as_str().map(str::to_owned).with_context(unnameable))
                .collect::<Result<BTreeSet<_>>>()?;
            Ok((package, names))
        })
        .collect()
}

/// A value as the state file keeps it. Every kind of value Slipway can
/// write to Nix is a kind of JSON value, so this is the whole mapping and
/// nothing is lost either way.
fn as_json(value: &NixValue) -> Value {
    match value {
        NixValue::Null => Value::Null,
        NixValue::Bool(value) => json!(value),
        NixValue::Int(value) => json!(value),
        NixValue::String(value) => json!(value),
        NixValue::List(values) => Value::Array(values.iter().map(as_json).collect()),
        NixValue::Attrs(values) => Value::Object(
            values
                .iter()
                .map(|(name, value)| (name.clone(), as_json(value)))
                .collect(),
        ),
    }
}

fn from_json(value: &Value) -> Result<NixValue> {
    Ok(match value {
        Value::Null => NixValue::Null,
        Value::Bool(value) => NixValue::Bool(*value),
        Value::Number(number) => NixValue::Int(
            number
                .as_i64()
                .context("Slipway writes whole numbers, and this isn't one")?,
        ),
        Value::String(value) => NixValue::String(value.clone()),
        Value::Array(values) => {
            NixValue::List(values.iter().map(from_json).collect::<Result<Vec<_>>>()?)
        }
        Value::Object(values) => NixValue::Attrs(
            values
                .iter()
                .map(|(name, value)| Ok((name.clone(), from_json(value)?)))
                .collect::<Result<BTreeMap<_, _>>>()?,
        ),
    })
}
