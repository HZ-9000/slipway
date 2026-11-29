//! What `slipway search` finds, in what order, and how long it takes.

mod fixture;

use std::time::{Duration, Instant};

use slipway_core::{
    config::Channel,
    index::{Cache, Index, Named, Package},
    package::PackageName,
};
use tempfile::TempDir;

/// The names a search comes back with, best first.
fn found(query: &str) -> Vec<String> {
    let index = fixture::index();
    index
        .catalogue
        .matches(query)
        .into_iter()
        .map(|hit| hit.package.attr.to_string())
        .collect()
}

#[test]
fn the_name_asked_for_comes_first() {
    let names = found("firefox");

    assert_eq!(names.first().map(String::as_str), Some("firefox"));
    assert!(
        names.contains(&"firefox-esr".to_owned()) && names.contains(&"firefoxpwa".to_owned()),
        "the others are still offered: {names:?}"
    );
    assert!(
        names.iter().position(|name| name == "firefox-esr")
            < names.iter().position(|name| name == "firefoxpwa"),
        "firefox-esr calls itself firefox, so it beats a name that merely starts the same: {names:?}"
    );
}

#[test]
fn a_name_match_beats_a_description_match() {
    let names = found("git");

    assert_eq!(names.first().map(String::as_str), Some("git"));
    let inside_a_collection = names.iter().position(|name| name == "gitAndTools.git");
    let described = names.iter().position(|name| name == "hello");
    assert!(
        inside_a_collection < described || described.is_none(),
        "{names:?}"
    );
}

#[test]
fn a_name_held_directly_beats_the_same_name_inside_a_collection() {
    let names = found("requests");

    // `python3Packages.requests` is the only match, and it is still
    // offered — the list just doesn't pretend it is a top-level name.
    assert_eq!(names, vec!["python3Packages.requests"]);

    let git = found("git");
    assert!(
        git.iter().position(|name| name == "git")
            < git.iter().position(|name| name == "gitAndTools.git"),
        "{git:?}"
    );
}

#[test]
fn searching_for_what_software_does_finds_it_by_its_description() {
    let names = found("process viewer");
    assert_eq!(names, vec!["htop"]);

    let names = found("browser");
    assert!(
        names.contains(&"firefox".to_owned()),
        "firefox's description says browser: {names:?}"
    );
}

#[test]
fn software_that_is_known_not_to_build_sinks_to_the_bottom() {
    let index = fixture::index();
    let hits = index.catalogue.matches("e");

    let broken = hits
        .iter()
        .position(|hit| hit.package.attr.as_str() == "alexandria");
    let working = hits
        .iter()
        .position(|hit| hit.package.attr.as_str() == "hello");
    assert!(broken > working, "{:?}", names(&hits));
}

#[test]
fn software_that_isnt_free_is_still_offered_and_still_marked() {
    let names = found("vscode");
    assert_eq!(names, vec!["vscode"]);

    let index = fixture::index();
    let vscode = index
        .catalogue
        .package(&"vscode".parse::<PackageName>().unwrap())
        .unwrap();
    assert!(vscode.unfree, "and whoever shows it can say so");
    assert_eq!(vscode.license.as_deref(), Some("unfree"));
}

#[test]
fn a_search_asks_for_as_many_as_it_wants() {
    let index = fixture::index();

    assert_eq!(index.catalogue.search("firefox", 2).len(), 2);
    assert!(index.catalogue.search("firefox", 100).len() >= 3);
    assert!(index.catalogue.search("", 10).is_empty());
    assert!(index.catalogue.search("nosuchsoftware", 10).is_empty());
}

#[test]
fn a_misspelt_name_is_answered_with_the_ones_meant() {
    let index = fixture::index();
    let suggestions = |name: &str| {
        index
            .catalogue
            .did_you_mean(&name.parse::<PackageName>().unwrap())
            .into_iter()
            .map(|package| package.attr.to_string())
            .collect::<Vec<_>>()
    };

    assert!(
        suggestions("fierfox").contains(&"firefox".to_owned()),
        "{:?}",
        suggestions("fierfox")
    );
    assert!(
        suggestions("htopp").contains(&"htop".to_owned()),
        "{:?}",
        suggestions("htopp")
    );
    assert!(
        suggestions("opensh").contains(&"openssh".to_owned()),
        "{:?}",
        suggestions("opensh")
    );
    assert!(
        suggestions("qqqqqqqqqqqq").is_empty(),
        "nothing is close to nonsense"
    );
    assert!(
        suggestions("firefox").len() <= 3,
        "a handful, not a list of everything"
    );
}

#[test]
fn how_many_changes_a_misspelling_is() {
    use slipway_core::index::search::edit_distance;

    assert_eq!(edit_distance("firefox", "firefox", 2), Some(0));
    assert_eq!(edit_distance("fierfox", "firefox", 2), Some(2));
    assert_eq!(edit_distance("htopp", "htop", 2), Some(1));
    assert_eq!(edit_distance("htop", "htopp", 2), Some(1));
    assert_eq!(
        edit_distance("firefox", "chromium", 2),
        None,
        "given up on rather than counted out"
    );
    assert_eq!(
        edit_distance("a", "aaaaaaaa", 2),
        None,
        "lengths that far apart can't be within two changes"
    );
}

/// NFR-5: a question about the list is answered in under a second.
///
/// The made-up list has fourteen entries, so this one builds a list the
/// size of a real nixpkgs — twenty-five thousand packages — writes it, and
/// then times reading it back and searching it, which is what `slipway
/// search` does on a computer that has built its list.
#[test]
fn a_search_of_a_whole_nixpkgs_answers_in_well_under_a_second() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::at(dir.path().to_owned());
    let named = Named::new(
        dir.path().join("nixpkgs"),
        "nixos-unstable".parse::<Channel>().unwrap(),
        None,
    );
    let key = named.key.clone();

    let packages = (0..25_000)
        .map(|n| Package {
            attr: format!("package-{n}").parse().unwrap(),
            pname: Some(format!("package-{n}")),
            version: Some("1.0".to_owned()),
            description: Some(format!(
                "The {n}th piece of software, which does something useful with files and windows"
            )),
            homepage: Some("https://example.invalid".to_owned()),
            license: Some("mit".to_owned()),
            unfree: false,
            broken: false,
            main_program: None,
            modules: Vec::new(),
        })
        .collect();
    cache
        .save(&Index::from_parts(named.about(), packages, Vec::new()))
        .unwrap();

    let started = Instant::now();
    let catalogue = cache.catalogue(&key).expect("the list is there");
    let hits = catalogue.search("package-12345", 20);
    let took = started.elapsed();

    assert_eq!(
        hits.first().map(|hit| hit.package.attr.to_string()),
        Some("package-12345".to_owned())
    );
    assert!(
        took < Duration::from_secs(1),
        "reading and searching a whole nixpkgs took {took:?}"
    );
}

fn names(hits: &[slipway_core::index::Hit<'_>]) -> Vec<String> {
    hits.iter()
        .map(|hit| hit.package.attr.to_string())
        .collect()
}
