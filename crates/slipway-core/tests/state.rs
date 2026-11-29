//! Tests for what Slipway keeps in its managed folder: the packages, the
//! settings of NixOS's own it has turned on, and the software it has been
//! allowed to build although it isn't free software.

mod fixture;

use std::fs;

use slipway_core::{
    config::OutputMode,
    package::PackageName,
    state::{STATE_FILE, State},
};
use tempfile::TempDir;

fn package(name: &str) -> PackageName {
    name.parse().unwrap()
}

fn saved(packages: &[&str]) -> (TempDir, State) {
    let dir = TempDir::new().unwrap();
    let state = State {
        packages: packages.iter().map(|name| package(name)).collect(),
        ..State::default()
    };
    state.save(dir.path()).unwrap();
    (dir, state)
}

#[test]
fn a_folder_without_a_list_is_a_fresh_start() {
    let dir = TempDir::new().unwrap();

    let state = State::load(dir.path()).unwrap();

    assert_eq!(state, State::default());
    assert!(state.packages.is_empty());
}

#[test]
fn what_is_saved_is_what_is_read_back() {
    let (dir, state) = saved(&["git", "firefox", "python3Packages.requests"]);

    assert_eq!(State::load(dir.path()).unwrap(), state);
}

#[test]
fn the_file_is_named_and_laid_out_for_people_to_read() {
    let (dir, _) = saved(&["git", "firefox"]);

    let text = fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();

    assert!(text.ends_with('\n'), "should end with a newline: {text:?}");
    assert!(
        text.contains('\n'),
        "should be laid out over lines: {text:?}"
    );
    // Sorted, so two computers with the same packages have the same file.
    assert!(
        text.find("\"firefox\"") < text.find("\"git\""),
        "packages should be in order: {text}"
    );
}

#[test]
fn saving_replaces_the_file_and_leaves_no_leftovers() {
    let (dir, _) = saved(&["git"]);
    State {
        packages: [package("firefox")].into(),
        ..State::default()
    }
    .save(dir.path())
    .unwrap();

    assert_eq!(
        State::load(dir.path()).unwrap().packages,
        [package("firefox")].into()
    );
    let left: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, [STATE_FILE]);
}

#[test]
fn says_so_when_the_file_has_been_changed_by_something_else() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join(STATE_FILE), "not json at all\n").unwrap();

    let reason = format!("{:#}", State::load(dir.path()).unwrap_err());

    assert!(reason.contains("something else has changed it"), "{reason}");
    assert!(reason.contains(STATE_FILE), "{reason}");
}

#[test]
fn refuses_a_list_from_a_newer_slipway_rather_than_guessing() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join(STATE_FILE),
        r#"{ "version": 99, "packages": [] }"#,
    )
    .unwrap();

    let reason = format!("{:#}", State::load(dir.path()).unwrap_err());

    assert!(reason.contains("newer version of Slipway"), "{reason}");
}

#[test]
fn refuses_a_list_holding_something_that_isnt_a_package_name() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join(STATE_FILE),
        r#"{ "version": 1, "packages": ["fire fox"] }"#,
    )
    .unwrap();

    let reason = format!("{:#}", State::load(dir.path()).unwrap_err());

    assert!(reason.contains("`fire fox`"), "{reason}");
    assert!(reason.contains("isn't a package name"), "{reason}");
}

#[test]
fn the_config_it_describes_takes_the_channel_from_the_computer() {
    let (_dir, state) = saved(&["git"]);
    let (_root, system) = fixture::system(fixture::CHANNELS);

    let config = state.config(&system);

    assert_eq!(config.channel.as_str(), "nixos-24.11");
    assert_eq!(config.output_mode, OutputMode::Channels);
    assert_eq!(config.packages, state.packages);
}

// ---------------------------------------------------------------------------
// Version 2 added the settings Slipway turns on and the software it allows
// although it isn't free. A version 1 file is still a version 1 file: it
// simply has neither.
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, BTreeSet};

use slipway_core::{config::NixValue, state::ModuleChoice};

fn choice(installs: Option<&str>, options: &[(&str, NixValue)]) -> ModuleChoice {
    ModuleChoice {
        installs: installs.map(package),
        options: options
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect(),
    }
}

fn written(state: &State) -> (TempDir, String) {
    let dir = TempDir::new().unwrap();
    state.save(dir.path()).unwrap();
    let text = fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
    (dir, text)
}

#[test]
fn the_settings_turned_on_are_saved_and_read_back() {
    let state = State {
        packages: [package("hello")].into(),
        modules: BTreeMap::from([
            (
                "programs.steam".parse().unwrap(),
                choice(
                    Some("steam"),
                    &[("remotePlay.openFirewall", NixValue::Bool(true))],
                ),
            ),
            (
                "services.openssh".parse().unwrap(),
                choice(
                    None,
                    &[
                        ("ports", NixValue::List(vec![NixValue::Int(22)])),
                        ("banner", NixValue::Null),
                    ],
                ),
            ),
        ]),
        unfree: BTreeMap::from([(
            package("steam"),
            BTreeSet::from(["steam".to_owned(), "steam-unwrapped".to_owned()]),
        )]),
    };

    let (dir, text) = written(&state);

    assert_eq!(State::load(dir.path()).unwrap(), state);
    assert!(text.contains("\"version\": 2"), "{text}");
    assert!(text.contains("\"for\": \"steam\""), "{text}");
    assert!(
        text.contains("\"steam-unwrapped\""),
        "the names NixOS checks are the ones written down: {text}"
    );
}

#[test]
fn every_kind_of_value_survives_being_written_down() {
    let state = State {
        modules: BTreeMap::from([(
            "services.example".parse().unwrap(),
            choice(
                None,
                &[
                    ("nothing", NixValue::Null),
                    ("yes", NixValue::Bool(true)),
                    ("count", NixValue::Int(-3)),
                    ("words", NixValue::String("hello".to_owned())),
                    (
                        "list",
                        NixValue::List(vec![NixValue::Int(1), NixValue::Null]),
                    ),
                    (
                        "nested",
                        NixValue::Attrs(BTreeMap::from([(
                            "deeper".to_owned(),
                            NixValue::List(vec![NixValue::String("a".to_owned())]),
                        )])),
                    ),
                ],
            ),
        )]),
        ..State::default()
    };

    let (dir, _) = written(&state);

    assert_eq!(State::load(dir.path()).unwrap(), state);
}

#[test]
fn a_list_from_an_older_slipway_still_reads() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join(STATE_FILE),
        r#"{ "version": 1, "packages": ["hello"] }"#,
    )
    .unwrap();

    let state = State::load(dir.path()).unwrap();

    assert_eq!(state.packages, [package("hello")].into());
    assert!(state.modules.is_empty());
    assert!(state.unfree.is_empty());

    // And writing it again brings it up to date, rather than leaving a file
    // that two versions of Slipway disagree about.
    state.save(dir.path()).unwrap();
    let text = fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
    assert!(text.contains("\"version\": 2"), "{text}");
}

#[test]
fn refuses_a_list_whose_settings_have_been_mangled() {
    for mangled in [
        r#"{ "version": 2, "packages": [], "modules": ["programs.steam"] }"#,
        r#"{ "version": 2, "packages": [], "modules": { "programs steam": {} } }"#,
        r#"{ "version": 2, "packages": [], "unfree": ["steam"] }"#,
    ] {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join(STATE_FILE), mangled).unwrap();

        let reason = format!(
            "{:#}",
            State::load(dir.path()).expect_err("should have been refused")
        );
        assert!(reason.contains(STATE_FILE), "{reason}");
    }
}

#[test]
fn the_config_it_describes_turns_the_settings_on_and_allows_the_software() {
    let (_root, system) = fixture::system(fixture::CHANNELS);
    let state = State {
        packages: [package("hello")].into(),
        modules: BTreeMap::from([(
            "programs.steam".parse().unwrap(),
            choice(Some("steam"), &[("remotePlay.openFirewall", true.into())]),
        )]),
        unfree: BTreeMap::from([(
            package("steam"),
            BTreeSet::from(["steam".to_owned(), "steam-unwrapped".to_owned()]),
        )]),
    };

    let config = state.config(&system);

    let (path, module) = config.modules().next().expect("one setting");
    assert_eq!(path.to_string(), "programs.steam");
    assert_eq!(
        module.installs().map(ToString::to_string).as_deref(),
        Some("steam")
    );
    assert_eq!(
        module.options().collect::<Vec<_>>(),
        vec![("remotePlay.openFirewall", &NixValue::Bool(true))]
    );
    assert_eq!(
        config.allow_unfree,
        BTreeSet::from(["steam".to_owned(), "steam-unwrapped".to_owned()]),
        "every name, whichever package needed it"
    );
}
