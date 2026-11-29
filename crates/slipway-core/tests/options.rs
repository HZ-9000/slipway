//! Reading what kind of value one of NixOS's settings takes, and setting
//! one.
//!
//! Every type string here is one nixpkgs really uses, taken from the 26,298
//! settings of NixOS 26.05. The long tail of them holds whole groups of
//! settings rather than one value, and those are refused rather than
//! guessed at.

mod fixture;

use slipway_core::{
    config::{AttrPath, NixValue},
    index::{OptionType, kind::BadValue},
    managed::{self, Change},
    state::State,
    system::System,
};

fn kind(as_written: &str) -> OptionType {
    OptionType::read(as_written)
}

fn value(as_written: &str, words: &[&str]) -> Result<NixValue, BadValue> {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    kind(as_written).parse(&words)
}

#[test]
fn yes_or_no() {
    assert_eq!(kind("boolean"), OptionType::Bool);
    assert_eq!(kind("boolean").plain_language(), "yes or no");

    for said in ["true", "yes", "on", "1", "TRUE"] {
        assert_eq!(
            value("boolean", &[said]),
            Ok(NixValue::Bool(true)),
            "{said}"
        );
    }
    for said in ["false", "no", "off", "0"] {
        assert_eq!(
            value("boolean", &[said]),
            Ok(NixValue::Bool(false)),
            "{said}"
        );
    }
    let refused = value("boolean", &["maybe"]).expect_err("not yes or no");
    assert!(refused.to_string().contains("yes or no"), "{refused}");
}

#[test]
fn text_of_every_shape_nixpkgs_describes() {
    for as_written in [
        "string",
        "non-empty string",
        "absolute path",
        "path",
        "strings concatenated with \"\\n\"",
        "(optionally newline-terminated) single-line string",
        "string matching the pattern [a-z]+",
    ] {
        assert_eq!(kind(as_written), OptionType::Str, "{as_written}");
        assert_eq!(
            value(as_written, &["hello there"]),
            Ok(NixValue::String("hello there".to_owned())),
            "{as_written}"
        );
    }

    // NixOS checks the pattern itself and says so plainly, which is a
    // better message than anything Slipway could make up about it.
    assert_eq!(
        kind("string matching the pattern [a-z]+").plain_language(),
        "any text"
    );
}

#[test]
fn whole_numbers_with_the_bounds_nixpkgs_gives() {
    assert_eq!(
        kind("signed integer"),
        OptionType::Int {
            min: None,
            max: None
        }
    );
    assert_eq!(
        kind("unsigned integer, meaning >=0"),
        OptionType::Int {
            min: Some(0),
            max: None
        }
    );
    assert_eq!(
        kind("positive integer, meaning >0"),
        OptionType::Int {
            min: Some(1),
            max: None
        }
    );
    assert_eq!(
        kind("16 bit unsigned integer; between 0 and 65535 (both inclusive)"),
        OptionType::Int {
            min: Some(0),
            max: Some(65535)
        }
    );
    assert_eq!(
        kind("integer between 0 and 100 (both inclusive)"),
        OptionType::Int {
            min: Some(0),
            max: Some(100)
        }
    );

    let port = "16 bit unsigned integer; between 0 and 65535 (both inclusive)";
    assert_eq!(
        kind(port).plain_language(),
        "a whole number from 0 to 65535"
    );
    assert_eq!(value(port, &["2222"]), Ok(NixValue::Int(2222)));
    assert_eq!(value("signed integer", &["-3"]), Ok(NixValue::Int(-3)));

    let refused = value(port, &["70000"]).expect_err("out of range");
    assert!(refused.to_string().contains("0 to 65535"), "{refused}");
    assert!(value(port, &["two"]).is_err());
    assert!(
        value("unsigned integer, meaning >=0", &["-1"]).is_err(),
        "below zero isn't unsigned"
    );
}

#[test]
fn one_of_a_fixed_few_words() {
    let as_written =
        r#"one of "yes", "without-password", "prohibit-password", "forced-commands-only", "no""#;

    assert_eq!(
        kind(as_written),
        OptionType::Enum {
            allowed: vec![
                "yes".to_owned(),
                "without-password".to_owned(),
                "prohibit-password".to_owned(),
                "forced-commands-only".to_owned(),
                "no".to_owned(),
            ]
        }
    );
    assert_eq!(
        value(as_written, &["prohibit-password"]),
        Ok(NixValue::String("prohibit-password".to_owned()))
    );

    let refused = value(as_written, &["sometimes"]).expect_err("not one of them");
    assert!(refused.to_string().contains("one of: yes,"), "{refused}");
}

#[test]
fn any_number_of_something() {
    let ports = "list of 16 bit unsigned integer; between 0 and 65535 (both inclusive)";

    assert_eq!(
        kind(ports).plain_language(),
        "any number of a whole number from 0 to 65535"
    );
    assert_eq!(
        value(ports, &["22", "2222"]),
        Ok(NixValue::List(vec![NixValue::Int(22), NixValue::Int(2222)]))
    );
    assert_eq!(
        value("list of string", &["one", "two three"]),
        Ok(NixValue::List(vec![
            NixValue::String("one".to_owned()),
            NixValue::String("two three".to_owned()),
        ])),
        "values are separate words, so a value may contain a comma or a space"
    );
    assert_eq!(value("list of string", &[]), Ok(NixValue::List(Vec::new())));
    assert!(value(ports, &["22", "no"]).is_err());
}

#[test]
fn that_or_nothing_at_all() {
    assert_eq!(
        kind("null or string"),
        OptionType::Nullable(Box::new(OptionType::Str))
    );
    assert_eq!(
        kind("null or string").plain_language(),
        "any text, or nothing"
    );
    assert_eq!(value("null or string", &["null"]), Ok(NixValue::Null));
    assert_eq!(
        value("null or string", &["something"]),
        Ok(NixValue::String("something".to_owned()))
    );
    assert_eq!(
        value("null or (list of string)", &["a", "b"]),
        Ok(NixValue::List(vec![
            NixValue::String("a".to_owned()),
            NixValue::String("b".to_owned())
        ])),
        "nixpkgs brackets a type inside another"
    );
    assert_eq!(
        value(
            "null or 16 bit unsigned integer; between 0 and 65535 (both inclusive)",
            &["null"]
        ),
        Ok(NixValue::Null)
    );
}

#[test]
fn a_setting_that_holds_a_group_of_settings_is_refused_with_the_reason() {
    for as_written in [
        "submodule",
        "attribute set of (submodule)",
        "attribute set of string",
        "lazy attribute set of string",
        "attribute set",
        "list of (submodule)",
        "open submodule of (JSON value)",
    ] {
        let kind = kind(as_written);
        assert!(!kind.can_be_written(), "{as_written} shouldn't be writable");
        assert_eq!(
            kind.why(),
            Some("holds a whole group of settings rather than one value"),
            "{as_written}"
        );
        let refused = value(as_written, &["something"]).expect_err("should be refused");
        assert!(
            refused.to_string().contains(as_written),
            "the refusal names the kind as nixpkgs wrote it: {refused}"
        );
    }
}

#[test]
fn the_other_kinds_slipway_wont_write_each_say_why() {
    for (as_written, why) in [
        ("package", "takes a piece of software rather than a value"),
        (
            "list of package",
            "takes a piece of software rather than a value",
        ),
        (
            "floating point number",
            "takes a decimal number, which Slipway can't write yet",
        ),
        (
            "unspecified value",
            "doesn't say what kind of value it takes",
        ),
        ("anything", "doesn't say what kind of value it takes"),
        (
            "string or list of string",
            "takes more than one kind of value, and Slipway can't tell which you meant",
        ),
    ] {
        let kind = kind(as_written);
        assert!(!kind.can_be_written(), "{as_written}");
        assert_eq!(kind.why(), Some(why), "{as_written}");
    }
}

// ---------------------------------------------------------------------------
// Setting one, which means writing it into Slipway's folder.
// ---------------------------------------------------------------------------

fn connected() -> (tempfile::TempDir, System, std::path::PathBuf) {
    let (root, system) = fixture::system(fixture::CHANNELS);
    let dir = fixture::managed(&system);
    State::default().config(&system).write_to(&dir).unwrap();
    (root, system, dir)
}

fn module(system: &System) -> String {
    std::fs::read_to_string(fixture::managed(system).join("default.nix")).unwrap()
}

fn path(name: &str) -> AttrPath {
    name.parse().unwrap()
}

fn words(said: &[&str]) -> Vec<String> {
    said.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn setting_something_turns_on_what_it_belongs_to_and_says_so() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();

    let setting = managed::set(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.ports"),
        &words(&["22", "2222"]),
    )
    .unwrap();

    assert_eq!(setting.change, Change::Made);
    assert_eq!(setting.module, path("services.openssh"));
    assert!(
        setting.turned_on,
        "the setting means nothing unless openssh is on, so it was turned on"
    );
    let written = module(&system);
    assert!(written.contains("services.openssh = {"), "{written}");
    assert!(written.contains("enable = true;"), "{written}");
    assert!(written.contains("ports = ["), "{written}");
    assert!(written.contains("2222"), "{written}");
}

#[test]
fn setting_the_same_thing_again_changes_nothing() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();
    let set = |said: &[&str]| {
        managed::set(
            &dir,
            &system,
            &listed.options,
            &path("services.openssh.ports"),
            &words(said),
        )
        .unwrap()
    };
    set(&["22"]);

    let again = set(&["22"]);

    assert_eq!(again.change, Change::AlreadyDone);
    assert!(!again.turned_on);
}

#[test]
fn a_setting_with_dots_in_its_name_is_written_the_way_a_person_would() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();

    managed::set(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.settings.PermitRootLogin"),
        &words(&["no"]),
    )
    .unwrap();

    let written = module(&system);
    assert!(
        written.contains("settings.PermitRootLogin = \"no\";"),
        "not a nest of sets, and not a quoted name: {written}"
    );
}

#[test]
fn turning_a_module_on_and_off_is_setting_its_enable() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();
    let enable = |said: &[&str]| {
        managed::set(
            &dir,
            &system,
            &listed.options,
            &path("programs.htop.enable"),
            &words(said),
        )
        .unwrap()
    };

    assert_eq!(enable(&["true"]).change, Change::Made);
    assert!(module(&system).contains("programs.htop = {"));

    assert_eq!(enable(&["false"]).change, Change::Made);
    assert!(!module(&system).contains("programs.htop"));
    assert_eq!(enable(&["false"]).change, Change::AlreadyDone);
}

#[test]
fn a_setting_nixos_doesnt_have_is_refused_with_somewhere_to_look() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();

    let refused = managed::set(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.prots"),
        &words(&["22"]),
    )
    .expect_err("no such setting");

    let reason = format!("{refused:#}");
    assert!(
        reason.contains("nothing on this computer has a setting called `services.openssh.prots`"),
        "{reason}"
    );
    assert!(reason.contains("search.nixos.org/options"), "{reason}");
}

#[test]
fn a_setting_slipway_cant_write_is_refused_with_the_reason() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();

    let refused = managed::set(
        &dir,
        &system,
        &listed.options,
        &path("programs.htop.settings"),
        &words(&["one"]),
    )
    .expect_err("a group of settings isn't one value");

    let reason = format!("{refused:#}");
    assert!(
        reason.contains("holds a whole group of settings"),
        "{reason}"
    );
    assert!(reason.contains("attribute set of anything"), "{reason}");
}

#[test]
fn a_value_of_the_wrong_kind_never_reaches_the_nix() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();
    let before = module(&system);

    let refused = managed::set(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.ports"),
        &words(&["ssh"]),
    )
    .expect_err("not a number");

    let reason = format!("{refused:#}");
    assert!(
        reason.contains("`services.openssh.ports` can't be set"),
        "{reason}"
    );
    assert!(reason.contains("whole number"), "{reason}");
    assert_eq!(module(&system), before);
    assert!(State::load(&dir).unwrap().modules.is_empty());
}

#[test]
fn putting_a_setting_back_leaves_what_it_belongs_to_on() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();
    managed::set(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.ports"),
        &words(&["2222"]),
    )
    .unwrap();

    managed::unset(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.ports"),
    )
    .unwrap();

    let written = module(&system);
    assert!(written.contains("services.openssh = {"), "{written}");
    assert!(!written.contains("ports"), "{written}");
}

#[test]
fn putting_back_something_that_was_never_set_says_what_can_be() {
    let (_root, system, dir) = connected();
    let listed = fixture::index();

    let refused = managed::unset(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.ports"),
    )
    .expect_err("nothing set on it");
    let reason = format!("{refused:#}");
    assert!(
        reason.contains("isn't setting anything on `services.openssh`"),
        "{reason}"
    );

    managed::set(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.banner"),
        &words(&["hello"]),
    )
    .unwrap();
    let refused = managed::unset(
        &dir,
        &system,
        &listed.options,
        &path("services.openssh.ports"),
    )
    .expect_err("that one wasn't set");
    let reason = format!("{refused:#}");
    assert!(
        reason.contains("slipway options services.openssh"),
        "{reason}"
    );
}

/// What the real settings of NixOS come to, as a count rather than as
/// particular ones: ignored by default because it reads this computer's own
/// copy of nixpkgs.
#[test]
#[ignore = "reads this computer's own copy of nixpkgs"]
fn most_of_nixoss_settings_can_be_read_and_a_good_many_written() {
    use std::process::Command;

    let found = Command::new("nix-instantiate")
        .args(["--find-file", "nixpkgs"])
        .output()
        .expect("nix-instantiate runs");
    let path = String::from_utf8(found.stdout).unwrap().trim().to_owned();
    let named = slipway_core::index::Named::new(
        std::path::PathBuf::from(path),
        "nixos-unstable".parse().unwrap(),
        None,
    );

    let answer = Command::new("nix-instantiate")
        .args([
            "--eval",
            "--json",
            "--strict",
            "--expr",
            &slipway_core::index::build::settings(&named),
        ])
        .output()
        .expect("nix-instantiate runs");
    assert!(
        answer.status.success(),
        "{}",
        String::from_utf8_lossy(&answer.stderr)
    );
    let settings: Vec<serde_json::Value> = serde_json::from_slice(&answer.stdout).unwrap();

    let writable = settings
        .iter()
        .filter(|option| {
            OptionType::read(option["type"].as_str().unwrap_or_default()).can_be_written()
        })
        .count();
    let share = writable * 100 / settings.len();
    assert!(
        share > 60,
        "only {share}% of {} settings could be written",
        settings.len()
    );
    println!(
        "{writable} of {} settings can be written ({share}%)",
        settings.len()
    );
}
