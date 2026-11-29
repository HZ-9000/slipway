# Slipway
a GUI/TUI for building and configuring NixOS flakes for installation.

## Usage 

```
slipway detect             # show the NixOS version, channel, system config and Nix features
slipway connect            # connect your system config to Slipway (shows the change, asks first)
slipway search <words>     # find software by name, or by what it does
slipway add <package>      # add a package, then rewrite the Nix that installs it
slipway remove <name>      # remove something slipway added
slipway list               # list what slipway looks after, one per line
slipway options <setting>  # show the settings NixOS has for something
slipway set <setting> <value>...   # change one of them
slipway unset <setting>    # put one back to what NixOS does by default
slipway allow <package>    # allow software that isn't free software
slipway disallow <name>    # stop allowing it
slipway index              # show what slipway knows about the available software
slipway check              # check the setup, and that NixOS can still read and build it
slipway configure --init   # create ~/.config/slipway
```

Every command that reads the system takes `--config <path>` for a setup that
isn't in `/etc/nixos`.

## What slipway writes

Slipway keeps everything it manages in a `slipway` folder beside your own
system configuration, which is `/etc/nixos/slipway` on most computers:

- `default.nix`, and `flake.nix` on a system built from a flake, is the
  NixOS module it generates. Your configuration imports it (that one line is
  what `slipway connect` adds), and slipway rewrites it whenever you change
  something, so edits made there are lost.
- `state.json` is what you asked for: the packages, the settings slipway
  turned on, and the software you allowed although it isn't free software.
  It is the only file there that isn't Nix, and the one `slipway list`
  reads. Keeping it beside the generated Nix means the list travels with
  the configuration — in git, in a backup, or on a copy of `/etc/nixos` —
  rather than living in one user's home. Slipway's list of *available*
  software is a cache and lives in `~/.cache/slipway` instead, because it
  can always be worked out again.

## Finding software

`slipway search` looks through everything the computer's channel can
install — around 24,000 pieces of software — by name, by what the software
calls itself, and by what its description says:

```
$ slipway search process viewer
htop            3.5.1   Interactive process viewer  [NixOS sets this up itself: programs.htop]
epilys-bb       0.4.4   Clean, simple, and fast process viewer
nvitop          1.7.0   Interactive NVIDIA-GPU process viewer
```

The first word of every line is the name `slipway add` takes.

That list is built by asking Nix twice and kept in `~/.cache/slipway`
(`$XDG_CACHE_HOME/slipway` if that is set). Building it takes about
twenty-five seconds and thirteen megabytes, once per channel: afterwards
every question is answered from the file, in well under a second and with
the network unplugged. `slipway search` builds it if it hasn't been built;
`slipway index` says what is in it, and `slipway index --rebuild` goes
through everything again. `docs/package-index.md` records how it is built
and what the alternatives cost.

Three things that list deliberately leaves out:

- **Collections.** Names inside `python3Packages` and friends aren't
  searchable. `slipway add python3Packages.requests` still works, because
  adding a package asks Nix about that one name.
- **Software your own overlays add.** The list describes plain nixpkgs.
  Again, adding by name still works: the list is how you *find* software,
  and Nix is always asked about the name itself just before anything is
  written.
- **Popularity.** nixpkgs records nothing about how widely anything is
  used, and there's nothing offline to work it out from. Results are
  ordered by how well the name matches, and then by how prominent it is: a
  name the channel holds directly beats one inside a collection, a short
  name beats a long one, and something NixOS has a setting for beats
  something it doesn't.

## Settings, rather than bare packages

NixOS has built-in settings for a few hundred pieces of software:
`programs.steam`, `services.openssh`, and so on. Turning one on installs
the software *and* sets up the permissions, services and firewall rules it
needs, which adding the package on its own doesn't. So when NixOS has one,
`slipway add` offers it:

```
$ slipway add htop
NixOS has a setting of its own for this, `programs.htop`. Turning it on
installs htop and sets up the permissions, services and settings it needs,
which adding the package on its own wouldn't.

Turn it on? (`n` adds the software on its own) [Y/n]
```

Slipway asks rather than simply doing it, because the match is made from
the names: `programs.fuse` exists and installs nothing called fuse.
`--package-only` skips the question and adds the plain package;
`--module <setting>` picks a different setting; `--yes` answers yes.

Whichever way it goes in, it comes out by the name you asked for:
`slipway remove htop` takes away `programs.htop`, and `slipway list` shows
`htop`.

`slipway options <setting>` lists what can be changed on one of those
settings, with the kind of value each takes in plain language, and
`slipway set` changes one:

```
$ slipway options services.openssh
services.openssh.enable  yes or no               Whether to enable the OpenSSH secure shell daemon
services.openssh.ports   any number of a whole number from 0 to 65535   Specifies on which ports the SSH daemon listens
$ slipway set services.openssh.ports 22 2222
Set services.openssh.ports to 22 2222.
That also turned `services.openssh` on, since the setting belongs to it.
```

Several values make a list, so nothing needs quoting or splitting on
commas. About four in five of NixOS's 26,000 settings take a value Slipway
can write; the rest hold whole groups of settings, or a piece of software,
or something NixOS doesn't describe, and `slipway set` says so rather than
guessing:

```
  error: `programs.htop.settings` can't be set to that: this setting holds a
  whole group of settings rather than one value
```

## Software that isn't free software

NixOS refuses to build software whose licence doesn't let everyone read,
change and pass on the source, unless it is told otherwise. Slipway keeps a
list of the ones you have said yes to, and nothing else is allowed:

```nix
  nixpkgs.config.allowUnfreePredicate = lib.mkDefault (
    package:
    builtins.elem (lib.getName package) [
      "steam"
      "steam-unwrapped"
    ]
  );
```

`slipway add steam` explains what unfree means and asks before adding
anything to that list, and `slipway remove steam` takes the allowance away
with the software. The names in it are the ones NixOS checks licences
against, which aren't always the name you asked for — allowing `steam`
means allowing `steam-unwrapped`, the part that carries the licence — so
Slipway asks Nix which names it will stop at and lists them all at once.
`lib.mkDefault` is there so a configuration that already sets `allowUnfree`
itself keeps working: its own answer wins, with no complaint about two
definitions of the same thing.

`slipway add` asks Nix whether the name is a package before it writes
anything, using the same package set the computer is built from, so a typo
is refused there and then rather than left for the next rebuild to find —
with the names you probably meant:

```
  error: there's no package called `fierfox` in the nixos-26.05 channel.
         Did you mean `firefox`, `firefox-esr`, `firefoxpwa`?
```

`slipway check` goes over the lot: the folder, the list, the Nix generated
from it, the line that brings it in, and whether Nix can read and build the
whole configuration. It changes nothing, and says what a rebuild would
build. A problem it finds is reported as what went wrong, what it affects
and what to try next:

```
  PROBLEM  Nix can read your system setup
           `networking.hostName` is set twice in the same file
           Affects: /etc/nixos/configuration.nix, line 11
           Try:     take one of the two out; Nix won't choose between them.
```

Nix's own explanation is kept word for word behind `slipway check --details`,
for a problem Slipway doesn't recognise or a user who wants the stack trace.

All logic lives in the `slipway-core` crate (`crates/slipway-core`); the
`slipway` binary is a thin CLI over it so the TUI and GUI can share it.

## Development

Slipway is plain Rust with no system dependencies:

```
cargo build --workspace
cargo test --workspace
```

`nix develop` gives you the pinned toolchain plus a `nix` for the tests to
talk to, but it isn't required.

Nothing in `cargo test` runs Nix or reads a real nixpkgs. Two tests do, and
are ignored by default; run them by hand after changing either of the two
questions Slipway asks Nix for its list of software:

```
cargo test --workspace -- --ignored
```

Generated Nix is compared against golden files, including the two questions
themselves (`crates/slipway-core/tests/golden/index`). After an intended
change, regenerate them and check `nixfmt` is still happy:

```
UPDATE_GOLDEN=1 cargo test -p slipway-core --test config
UPDATE_GOLDEN=1 cargo test -p slipway-core --test index
```

`nix flake check` also boots NixOS VMs and runs Slipway against the fixture
configurations in `tests/vm/fixtures`. Those checks need a Linux builder
(with KVM, or they're very slow), so on macOS `nix flake check` skips them;
run one directly with `nix build .#checks.x86_64-linux.vm-fresh-flake -L`.
Two of them go through a whole nixpkgs inside the VM, which is the only
place that whole path gets exercised. A flake only sees files git knows
about, so `git add` anything new before running them, or the build will
fail on a module it can't find.
Fixtures are snapshots of a real `/etc/nixos`, so leave their formatting as
a person or `nixos-generate-config` would have written it.

Slipway drives Nix through its command line rather than linking its C API.
That keeps one binary working against whatever Nix a machine has: the C
libraries carry the full version in their SONAME (`libnixstorec.so.2.35.6`)
and wrap C++ with no stable ABI, so linking them would pin Slipway to a
single Nix patch release.
