# This file is managed by Slipway.
#
# Slipway rewrites it whenever you change your setup, so edits made here
# will be lost. Put your own changes in /etc/nixos/configuration.nix
# instead; NixOS combines them with the settings here.
#
# Packages and options here are chosen from the nixos-unstable channel.

# A NixOS module: NixOS calls this function with your package set (`pkgs`)
# and merges the settings it returns into the rest of your configuration.
{ lib, pkgs, ... }:

{
  # Software installed for everyone on this computer. Each `pkgs.<name>`
  # is one package; add or remove them with `slipway add` and
  # `slipway remove`.
  environment.systemPackages = [
    pkgs.vscode
  ];

  # This is how NixOS installs steam: as well as the software it
  # sets up the permissions, services and settings steam needs,
  # which installing the package on its own wouldn't.
  # `slipway remove steam` turns it back off.
  # Turns on `programs.steam`.
  # What it does, and every option it has: https://search.nixos.org/options?query=programs.steam
  programs.steam = {
    enable = true;
  };

  # Some of the software above isn't free software: its licence doesn't let
  # everyone read, change and pass on the source. NixOS refuses to build
  # software like that unless it's told otherwise, so these names — and only
  # these — are allowed through. `slipway disallow <name>` takes one off.
  nixpkgs.config.allowUnfreePredicate = lib.mkDefault (
    package:
    builtins.elem (lib.getName package) [
      "steam"
      "steam-unwrapped"
      "vscode"
    ]
  );
}
