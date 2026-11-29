//! The shape the list is written in, which is both what Nix answers and
//! what the cache keeps. One shape rather than two: the questions in
//! [`super::build`] are Slipway's own, so they are asked in the form the
//! cache wants to store.
//!
//! These are the only types in the crate with serde on them. The list is a
//! machine's file, thirty thousand entries long, read on the way to
//! answering a question in under a second, and nobody edits it by hand —
//! so it is worth deriving. The state file next door is the opposite on
//! every count, and is still written out field by field.
//!
//! Everything here is what Nix said, not what Slipway trusts. Names are
//! turned into [`PackageName`] and [`AttrPath`] on the way in, and an entry
//! whose name Slipway couldn't write is left out rather than mangled.

use std::{path::PathBuf, str::FromStr as _, time::SystemTime};

use serde::{Deserialize, Serialize};

use crate::{
    config::{AttrPath, Channel},
    index::{About, Key, KeyedBy, Named, OptionDoc, Package},
    package::PackageName,
};

/// One package, as asked for and as kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WirePackage {
    pub attr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub unfree: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub broken: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_program: Option<String>,
    /// Worked out by Slipway, not by Nix, and kept so that reading the list
    /// back doesn't mean working it out again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<String>,
}

impl WirePackage {
    /// The package this describes, or `None` when its name isn't one
    /// Slipway could write back out.
    pub fn read(self) -> Option<Package> {
        Some(Package {
            attr: PackageName::from_str(&self.attr).ok()?,
            pname: self.pname,
            version: self.version,
            description: self.description,
            homepage: self.homepage,
            license: self.license,
            unfree: self.unfree,
            broken: self.broken,
            main_program: self.main_program,
            modules: self
                .modules
                .iter()
                .filter_map(|module| AttrPath::from_str(module).ok())
                .collect(),
        })
    }

    pub fn of(package: &Package) -> Self {
        Self {
            attr: package.attr.to_string(),
            pname: package.pname.clone(),
            version: package.version.clone(),
            description: package.description.clone(),
            homepage: package.homepage.clone(),
            license: package.license.clone(),
            unfree: package.unfree,
            broken: package.broken,
            main_program: package.main_program.clone(),
            modules: package.modules.iter().map(AttrPath::to_string).collect(),
        }
    }
}

/// One NixOS setting, as nixpkgs documents it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireOption {
    pub name: String,
    #[serde(rename = "type")]
    pub type_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declarations: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
}

impl WireOption {
    /// The setting this describes, or `None` when nixpkgs names it in a way
    /// Slipway can't write — a quoted part, such as
    /// `boot.kernel.sysctl."net.core.rmem_max"`, would come back as a
    /// different setting if Slipway split it on the dots.
    pub fn read(self) -> Option<OptionDoc> {
        if self.name.contains('"') {
            return None;
        }
        Some(OptionDoc {
            path: AttrPath::from_str(&self.name).ok()?,
            type_text: self.type_text,
            description: self.description,
            default_text: self.default,
            example_text: self.example,
            declared_in: self.declarations,
            read_only: self.read_only,
        })
    }

    pub fn of(option: &OptionDoc) -> Self {
        Self {
            name: option.path.to_string(),
            type_text: option.type_text.clone(),
            description: option.description.clone(),
            default: option.default_text.clone(),
            example: option.example_text.clone(),
            declarations: option.declared_in.clone(),
            read_only: option.read_only,
        }
    }
}

/// The software half of the list as it sits on disk: the packages, and
/// every setting NixOS has that turns something on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireCatalogue {
    pub packages: Vec<WirePackage>,
    pub modules: Vec<String>,
}

/// What a list says about itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireAbout {
    pub format: u64,
    pub key: String,
    pub keyed_by: String,
    pub channel: String,
    pub nixpkgs: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Seconds since the epoch, which is as much as anyone needs of when.
    pub built: u64,
    pub built_by: String,
    pub packages: usize,
    pub options: usize,
    #[serde(default)]
    pub skipped: usize,
}

impl WireAbout {
    pub fn read(self) -> Option<About> {
        Some(About {
            format: self.format,
            key: Key::new(self.key),
            keyed_by: keyed_by(&self.keyed_by)?,
            channel: Channel::from_str(&self.channel).ok()?,
            nixpkgs: PathBuf::from(self.nixpkgs),
            revision: self.revision,
            built: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(self.built),
            built_by: self.built_by,
            packages: self.packages,
            options: self.options,
            skipped: self.skipped,
        })
    }

    pub fn of(about: &About) -> Self {
        Self {
            format: about.format,
            key: about.key.as_str().to_owned(),
            keyed_by: keyed_by_name(about.keyed_by).to_owned(),
            channel: about.channel.to_string(),
            nixpkgs: about.nixpkgs.display().to_string(),
            revision: about.revision.clone(),
            built: about
                .built
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
            built_by: about.built_by.clone(),
            packages: about.packages,
            options: about.options,
            skipped: about.skipped,
        }
    }
}

/// Which package set Slipway found last time it looked, so that looking
/// again — which costs an evaluation on a system built from a flake — can
/// be skipped while nothing has changed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireNamed {
    pub stamp: String,
    pub path: String,
    pub key: String,
    pub keyed_by: String,
    pub channel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

impl WireNamed {
    pub fn read(self) -> Option<Named> {
        Some(Named {
            path: PathBuf::from(self.path),
            key: Key::new(self.key),
            keyed_by: keyed_by(&self.keyed_by)?,
            channel: Channel::from_str(&self.channel).ok()?,
            revision: self.revision,
        })
    }

    pub fn of(stamp: &str, named: &Named) -> Self {
        Self {
            stamp: stamp.to_owned(),
            path: named.path.display().to_string(),
            key: named.key.as_str().to_owned(),
            keyed_by: keyed_by_name(named.keyed_by).to_owned(),
            channel: named.channel.to_string(),
            revision: named.revision.clone(),
        }
    }
}

fn keyed_by(name: &str) -> Option<KeyedBy> {
    match name {
        "contents" => Some(KeyedBy::Contents),
        "path-and-time" => Some(KeyedBy::PathAndTime),
        _ => None,
    }
}

fn keyed_by_name(keyed_by: KeyedBy) -> &'static str {
    match keyed_by {
        KeyedBy::Contents => "contents",
        KeyedBy::PathAndTime => "path-and-time",
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde asks for this shape"
)]
fn is_false(value: &bool) -> bool {
    !*value
}
