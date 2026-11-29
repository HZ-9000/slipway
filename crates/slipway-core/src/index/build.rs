//! Reading the whole list out of this computer's package set.
//!
//! Two questions, asked of the `nix` command: one for the software, one for
//! the settings NixOS has. Both only evaluate — nothing is built, nothing
//! is downloaded, no builder is needed, and neither needs root.
//!
//! The software question is asked four times over quarters of the list.
//! One question answers in sixteen seconds but wants two gigabytes of
//! memory at its peak; four want under a gigabyte each and take twenty-one
//! seconds between them. A gigabyte is the difference between working and
//! not on a laptop with eight, and on the three-gigabyte machines the VM
//! checks boot. Asking in parts also gives something true to say while the
//! user waits. `docs/package-index.md` has the measurements and what the
//! alternatives cost.
//!
//! Two details about how the questions are asked:
//!
//! * `nix eval` needs `--impure` because the expression reads a named tree
//!   by its path. That is the point of it — Slipway is asking about one
//!   particular copy of nixpkgs, the one this computer is built from — not
//!   a way of getting at anything else.
//! * `nix-instantiate --eval --json` needs `--strict`, or it answers with
//!   `<CODE>` where a value it hasn't worked out should be.

use anyhow::{Context as _, Result};

use crate::{
    index::{
        Index, Named, Progress, Source,
        nixpkgs::{self, Dialect},
        wire::{WireOption, WirePackage},
    },
    nix::{
        cli,
        eval::{Failure, Step, Target},
    },
    system::System,
};

/// How many questions the software is read in. Four is what the
/// measurements settled on; the only thing that depends on it is how much
/// memory one `nix` costs.
const PARTS: usize = 4;

/// The list as Nix on this computer answers it.
#[derive(Debug, Clone)]
pub struct Nix<'a> {
    system: &'a System,
    target: &'a Target,
    cache: &'a super::Cache,
}

impl<'a> Nix<'a> {
    #[must_use]
    pub fn new(system: &'a System, target: &'a Target, cache: &'a super::Cache) -> Self {
        Self {
            system,
            target,
            cache,
        }
    }
}

impl Source for Nix<'_> {
    fn nixpkgs(&self) -> Result<Named> {
        nixpkgs::find(self.system, self.target, self.cache)
    }

    fn build(&self, progress: &mut dyn FnMut(Progress)) -> Result<Index> {
        let named = self.nixpkgs()?;
        let dialect = Dialect::for_target(self.target);
        let steps = PARTS + 1;
        progress(Progress::Starting { steps });

        let mut packages = Vec::new();
        for part in 0..PARTS {
            let answer = ask(dialect, &software(&named, part, PARTS))?;
            let read: Vec<WirePackage> = serde_json::from_str(&answer)
                .context("Nix didn't answer with a list of software Slipway could read")?;
            packages.extend(read.into_iter().filter_map(WirePackage::read));
            progress(Progress::Step {
                done: part + 1,
                of: steps,
                what: "software".to_owned(),
            });
        }

        let answer = ask(dialect, &settings(&named))?;
        let read: Vec<WireOption> = serde_json::from_str(&answer)
            .context("Nix didn't answer with a list of settings Slipway could read")?;
        let listed = read.len();
        let options: Vec<_> = read.into_iter().filter_map(WireOption::read).collect();
        let skipped = listed - options.len();
        progress(Progress::Step {
            done: steps,
            of: steps,
            what: "settings".to_owned(),
        });

        let mut about = named.about();
        about.skipped = skipped;
        let index = Index::from_parts(about, packages, options);
        progress(Progress::Done {
            packages: index.catalogue.about().packages,
            options: index.options.about().options,
        });
        Ok(index)
    }
}

/// Asks `expr` of whichever `nix` this machine has, and hands back what it
/// said. A refusal is a [`Failure`], so it explains itself like every other
/// thing Slipway asks Nix.
fn ask(dialect: Dialect, expr: &str) -> Result<String> {
    let run = match dialect {
        Dialect::NixCommand => cli::try_run("nix", &["eval", "--impure", "--json", "--expr", expr]),
        Dialect::Older => cli::try_run(
            "nix-instantiate",
            &["--eval", "--json", "--strict", "--expr", expr],
        ),
    };
    run.map(|output| output.stdout)
        .map_err(|failed| Failure::from(Step::Index, failed).into())
}

/// The question that reads part `part` of `parts` of the software.
#[must_use]
pub fn software(nixpkgs: &Named, part: usize, parts: usize) -> String {
    SOFTWARE
        .replace("@nixpkgs@", &nixpkgs.path.display().to_string())
        .replace("@part@", &part.to_string())
        .replace("@parts@", &parts.to_string())
}

/// The question that reads the settings NixOS has.
#[must_use]
pub fn settings(nixpkgs: &Named) -> String {
    SETTINGS.replace("@nixpkgs@", &nixpkgs.path.display().to_string())
}

/// Everything the package set holds under a name of its own, with the parts
/// of each package's description Slipway shows or decides something by.
///
/// Three things in here are load-bearing:
///
/// * `allowUnfree` has to be on. With it off, merely looking at a package
///   that isn't free software fails, so every one of them would quietly go
///   missing — the very ones Slipway has to be able to warn about.
/// * `allowAliases` has to be off, or the list fills up with old names for
///   things and Nix warns about each one.
/// * every field is read through `builtins.tryEval`, because a handful of
///   packages fail when you look at them, and one of those shouldn't cost
///   the user the other twenty-four thousand.
///
/// Only names the package set holds directly are read. The collections
/// inside it (`python3Packages` and friends) are building blocks for other
/// software rather than things a person installs, and reading them costs
/// four times as long and six times the memory for entries that would bury
/// what someone was looking for.
const SOFTWARE: &str = r#"let
  nixpkgs = @nixpkgs@;
  pkgs = import nixpkgs {
    system = builtins.currentSystem;
    config = {
      allowUnfree = true;
      allowBroken = true;
      allowAliases = false;
    };
  };
  lib = pkgs.lib;

  try =
    value:
    let
      attempt = builtins.tryEval value;
    in
    if attempt.success then attempt.value else null;
  orElse = value: fallback: if value == null then fallback else value;

  names = builtins.attrNames pkgs;
  part = builtins.length names / @parts@ + 1;
  mine = lib.sublist (@part@ * part) part names;

  shortName =
    license:
    if builtins.isString license then
      license
    else
      orElse (license.shortName or null) (license.spdxId or null);
  isFree = license: if builtins.isAttrs license then (license.free or true) else true;

  entry =
    name:
    let
      package = try (if lib.isDerivation pkgs.${name} then pkgs.${name} else null);
      meta = if package == null then { } else orElse (try package.meta) { };
      license = try (meta.license or null);
      homepage = try (meta.homepage or null);
    in
    if package == null then
      null
    else
      {
        attr = name;
        pname = try (orElse (package.pname or null) (package.name or null));
        version = try (package.version or null);
        description = try (meta.description or null);
        homepage =
          if builtins.isList homepage then
            (if homepage == [ ] then null else builtins.head homepage)
          else
            homepage;
        license =
          if license == null then
            null
          else if builtins.isList license then
            try (builtins.concatStringsSep ", " (map (one: orElse (shortName one) "unnamed") license))
          else
            try (shortName license);
        unfree =
          !(
            if license == null then
              true
            else if builtins.isList license then
              orElse (try (builtins.all isFree license)) true
            else
              orElse (try (isFree license)) true
          );
        broken = orElse (try (meta.broken or false)) false;
        mainProgram = try (meta.mainProgram or null);
      };
in
builtins.filter (found: found != null) (map entry mine)
"#;

/// Every setting NixOS has, as NixOS documents it.
///
/// `optionAttrSetToDocList` is what nixpkgs builds its own options manual
/// from, so the types and descriptions here are word for word the ones on
/// search.nixos.org. Defaults and examples arrive already written out as
/// Nix, which means Slipway never has to render a Nix value it didn't
/// write itself.
///
/// The settings are read from an empty configuration rather than the user's
/// own, so the list is of everything NixOS *has* — which is what someone
/// searching wants — rather than of what this computer happens to use.
const SETTINGS: &str = r#"let
  nixpkgs = @nixpkgs@;
  lib = import (nixpkgs + "/lib");
  configuration = import (nixpkgs + "/nixos/lib/eval-config.nix") {
    system = builtins.currentSystem;
    modules = [ ];
  };

  orElse = value: fallback: if value == null then fallback else value;
  text = value: if builtins.isAttrs value then (value.text or null) else value;
  inside = lib.removePrefix (toString nixpkgs + "/");

  documented = builtins.filter (option: !(option.internal or false)) (
    lib.optionAttrSetToDocList configuration.options
  );
in
map (option: {
  name = option.name;
  type = orElse (option.type or null) "unspecified value";
  description = text (option.description or null);
  default = text (option.default or null);
  example = text (option.example or null);
  declarations = map inside (builtins.filter builtins.isString (option.declarations or [ ]));
  readOnly = option.readOnly or false;
}) documented
"#;
