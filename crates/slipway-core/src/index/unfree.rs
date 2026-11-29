//! Which names NixOS wants allowed before it will build software that
//! isn't free software.
//!
//! NixOS checks licences against the name of each piece of software it
//! builds, not against the name it was asked for, and the two aren't always
//! the same: allowing `steam` isn't enough, because the part carrying the
//! licence calls itself `steam-unwrapped`. Nothing in the package's
//! description says so, so Slipway finds out the only way there is — it
//! asks Nix to work the package out with a list of allowed names, and reads
//! the name out of the refusal if there is one. A few rounds of that and
//! the list is complete.
//!
//! The alternative was to allow one name and let the rebuild fail on the
//! next, which would mean a user saying yes, waiting, and being asked
//! again. A few seconds here saves that.

use std::collections::BTreeSet;

use anyhow::Result;

use crate::{
    index::{Dialect, Named, Package},
    nix::{cli, explain},
};

/// How many times to ask. Each round is one evaluation of one package, so
/// this is a few seconds at worst; software that needs more than four names
/// allowed is rare enough to be worth saying so rather than grinding on.
const ROUNDS: usize = 4;

/// Somewhere Slipway can find out which names a package needs allowed.
pub trait Licences {
    /// Every name that has to be allowed before `package` will build,
    /// including any of `already` that it still needs.
    fn names_to_allow(
        &self,
        package: &Package,
        already: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>>;
}

/// Asking the `nix` on this computer.
#[derive(Debug, Clone)]
pub struct AskNix<'a> {
    nixpkgs: &'a Named,
    dialect: Dialect,
}

impl<'a> AskNix<'a> {
    #[must_use]
    pub fn new(nixpkgs: &'a Named, dialect: Dialect) -> Self {
        Self { nixpkgs, dialect }
    }
}

impl Licences for AskNix<'_> {
    fn names_to_allow(
        &self,
        package: &Package,
        already: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>> {
        let mut allowed = already.clone();
        allowed.insert(
            package
                .pname
                .clone()
                .unwrap_or_else(|| package.attr.as_str().to_owned()),
        );

        for _ in 0..ROUNDS {
            match refused(self.nixpkgs, self.dialect, package, &allowed) {
                // Nix worked the package out, so the list is enough.
                None => break,
                Some(name) if allowed.contains(&name) => break,
                Some(name) => {
                    allowed.insert(name);
                }
            }
        }
        Ok(allowed)
    }
}

/// The name in Nix's refusal to work `package` out, when the reason it
/// refused was a licence.
///
/// Any other reason — a package that doesn't build, a question Nix
/// couldn't run — comes back as `None`: allowing more names wouldn't help,
/// and whatever is really wrong is what the dry build before a rebuild is
/// for.
fn refused(
    nixpkgs: &Named,
    dialect: Dialect,
    package: &Package,
    allowed: &BTreeSet<String>,
) -> Option<String> {
    let expr = question(nixpkgs, package, allowed);
    let failed = match dialect {
        Dialect::NixCommand => cli::try_run("nix", &["eval", "--impure", "--raw", "--expr", &expr]),
        Dialect::Older => cli::try_run("nix-instantiate", &["--eval", "--raw", "--expr", &expr]),
    }
    .err()?;

    // `error: Refusing to evaluate package 'steam-unwrapped-1.0.0.85' in
    // … because it has an unfree license (‘unfreeRedistributable’)`
    let said = explain::cause(&failed.output);
    if !said.contains("unfree license") {
        return None;
    }
    let named = said
        .split_once('\'')
        .and_then(|(_, rest)| rest.split_once('\''))?
        .0;
    Some(explain::without_version(named).to_owned())
}

/// Asks Nix to work `package` out with only `allowed` let through, which
/// either works or says which name stopped it.
fn question(nixpkgs: &Named, package: &Package, allowed: &BTreeSet<String>) -> String {
    // A package name is letters, numbers, `-`, `_` and `.`, so its parts
    // need no escaping as Nix strings.
    let path = package
        .attr
        .as_str()
        .split('.')
        .map(|part| format!("\"{part}\""))
        .collect::<Vec<_>>()
        .join(".");
    let names = allowed
        .iter()
        .map(|name| format!("\n      \"{name}\""))
        .collect::<String>();

    format!(
        r#"let
  nixpkgs = {};
  lib = import (nixpkgs + "/lib");
  pkgs = import nixpkgs {{
    system = builtins.currentSystem;
    config.allowUnfreePredicate =
      package:
      builtins.elem (lib.getName package) [{names}
      ];
  }};
in
pkgs.{path}.drvPath
"#,
        nixpkgs.path.display()
    )
}
