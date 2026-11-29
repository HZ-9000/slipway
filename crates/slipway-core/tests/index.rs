//! The list of software and settings: what it is filed under, what it
//! remembers between runs, and which of NixOS's settings it decides sets
//! up which package.
//!
//! Nothing here runs Nix. Reading the list out of a real package set is
//! covered by the NixOS VM checks, which have one to read.

mod fixture;

use std::{fs, path::PathBuf};

use slipway_core::{
    config::{AttrPath, Channel},
    index::{Cache, Index, KeyedBy, Named},
};
use tempfile::TempDir;

fn cache() -> (TempDir, Cache) {
    let dir = TempDir::new().unwrap();
    let cache = Cache::at(dir.path().join("slipway"));
    (dir, cache)
}

#[test]
fn a_saved_list_reads_back_as_it_was_written() {
    let (_dir, cache) = cache();
    let index = fixture::index();
    let key = index.catalogue.about().key.clone();

    cache.save(&index).unwrap();

    let read = cache.catalogue(&key).expect("the list is there");
    assert_eq!(read.packages(), index.catalogue.packages());
    assert_eq!(read.about(), index.catalogue.about());

    let settings = cache.options(&key).expect("the settings are there");
    assert_eq!(settings.all(), index.options.all());
}

#[test]
fn a_list_built_from_another_package_set_is_not_read_as_this_one() {
    let (_dir, cache) = cache();
    cache.save(&fixture::index()).unwrap();

    let other = Named::new(
        PathBuf::from("/nix/store/0000000000000000000000000000000-source"),
        "nixos-unstable".parse::<Channel>().unwrap(),
        None,
    );
    assert!(cache.catalogue(&other.key).is_none());
}

#[test]
fn a_list_from_a_newer_slipway_is_treated_as_no_list_at_all() {
    let (_dir, cache) = cache();
    let index = fixture::index();
    let key = index.catalogue.about().key.clone();
    cache.save(&index).unwrap();

    let about = cache.folder(&key).join("about.json");
    let text = fs::read_to_string(&about).unwrap();
    fs::write(&about, text.replace("\"format\":1", "\"format\":99")).unwrap();

    // Unlike the state file, which refuses rather than guess, a list can
    // always be built again — so this is a miss, not an error.
    assert!(cache.about(&key).is_none());
    assert!(cache.catalogue(&key).is_none());
}

#[test]
fn a_damaged_list_is_treated_as_no_list_at_all() {
    let (_dir, cache) = cache();
    let index = fixture::index();
    let key = index.catalogue.about().key.clone();
    cache.save(&index).unwrap();

    fs::write(cache.folder(&key).join("catalogue.json"), "{ not json").unwrap();

    assert!(cache.catalogue(&key).is_none());
}

#[test]
fn saving_a_list_forgets_the_one_it_replaces_and_leaves_no_half_written_folder() {
    let (_dir, cache) = cache();
    let old = Named::new(
        PathBuf::from("/nix/store/0000000000000000000000000000000-source"),
        "nixos-24.05".parse::<Channel>().unwrap(),
        None,
    );
    let outgrown = Index::from_parts(old.about(), Vec::new(), Vec::new());
    cache.save(&outgrown).unwrap();
    assert!(cache.about(&old.key).is_some());

    cache.save(&fixture::index()).unwrap();

    assert!(cache.about(&old.key).is_none(), "the old list is gone");
    let left = fs::read_dir(cache.dir().join("index"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(left, vec![fixture::named().key.as_str().to_owned()]);
}

#[test]
fn forgetting_a_list_that_was_never_there_is_not_a_failure() {
    let (_dir, cache) = cache();
    cache.forget(&fixture::named().key).unwrap();
}

#[test]
fn a_package_set_in_the_store_is_filed_under_its_contents() {
    let named = fixture::named();

    assert_eq!(named.key.as_str(), "7sa2x9c9566lfxkaxs36n3z4yayl5cy4");
    assert_eq!(named.keyed_by, KeyedBy::Contents);
    assert!(!named.about().might_be_stale());
}

#[test]
fn a_package_set_outside_the_store_is_filed_under_where_it_is_and_said_to_be() {
    let dir = TempDir::new().unwrap();
    let working_copy = Named::new(
        dir.path().to_owned(),
        "nixos-unstable".parse::<Channel>().unwrap(),
        None,
    );

    assert_eq!(working_copy.keyed_by, KeyedBy::PathAndTime);
    assert!(
        working_copy.key.as_str().starts_with("elsewhere-"),
        "{}",
        working_copy.key.as_str()
    );
    assert!(
        working_copy.about().might_be_stale(),
        "a list Slipway can't be sure of says so"
    );

    let elsewhere = Named::new(
        dir.path().join("deeper"),
        "nixos-unstable".parse::<Channel>().unwrap(),
        None,
    );
    assert_ne!(working_copy.key, elsewhere.key);
}

#[test]
fn which_package_set_this_is_is_remembered_under_a_stamp() {
    let (_dir, cache) = cache();
    let named = fixture::named();

    assert!(cache.remembered("lock-as-it-was").is_none());

    cache.remember("lock-as-it-was", &named).unwrap();

    assert_eq!(cache.remembered("lock-as-it-was"), Some(named));
    assert!(
        cache.remembered("lock-after-an-update").is_none(),
        "a changed lock file means looking again, not trusting this"
    );
}

#[test]
fn a_setting_named_after_a_package_is_the_one_to_turn_on() {
    let index = fixture::index();
    let catalogue = &index.catalogue;

    let htop = catalogue.package(&"htop".parse().unwrap()).unwrap();
    assert_eq!(
        htop.module().map(ToString::to_string).as_deref(),
        Some("programs.htop")
    );

    let openssh = catalogue.package(&"openssh".parse().unwrap()).unwrap();
    assert_eq!(
        openssh.module().map(ToString::to_string).as_deref(),
        Some("services.openssh")
    );

    let hello = catalogue.package(&"hello".parse().unwrap()).unwrap();
    assert_eq!(hello.module(), None, "NixOS has no setting for hello");
}

#[test]
fn a_program_beats_a_service_when_both_are_named_after_the_package() {
    let index = fixture::index();
    let atuin = index.catalogue.package(&"atuin".parse().unwrap()).unwrap();

    // Turning on a program means "set this software up"; turning on a
    // service means "run it in the background". Someone asking for the
    // software by name usually means the first.
    assert_eq!(
        atuin
            .modules
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec!["programs.atuin", "services.atuin"]
    );
}

#[test]
fn a_package_is_also_matched_by_what_it_calls_itself() {
    let index = fixture::index();
    let esr = index
        .catalogue
        .package(&"firefox-esr".parse().unwrap())
        .unwrap();

    assert_eq!(esr.pname.as_deref(), Some("firefox"));
    assert_eq!(
        esr.module(),
        None,
        "this list has no setting for firefox either way"
    );

    let git = index.catalogue.package(&"git".parse().unwrap()).unwrap();
    assert_eq!(
        git.module().map(ToString::to_string).as_deref(),
        Some("programs.git")
    );
}

#[test]
fn a_name_inside_a_collection_gets_no_setting_from_its_last_part() {
    let index = fixture::index();
    let inside = index
        .catalogue
        .package(&"gitAndTools.git".parse().unwrap())
        .unwrap();

    // `programs.git` sets up the git this computer installs, not whatever
    // `gitAndTools.git` happens to be.
    assert!(inside.modules.is_empty());
}

#[test]
fn the_list_knows_which_settings_turn_something_on() {
    let index = fixture::index();
    let catalogue = &index.catalogue;

    assert!(catalogue.module_exists(&module("programs.htop")));
    assert!(catalogue.module_exists(&module("services.openssh")));
    assert!(!catalogue.module_exists(&module("programs.nosuchthing")));
    assert!(
        !catalogue.module_exists(&module("services.openssh.ports")),
        "a setting of a module isn't a module"
    );
}

#[test]
fn a_modules_settings_are_its_own_and_not_the_next_modules() {
    let index = fixture::index();

    let git = names(index.options.under(&module("programs.git")));
    assert_eq!(
        git,
        vec![
            "programs.git.enable",
            "programs.git.lfs.enable",
            "programs.git.package"
        ]
    );
    assert!(
        !git.iter()
            .any(|name| name.starts_with("programs.git-worktree")),
        "programs.git-worktree-switcher is a module of its own, {git:?}"
    );

    let openssh = names(index.options.under(&module("services.openssh")));
    assert_eq!(
        openssh,
        vec![
            "services.openssh.banner",
            "services.openssh.enable",
            "services.openssh.ports",
            "services.openssh.settings.MaxAuthTries",
            "services.openssh.settings.PermitRootLogin",
        ]
    );

    assert!(
        index
            .options
            .under(&module("programs.nosuchthing"))
            .is_empty()
    );
}

#[test]
fn a_setting_says_which_module_it_belongs_to() {
    let index = fixture::index();

    let (module, name) = index
        .options
        .enclosing_module(&"services.openssh.settings.PermitRootLogin".parse().unwrap())
        .unwrap();
    assert_eq!(module.to_string(), "services.openssh");
    assert_eq!(name, "settings.PermitRootLogin");

    let (module, name) = index
        .options
        .enclosing_module(&"programs.git.package".parse().unwrap())
        .unwrap();
    assert_eq!(module.to_string(), "programs.git");
    assert_eq!(name, "package");

    // A module inside a module owns its own settings: `programs.git.lfs`
    // has an `enable` of its own, so that is what this belongs to.
    let (module, name) = index
        .options
        .enclosing_module(&"programs.git.lfs.enable".parse().unwrap())
        .unwrap();
    assert_eq!(module.to_string(), "programs.git.lfs");
    assert_eq!(name, "enable");

    assert!(
        index
            .options
            .enclosing_module(&"boot.loader.grub.enable".parse().unwrap())
            .is_none(),
        "nothing in this list turns boot.loader.grub on"
    );
}

#[test]
fn a_setting_links_to_where_it_is_documented() {
    let index = fixture::index();
    let ports = index
        .options
        .get(&"services.openssh.ports".parse().unwrap())
        .unwrap();

    assert_eq!(
        ports.doc_url(),
        "https://search.nixos.org/options?query=services.openssh.ports"
    );
    assert_eq!(
        ports.summary(),
        Some("Specifies on which ports the SSH daemon listens")
    );
}

#[test]
fn a_package_links_to_where_it_is_documented() {
    let index = fixture::index();
    let openssh = index
        .catalogue
        .package(&"openssh".parse().unwrap())
        .unwrap();

    assert_eq!(
        openssh.doc_url(),
        "https://search.nixos.org/packages?query=openssh"
    );
    assert_eq!(
        openssh.summary(),
        Some("Implementation of the SSH protocol")
    );
    assert_eq!(
        index
            .catalogue
            .package(&"adwaita-icon-theme".parse().unwrap())
            .unwrap()
            .summary(),
        None
    );
}

#[test]
fn a_list_says_how_much_is_in_it() {
    let index = fixture::index();
    let about = index.catalogue.about();

    assert_eq!(about.packages, index.catalogue.packages().len());
    assert_eq!(about.options, index.options.all().len());
    assert_eq!(about.channel.to_string(), "nixos-24.11");
    assert_eq!(about.revision.as_deref(), Some("a1b2c3d"));
    assert_eq!(about.built_by, env!("CARGO_PKG_VERSION"));
}

fn module(path: &str) -> AttrPath {
    path.parse().unwrap()
}

fn names(options: &[slipway_core::index::OptionDoc]) -> Vec<String> {
    options
        .iter()
        .map(|option| option.path.to_string())
        .collect()
}

#[test]
fn the_questions_slipway_asks_nix_are_as_a_person_would_write_them() {
    // The two expressions are Nix that someone will have to read one day,
    // so they are kept as golden files and held to nixfmt like the Nix
    // Slipway generates. The path is filled in the way the VM fixtures do
    // it, since `@nixpkgs@` isn't Nix.
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/index");
    let named = fixture::named();

    let written = [
        (
            "software.nix",
            slipway_core::index::build::software(&named, 0, 4),
        ),
        ("settings.nix", slipway_core::index::build::settings(&named)),
    ];

    if update {
        fs::create_dir_all(&dir).unwrap();
        for (name, expr) in &written {
            fs::write(dir.join(name), expr).unwrap();
        }
    }

    for (name, expr) in &written {
        let golden = fs::read_to_string(dir.join(name))
            .unwrap_or_else(|err| panic!("{name}: {err}; run with UPDATE_GOLDEN=1"));
        assert_eq!(
            &golden, expr,
            "{name} differs from its golden file; if the change is intended, rerun with UPDATE_GOLDEN=1"
        );
    }

    let output = std::process::Command::new("nixfmt")
        .arg("--check")
        .args(written.iter().map(|(name, _)| dir.join(name)))
        .output()
        .expect("`nixfmt` should be on PATH (it is in the dev shell)");
    assert!(
        output.status.success(),
        "the questions Slipway asks aren't nixfmt-formatted:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// What the two questions in `index::build` get back from the package set
/// this computer really has.
///
/// Ignored by default: it reads a real nixpkgs, which the machine running
/// `cargo test` may not have, and reading all of it takes about
/// twenty-five seconds. The NixOS VM checks cover the whole thing on a
/// machine built for it; this is here to be run by hand after changing
/// either question.
#[test]
#[ignore = "reads this computer's own copy of nixpkgs"]
fn the_questions_slipway_asks_answer_in_the_shape_the_list_expects() {
    use std::process::Command;

    let found = Command::new("nix-instantiate")
        .args(["--find-file", "nixpkgs"])
        .output()
        .expect("nix-instantiate runs");
    assert!(
        found.status.success(),
        "this computer has a nixpkgs to read"
    );
    let path = String::from_utf8(found.stdout).unwrap().trim().to_owned();
    let named = Named::new(
        PathBuf::from(&path),
        "nixos-unstable".parse::<Channel>().unwrap(),
        None,
    );

    // One part in a hundred, so this stays a few hundred packages rather
    // than twenty-four thousand.
    let software = answer(&slipway_core::index::build::software(&named, 0, 100));
    let software = software.as_array().expect("a list of software");
    assert!(
        software.len() > 20,
        "a hundredth of nixpkgs is more than twenty packages, got {}",
        software.len()
    );
    let first = &software[0];
    assert!(first["attr"].is_string(), "{first}");
    assert!(
        software
            .iter()
            .any(|package| package["description"].is_string()),
        "some of them say what they are"
    );
    assert!(
        software
            .iter()
            .any(|package| package["license"].is_string()),
        "some of them say their licence"
    );
    assert!(
        software
            .iter()
            .all(|package| package["unfree"].is_boolean()),
        "every one says whether it is free software"
    );

    let settings = answer(&slipway_core::index::build::settings(&named));
    let settings = settings.as_array().expect("a list of settings");
    assert!(
        settings.len() > 20_000,
        "NixOS has tens of thousands of settings, got {}",
        settings.len()
    );
    let steam = settings
        .iter()
        .find(|option| option["name"] == "programs.steam.enable")
        .expect("NixOS can turn Steam on");
    assert_eq!(steam["type"], "boolean");
    assert!(
        steam["declarations"][0]
            .as_str()
            .is_some_and(|file| file.starts_with("nixos/modules/")),
        "the store path is trimmed off: {steam}"
    );
}

#[cfg(test)]
fn answer(expr: &str) -> serde_json::Value {
    let output = std::process::Command::new("nix-instantiate")
        .args(["--eval", "--json", "--strict", "--expr", expr])
        .output()
        .expect("nix-instantiate runs");
    assert!(
        output.status.success(),
        "Nix refused the question:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("Nix answered with JSON")
}
