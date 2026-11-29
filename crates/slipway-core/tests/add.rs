//! What Slipway plans when asked for a piece of software: as a package, or
//! by turning on one of NixOS's own settings, and what it has to ask first.
//!
//! Nothing here runs Nix. The package set and the licence check are both
//! pretended, which is the point: these are the decisions Slipway makes
//! about an answer, not the answer itself.

mod fixture;

use std::collections::BTreeSet;

use anyhow::Result;
use slipway_core::{
    config::AttrPath,
    index::{Index, Licences, Package},
    managed::{self, Change, Install, Knowledge, Prefer},
    package::{Holds, PackageName, PackageSet},
    state::State,
    system::System,
};

fn package(name: &str) -> PackageName {
    name.parse().unwrap()
}

/// Everything the made-up list holds is a package; `python3Packages` is a
/// collection, and nothing else is anything.
struct Channel;

impl PackageSet for Channel {
    fn holds(&self, package: &PackageName) -> Result<Holds> {
        let listed = fixture::index();
        Ok(if listed.catalogue.package(package).is_some() {
            Holds::Package
        } else if package.as_str() == "python3Packages" {
            Holds::SomethingElse
        } else {
            Holds::Nothing
        })
    }
}

/// A licence check that answers as Nix does for Steam: the name asked for
/// isn't enough, because the part carrying the licence calls itself
/// something else.
struct Wrapped;

impl Licences for Wrapped {
    fn names_to_allow(
        &self,
        package: &Package,
        _already: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::from([package.attr.to_string()]);
        if package.attr.as_str() == "steam" {
            names.insert("steam-unwrapped".to_owned());
        }
        Ok(names)
    }
}

fn connected() -> (tempfile::TempDir, System, std::path::PathBuf) {
    let (root, system) = fixture::system(fixture::CHANNELS);
    let dir = fixture::managed(&system);
    State::default().config(&system).write_to(&dir).unwrap();
    (root, system, dir)
}

fn knowledge<'a>(listed: &'a Index, licences: &'a Wrapped) -> Knowledge<'a> {
    Knowledge {
        available: &Channel,
        catalogue: Some(&listed.catalogue),
        licences: Some(licences),
    }
}

fn plan(dir: &std::path::Path, system: &System, name: &str, prefer: &Prefer) -> managed::AddPlan {
    let listed = fixture::index();
    let licences = Wrapped;
    managed::plan_add(
        dir,
        system,
        &knowledge(&listed, &licences),
        &package(name),
        prefer,
    )
    .unwrap()
}

fn module(system: &System) -> String {
    std::fs::read_to_string(fixture::managed(system).join("default.nix")).unwrap()
}

#[test]
fn software_nixos_has_a_setting_for_is_installed_through_it() {
    let (_root, system, dir) = connected();

    let planned = plan(&dir, &system, "htop", &Prefer::Auto);

    assert_eq!(
        planned.install,
        Install::Module {
            path: "programs.htop".parse::<AttrPath>().unwrap(),
            installs: package("htop"),
        }
    );
    let why = planned.why.expect("someone is owed the reason");
    assert!(why.contains("`programs.htop`"), "{why}");
    assert!(why.contains("sets up the permissions"), "{why}");
    assert!(
        why.contains("adding the package on its own wouldn't"),
        "{why}"
    );
    assert_eq!(
        planned.alternatives,
        vec![Install::Package(package("htop"))],
        "and the plain package is still offered"
    );
}

#[test]
fn applying_that_plan_turns_the_setting_on_and_says_what_it_installs() {
    let (_root, system, dir) = connected();
    let planned = plan(&dir, &system, "htop", &Prefer::Auto);

    assert_eq!(
        managed::apply_add(&dir, &system, &planned).unwrap(),
        Change::Made
    );

    let state = State::load(&dir).unwrap();
    assert!(state.packages.is_empty(), "it isn't installed as a package");
    let choice = &state.modules[&"programs.htop".parse::<AttrPath>().unwrap()];
    assert_eq!(choice.installs, Some(package("htop")));

    let written = module(&system);
    assert!(written.contains("programs.htop = {"), "{written}");
    assert!(written.contains("enable = true;"), "{written}");
    assert!(
        written.contains("This is how NixOS installs htop"),
        "the generated Nix says why it isn't a package:\n{written}"
    );
}

#[test]
fn asking_for_the_software_on_its_own_gets_the_package() {
    let (_root, system, dir) = connected();

    let planned = plan(&dir, &system, "htop", &Prefer::BarePackage);

    assert_eq!(planned.install, Install::Package(package("htop")));
    assert_eq!(planned.why, None, "nothing to explain");
    managed::apply_add(&dir, &system, &planned).unwrap();
    assert!(module(&system).contains("pkgs.htop"));
}

#[test]
fn a_setting_can_be_chosen_by_name() {
    let (_root, system, dir) = connected();

    let planned = plan(
        &dir,
        &system,
        "atuin",
        &Prefer::Module("services.atuin".parse().unwrap()),
    );

    assert_eq!(
        planned.install,
        Install::Module {
            path: "services.atuin".parse::<AttrPath>().unwrap(),
            installs: package("atuin"),
        },
        "even though `programs.atuin` is the one Slipway would have picked"
    );
}

#[test]
fn a_setting_nixos_doesnt_have_is_refused_before_anything_is_written() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();
    let licences = Wrapped;

    let refused = managed::plan_add(
        &dir,
        &system,
        &knowledge(&listed, &licences),
        &package("htop"),
        &Prefer::Module("programs.hotp".parse().unwrap()),
    )
    .expect_err("there is no such setting");

    let reason = format!("{refused:#}");
    assert!(reason.contains("`programs.hotp`"), "{reason}");
    assert!(reason.contains("search.nixos.org/options"), "{reason}");
}

#[test]
fn software_with_both_kinds_of_setting_is_offered_both() {
    let (_root, system, dir) = connected();

    let planned = plan(&dir, &system, "atuin", &Prefer::Auto);

    // A program means "set this up for me to use"; a service means "run it
    // in the background". Someone asking by name usually means the first.
    assert_eq!(
        planned.install,
        Install::Module {
            path: "programs.atuin".parse::<AttrPath>().unwrap(),
            installs: package("atuin"),
        }
    );
    assert_eq!(
        planned.alternatives,
        vec![
            Install::Module {
                path: "services.atuin".parse::<AttrPath>().unwrap(),
                installs: package("atuin"),
            },
            Install::Package(package("atuin")),
        ]
    );
}

#[test]
fn software_nixos_has_no_setting_for_is_simply_a_package() {
    let (_root, system, dir) = connected();

    let planned = plan(&dir, &system, "hello", &Prefer::Auto);

    assert_eq!(planned.install, Install::Package(package("hello")));
    assert!(planned.listed);
    assert!(planned.alternatives.is_empty());
    assert_eq!(planned.unfree, None);
    assert_eq!(
        planned.doc_url.as_deref(),
        Some("https://search.nixos.org/packages?query=hello")
    );
}

#[test]
fn something_already_installed_is_said_to_be_rather_than_asked_about() {
    let (_root, system, dir) = connected();
    let first = plan(&dir, &system, "steam", &Prefer::Auto);
    managed::apply_add(&dir, &system, &first).unwrap();

    let again = plan(&dir, &system, "steam", &Prefer::Auto);

    assert!(again.already_done);
    assert_eq!(
        again.unfree, None,
        "the licence question was answered the first time"
    );
    assert_eq!(
        managed::apply_add(&dir, &system, &again).unwrap(),
        Change::AlreadyDone
    );
}

#[test]
fn software_that_isnt_free_comes_with_the_question_and_every_name_it_needs() {
    let (_root, system, dir) = connected();

    let planned = plan(&dir, &system, "steam", &Prefer::Auto);

    let unfree = planned.unfree.clone().expect("a question to ask");
    assert_eq!(unfree.package, package("steam"));
    assert_eq!(
        unfree.names,
        BTreeSet::from(["steam".to_owned(), "steam-unwrapped".to_owned()]),
        "NixOS checks the licence of the part that carries it"
    );
    assert_eq!(unfree.license.as_deref(), Some("unfreeRedistributable"));

    let said = unfree.what_it_means();
    assert!(said.contains("isn't free software"), "{said}");
    assert!(said.contains("`steam-unwrapped`"), "{said}");
    assert!(
        said.contains("not all non-free software"),
        "saying yes has to mean only this: {said}"
    );

    // Nothing is allowed until the plan is applied, which a front-end only
    // does once the question has been answered.
    assert!(State::load(&dir).unwrap().unfree.is_empty());
    managed::apply_add(&dir, &system, &planned).unwrap();
    assert_eq!(
        State::load(&dir).unwrap().unfree[&package("steam")],
        unfree.names
    );

    let written = module(&system);
    assert!(written.contains("allowUnfreePredicate"), "{written}");
    assert!(written.contains("\"steam-unwrapped\""), "{written}");
}

#[test]
fn free_software_is_never_asked_about() {
    let (_root, system, dir) = connected();

    assert_eq!(plan(&dir, &system, "git", &Prefer::Auto).unfree, None);
    assert_eq!(plan(&dir, &system, "hello", &Prefer::Auto).unfree, None);
}

#[test]
fn a_misspelt_name_is_refused_with_the_names_probably_meant() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();
    let licences = Wrapped;

    let refused = managed::plan_add(
        &dir,
        &system,
        &knowledge(&listed, &licences),
        &package("fierfox"),
        &Prefer::Auto,
    )
    .expect_err("no such package");

    let reason = format!("{refused:#}");
    assert!(reason.contains("no package called `fierfox`"), "{reason}");
    assert!(reason.contains("Did you mean"), "{reason}");
    assert!(reason.contains("`firefox`"), "{reason}");
    assert!(State::load(&dir).unwrap().packages.is_empty());
}

#[test]
fn with_no_list_of_software_a_name_can_still_be_added() {
    let (_root, system, dir) = connected();

    // Going through the software is how a name is understood; whether it is
    // a package at all is always Nix's answer.
    let planned = managed::plan_add(
        &dir,
        &system,
        &Knowledge {
            available: &Channel,
            catalogue: None,
            licences: None,
        },
        &package("steam"),
        &Prefer::Auto,
    )
    .unwrap();

    assert_eq!(planned.install, Install::Package(package("steam")));
    assert_eq!(
        planned.unfree, None,
        "without the list there's no way to know, and the rebuild will say"
    );
    assert_eq!(planned.doc_url, None);
    assert!(
        !planned.listed,
        "and whoever is adding it can be told as much"
    );
}

#[test]
fn a_name_that_isnt_a_package_is_refused_with_somewhere_to_look() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();
    let licences = Wrapped;

    let refused = managed::plan_add(
        &dir,
        &system,
        &knowledge(&listed, &licences),
        &package("python3Packages"),
        &Prefer::Auto,
    )
    .expect_err("a collection isn't a package");

    let reason = format!("{refused:#}");
    assert!(
        reason.contains("isn't a package you can install"),
        "{reason}"
    );
    assert!(reason.contains("slipway search"), "{reason}");
}

#[test]
fn what_was_asked_for_is_what_takes_it_away_again() {
    let (_root, system, dir) = connected();
    let planned = plan(&dir, &system, "htop", &Prefer::Auto);
    managed::apply_add(&dir, &system, &planned).unwrap();

    let listed = managed::looked_after(&dir, &system).unwrap();
    assert_eq!(
        listed.iter().map(ToString::to_string).collect::<Vec<_>>(),
        vec!["htop"],
        "`slipway list` shows what was asked for, not what it became"
    );
    assert_eq!(listed[0].became(), "NixOS's own `programs.htop`");

    // Somebody who typed `slipway add htop` and got a setting turned on
    // has to be able to type `slipway remove htop`.
    assert_eq!(
        managed::remove(&dir, &system, "htop").unwrap(),
        Change::Made
    );
    assert!(State::load(&dir).unwrap().modules.is_empty());
    assert!(!module(&system).contains("programs.htop"));
}

#[test]
fn a_setting_can_also_be_taken_away_by_its_own_name() {
    let (_root, system, dir) = connected();
    let planned = plan(&dir, &system, "htop", &Prefer::Auto);
    managed::apply_add(&dir, &system, &planned).unwrap();

    managed::remove(&dir, &system, "programs.htop").unwrap();

    assert!(State::load(&dir).unwrap().modules.is_empty());
}

#[test]
fn taking_away_software_takes_away_what_was_allowed_for_it() {
    let (_root, system, dir) = connected();
    let planned = plan(&dir, &system, "steam", &Prefer::Auto);
    managed::apply_add(&dir, &system, &planned).unwrap();
    assert!(module(&system).contains("allowUnfreePredicate"));

    managed::remove(&dir, &system, "steam").unwrap();

    assert!(State::load(&dir).unwrap().unfree.is_empty());
    assert!(
        !module(&system).contains("allowUnfreePredicate"),
        "nothing is left allowed that nothing is installing:\n{}",
        module(&system)
    );
}

#[test]
fn something_can_be_allowed_and_stopped_being_allowed_on_its_own() {
    let (_root, system, dir) = connected();

    assert_eq!(
        managed::allow(
            &dir,
            &system,
            &package("vscode"),
            BTreeSet::from(["vscode".to_owned()])
        )
        .unwrap(),
        Change::Made
    );
    assert!(module(&system).contains("\"vscode\""));
    assert_eq!(
        managed::allow(
            &dir,
            &system,
            &package("vscode"),
            BTreeSet::from(["vscode".to_owned()])
        )
        .unwrap(),
        Change::AlreadyDone
    );

    managed::disallow(&dir, &system, "vscode").unwrap();
    assert!(State::load(&dir).unwrap().unfree.is_empty());

    let reason = format!(
        "{:#}",
        managed::disallow(&dir, &system, "vscode").expect_err("nothing left to disallow")
    );
    assert!(
        reason.contains("isn't allowing anything called `vscode`"),
        "{reason}"
    );
}

#[test]
fn a_name_allowed_as_part_of_something_else_can_be_taken_off_by_itself() {
    let (_root, system, dir) = connected();
    let planned = plan(&dir, &system, "steam", &Prefer::Auto);
    managed::apply_add(&dir, &system, &planned).unwrap();

    managed::disallow(&dir, &system, "steam-unwrapped").unwrap();

    assert_eq!(
        State::load(&dir).unwrap().unfree[&package("steam")],
        BTreeSet::from(["steam".to_owned()])
    );
}
