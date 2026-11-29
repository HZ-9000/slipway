let
  nixpkgs = /nix/store/7sa2x9c9566lfxkaxs36n3z4yayl5cy4-source;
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
