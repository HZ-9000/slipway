//! Folders laid out like a real system, for tests that need Slipway to find
//! one. Each test binary uses the parts of this it needs.
#![allow(dead_code)]

use std::{fs, path::PathBuf};

use slipway_core::system::{Probe, System};
use tempfile::TempDir;

/// What `/etc/os-release` says on a stable NixOS.
const OS_RELEASE: &str = r#"BUILD_ID="24.11.20241010.a1b2c3d"
ID=nixos
NAME=NixOS
PRETTY_NAME="NixOS 24.11 (Vicuna)"
VERSION_ID="24.11"
"#;

/// A `configuration.nix` that brings Slipway's folder in, as `slipway
/// connect` leaves one.
pub const CHANNELS: &str = r#"{ config, pkgs, ... }:

{
  imports = [
    ./slipway
    ./hardware-configuration.nix
  ];

  environment.systemPackages = [ pkgs.vim ];

  system.stateVersion = "24.11";
}
"#;

/// The same configuration before connecting.
pub const NOT_CONNECTED: &str = r#"{ config, pkgs, ... }:

{
  imports = [ ./hardware-configuration.nix ];

  system.stateVersion = "24.11";
}
"#;

/// A `flake.nix` naming one machine, as `slipway connect` leaves one.
pub const FLAKE: &str = r#"{
  inputs.slipway.url = "path:./slipway";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-24.11";

  outputs = { self, nixpkgs, slipway }: {
    nixosConfigurations.nixos = nixpkgs.lib.nixosSystem {
      modules = [ slipway.nixosModules.default ./configuration.nix ];
    };
  };
}
"#;

/// A folder laid out like a real system built from `configuration.nix`, and
/// what Slipway makes of it.
pub fn system(configuration: &str) -> (TempDir, System) {
    laid_out(configuration, None)
}

/// The same for a system built from a flake, which Slipway reads in its own
/// way.
pub fn flake_system(configuration: &str) -> (TempDir, System) {
    laid_out(configuration, Some(FLAKE))
}

fn laid_out(configuration: &str, flake: Option<&str>) -> (TempDir, System) {
    let root = TempDir::new().unwrap();
    let dir = root.path().join("etc/nixos");
    fs::create_dir_all(&dir).unwrap();
    fs::write(root.path().join("etc/os-release"), OS_RELEASE).unwrap();
    fs::write(dir.join("configuration.nix"), configuration).unwrap();
    fs::write(dir.join("hardware-configuration.nix"), "{ }\n").unwrap();
    if let Some(flake) = flake {
        fs::write(dir.join("flake.nix"), flake).unwrap();
    }

    let system = Probe {
        root: root.path().to_owned(),
        config: None,
    }
    .system()
    .expect("the fixture looks like NixOS");
    (root, system)
}

/// `NIX_CONFIG` outranks Nix's configuration files, so a shell that sets it
/// speaks for the fixture's features instead of the fixture.
pub fn host_sets_nix_config() -> bool {
    std::env::var_os("NIX_CONFIG").is_some_and(|value| !value.is_empty())
}

/// Slipway's folder in that system, whether or not it's there yet.
pub fn managed(system: &System) -> PathBuf {
    slipway_core::config::managed_dir(&system.config.dir)
}

// ---------------------------------------------------------------------------
// A list of software and settings, for tests that need one without going
// near Nix. Everything in it is real: these are the names, versions,
// descriptions and option types nixpkgs 26.05 has, trimmed to the handful
// that pin a rule.
// ---------------------------------------------------------------------------

use slipway_core::{
    config::Channel,
    index::{Index, Named, OptionDoc, Package},
};

/// The package set the made-up list came from, as if it were in the store.
pub fn named() -> Named {
    Named::new(
        PathBuf::from("/nix/store/7sa2x9c9566lfxkaxs36n3z4yayl5cy4-source"),
        "nixos-24.11".parse::<Channel>().unwrap(),
        Some("a1b2c3d".to_owned()),
    )
}

/// The list itself.
pub fn index() -> Index {
    Index::from_parts(named().about(), packages(), options())
}

/// Chosen to cover each rule that decides a package's fate:
///
/// * `firefox`, `firefox-esr`, `firefoxpwa` — one name that is a prefix of
///   the others, and `firefox-esr` calls itself `firefox`.
/// * `htop`, `git` — a setting named after the package.
/// * `openssh` — a setting named after it, but a service rather than a
///   program.
/// * `atuin` — both, so one has to win.
/// * `steam`, `vscode` — not free software, with and without a setting.
/// * `alexandria` — marked broken.
/// * `adwaita-icon-theme` — no description at all.
/// * `gitAndTools.git`, `python3Packages.requests` — inside a collection,
///   where a setting named after the last part means nothing.
fn packages() -> Vec<Package> {
    let mut listed = vec![
        package("firefox", "firefox", "159.0.1", BROWSER),
        package("firefox-esr", "firefox", "153.6.0esr", BROWSER),
        package(
            "firefoxpwa",
            "firefoxpwa",
            "2.18.2",
            "Tool to install, manage and use Progressive Web Apps (PWAs) in Mozilla Firefox (native component)",
        ),
        package("git", "git", "2.54.0", "Distributed version control system"),
        package("htop", "htop", "3.5.1", "Interactive process viewer"),
        package(
            "openssh",
            "openssh",
            "10.6p1",
            "Implementation of the SSH protocol",
        ),
        package(
            "atuin",
            "atuin",
            "18.15.2",
            "Replacement for a shell history which records additional commands context with optional encrypted synchronization between machines",
        ),
        package("hello", "hello", "2.12.3", HELLO),
        package(
            "gitAndTools.git",
            "git",
            "2.54.0",
            "Distributed version control system",
        ),
        package(
            "python3Packages.requests",
            "requests",
            "2.32.3",
            "Simple, yet elegant HTTP library",
        ),
    ];

    let mut steam = package(
        "steam",
        "steam",
        "1.0.0.85",
        "Digital distribution platform",
    );
    steam.unfree = true;
    steam.license = Some("unfreeRedistributable".to_owned());

    let mut vscode = package(
        "vscode",
        "vscode",
        "1.144.0",
        "Code editor developed by Microsoft",
    );
    vscode.unfree = true;
    vscode.license = Some("unfree".to_owned());
    vscode.main_program = Some("code".to_owned());

    let mut broken = package(
        "alexandria",
        "alexandria",
        "0.13.1",
        "Minimalistic cross-platform eBook reader",
    );
    broken.broken = true;

    let mut undescribed = package("adwaita-icon-theme", "adwaita-icon-theme", "50.0", "");
    undescribed.description = None;

    listed.extend([steam, vscode, broken, undescribed]);
    listed
}

const BROWSER: &str = "Web browser built from Firefox source tree";
const HELLO: &str = "Program that produces a familiar, friendly greeting";

fn package(attr: &str, pname: &str, version: &str, description: &str) -> Package {
    Package {
        attr: attr.parse().unwrap(),
        pname: Some(pname.to_owned()),
        version: Some(version.to_owned()),
        description: Some(description.to_owned()),
        homepage: Some(format!("https://example.invalid/{pname}")),
        license: Some("mit".to_owned()),
        unfree: false,
        broken: false,
        main_program: Some(pname.to_owned()),
        // Worked out by `Index::from_parts` from the settings below.
        modules: Vec::new(),
    }
}

/// Real option names and real type strings, including the awkward ones:
/// `programs.git-worktree-switcher` sits right after `programs.git` and
/// must not be mistaken for one of its settings, and the types cover every
/// kind Slipway can write as well as several it refuses.
fn options() -> Vec<OptionDoc> {
    [
        ("programs.atuin.enable", BOOL, "Whether to enable atuin."),
        ("programs.git.enable", BOOL, "Whether to enable git."),
        ("programs.git.lfs.enable", BOOL, "Whether to enable Git LFS."),
        ("programs.git.package", "package", "The git package to use."),
        (
            "programs.git-worktree-switcher.enable",
            BOOL,
            "Whether to enable git-worktree-switcher.",
        ),
        ("programs.htop.enable", BOOL, "Whether to enable htop."),
        (
            "programs.htop.settings",
            "attribute set of anything",
            "Settings written to htoprc.",
        ),
        ("programs.steam.enable", BOOL, "Whether to enable steam."),
        (
            "programs.steam.remotePlay.openFirewall",
            BOOL,
            "Whether to open the firewall for Steam Remote Play.",
        ),
        ("services.atuin.enable", BOOL, "Whether to enable atuin."),
        ("services.openssh.enable", BOOL, OPENSSH),
        (
            "services.openssh.ports",
            "list of 16 bit unsigned integer; between 0 and 65535 (both inclusive)",
            "Specifies on which ports the SSH daemon listens.",
        ),
        (
            "services.openssh.banner",
            "null or string",
            "Message to display to the remote user before authentication happens.",
        ),
        (
            "services.openssh.settings.PermitRootLogin",
            r#"one of "yes", "without-password", "prohibit-password", "forced-commands-only", "no""#,
            "Whether the root user can log in using ssh.",
        ),
        (
            "services.openssh.settings.MaxAuthTries",
            "null or signed integer",
            "Specifies the maximum number of authentication attempts permitted per connection.",
        ),
        ("services.picom.enable", BOOL, "Whether to enable picom."),
        (
            "services.picom.activeOpacity",
            "floating point number",
            "Opacity of active windows.",
        ),
    ]
    .into_iter()
    .map(|(name, type_text, description)| option(name, type_text, description))
    .collect()
}

const BOOL: &str = "boolean";
const OPENSSH: &str =
    "Whether to enable the OpenSSH secure shell daemon, which allows secure remote logins.";

fn option(name: &str, type_text: &str, description: &str) -> OptionDoc {
    OptionDoc {
        path: name.parse().unwrap(),
        type_text: type_text.to_owned(),
        description: Some(description.to_owned()),
        default_text: Some(if type_text == BOOL {
            "false".to_owned()
        } else {
            "null".to_owned()
        }),
        example_text: None,
        declared_in: vec!["nixos/modules/example.nix".to_owned()],
        read_only: false,
    }
}
