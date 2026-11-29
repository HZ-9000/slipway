let
  nixpkgs = /nix/store/7sa2x9c9566lfxkaxs36n3z4yayl5cy4-source;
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
  part = builtins.length names / 4 + 1;
  mine = lib.sublist (0 * part) part names;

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
