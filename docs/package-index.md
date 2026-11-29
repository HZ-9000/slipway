# Where Slipway's list of software comes from

Slipway has to answer three questions offline and quickly: what software is
there, what does each piece do, and which of NixOS's own built-in settings
sets a given piece up. This note records how it finds out, what the
alternatives cost, and what the choice gives up. It settles ORNG-31.

Everything below was measured on one laptop: NixOS 26.05, Nix 2.34.9,
nixpkgs at `/nix/store/7sa2x9c9566lfxkaxs36n3z4yayl5cy4-source`.

## The decision

Slipway builds its own list by asking Nix twice, and keeps the answer in
`~/.cache/slipway`. Nothing is built, nothing is downloaded, and no web
service is involved.

| how | time | most memory used | answer | entries |
| --- | --- | --- | --- | --- |
| **`nix eval` over the top-level names, with the parts of each package's description Slipway needs** | **15.9 s** | 2.0 GB | 6.1 MB of JSON | 24,284 packages |
| the same, split into four | 21 s | **0.87 GB** at a time | — | — |
| **`nix eval` over NixOS's settings** | **4.0 s** | 0.59 GB | 11 MB of JSON | 26,298 settings |
| `nix-env -qaP --json --meta` | 48 s | 6.5 GB | 398 MB of JSON | 100,136 |
| `nix search --json` | 3.5 s | 0.15 GB | 18 MB of JSON | 100,136 |

Slipway ships the split form of the first one. Four smaller questions take
five seconds longer than one big one and never need more than a gigabyte,
which matters on a laptop with eight — and on the three-gigabyte virtual
machines the tests boot. Splitting also gives something true to say while
the user waits: the list is built in four visible parts rather than one
long silence.

So a first run costs about twenty-five seconds and about fifteen megabytes
on disk. After that every question is answered from the file, which is why
`slipway search` can promise an answer inside a second and works with the
network unplugged.

## Why not the other two

`nix-env -qaP --json --meta` is the obvious command and the one
[search.nixos.org](https://search.nixos.org) grew from. It knows everything
Slipway wants. It also wanted 6.5 GB of memory to say it, which a laptop
with 8 GB would struggle with and a test machine would simply fail at. Most
of that cost buys entries Slipway doesn't want: of its 100,136 names, about
76,000 are inside collections like `python3Packages` and `haskellPackages`,
which are building blocks for other software rather than things a person
installs. Burying `firefox` under four hundred Haskell libraries makes
search worse, not better.

`nix search --json` is far cheaper, because Nix keeps its own cache of the
answer. But it reports only a name, a version and a description — no
licence. Slipway has to know which software isn't free software *before* it
offers it, so that it can say so in the results and ask before allowing it.
A list that can't mark unfree software can't do that, so this one can't be
the source. (It stays interesting for a future "search everything,
including the collections" mode, where the missing licence could be looked
up for one package at a time.)

Asking search.nixos.org instead was ruled out on principle rather than on
cost: Slipway describes *this* computer's software, which is whatever
nixpkgs the system is pinned to. A web service describes someone else's.
It would also stop working on a train.

## What Slipway asks for

**The software.** Import the nixpkgs the system is really built from, with
`allowUnfree`, `allowBroken` and `allowAliases = false`, walk its top-level
names, keep the ones that are packages, and read each one's name, version,
description, homepage, licence, whether it's free software, whether it's
marked broken, and the command it installs.

`allowUnfree` has to be on, and not as a convenience: with it off, merely
*looking* at `pkgs.vscode` fails, so every piece of unfree software would
quietly vanish from the list — the exact software Slipway most needs to be
able to warn about. Every field is read through `builtins.tryEval`, because
a handful of packages fail when you look at them and one of them shouldn't
cost the user the other 24,283.

**NixOS's settings.** `lib.optionAttrSetToDocList` over an empty NixOS
configuration gives every setting NixOS has, with its type, its default,
its description and the file that declares it. Defaults arrive already
written out as Nix, so Slipway never has to render a Nix value it didn't
write. 2,735 of those settings turn something on; 212 are `programs.<x>`
and 1,250 are `services.<x>`, and those are how Slipway knows that asking
for `steam` should turn on `programs.steam` rather than install a bare
package.

Neither question builds anything, so neither needs a Nix builder, a
network, or root.

## Which nixpkgs, and when the list is stale

The list is only true of one nixpkgs, so it's filed under that nixpkgs'
own name: `/nix/store/7sa2x9…-source` becomes the folder
`~/.cache/slipway/index/7sa2x9…`. That name is a hash of the contents, so a
different nixpkgs is always a different folder and there's no staleness to
detect — a changed channel is simply a list Slipway hasn't built yet. Old
folders are deleted once a new one is written.

Finding that path costs nothing on a system built from channels:
`nix-instantiate --find-file nixpkgs` prints it. On a system built from a
flake it takes a small evaluation — one to four seconds — which is fine
once but far too slow to repeat on every search. So that answer is
remembered too, filed under the size, timestamp and contents of the
system's `flake.lock`: while the lock hasn't changed, neither has the
answer.

A nixpkgs that isn't in the Nix store at all (someone pointing `nixpkgs`
at a working copy) can't be named this way. Slipway falls back to the path
and its timestamp, records that it did, and says plainly that the list may
be out of date and how to rebuild it. The alternative — pretending to know
— is worse.

## What this gives up

- **Collections aren't searchable.** Names inside `python3Packages` and
  friends aren't in the list. `slipway add python3Packages.requests` still
  works, because adding a package asks Nix about that one name directly;
  it just won't turn up in `slipway search`.
- **Overlays aren't in the list.** Slipway reads plain nixpkgs, so software
  a user's own overlay adds won't be found by search. It can still be added
  by name, for the same reason. The list is a way to find software, never
  the authority on what exists: that stays Nix's answer, asked just before
  anything is written.
- **"Popular first" isn't possible.** nixpkgs records nothing about how
  widely a package is used, and there's nothing offline to work it out
  from. Slipway ranks by how well a name matches, and then by how prominent
  it is — a top-level name beats a nested one, a short name beats a long
  one, something NixOS has a built-in setting for beats something it
  doesn't. That's a different claim from popularity and is described as
  such wherever it shows. A hand-written list of popular packages was
  considered and dropped: it would go out of date silently, and we couldn't
  say honestly where it came from.
- **The first search waits.** Twenty-five seconds, once per channel, with
  progress shown and an explanation first. Afterwards it's a file read.
