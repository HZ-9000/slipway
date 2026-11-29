//! Slipway's managed folder: the software it has been asked to look after,
//! the settings of NixOS's own it has turned on, the Nix it writes for the
//! lot, and what can go wrong with any of it.
//!
//! Nothing here prints or asks. A change that needs an answer from the user
//! — which of NixOS's settings to turn on, whether to allow software that
//! isn't free — is worked out first and made second, the way
//! [`crate::plan_connection`] and [`crate::connect`] are, so that the
//! asking belongs to whatever is talking to the user. Every change itself
//! is the same two steps, write the Nix and then save the list, and every
//! message says what the user can do about it.

use std::{collections::BTreeSet, fmt, fs, path::Path};

use anyhow::{Context as _, Result, bail};

use crate::{
    config::{self, AttrPath},
    index::{Catalogue, Licences, Package},
    nix::eval::Target,
    package::{Holds, PackageName, PackageSet},
    state::{ModuleChoice, State},
    system::System,
    wire,
};

/// The file NixOS reads the managed folder through.
const MODULE_FILE: &str = "default.nix";

/// What a change came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The folder was rewritten.
    Made,
    /// It already said that, so nothing was written.
    AlreadyDone,
}

/// Takes `name` off the list and rewrites the Nix without it.
///
/// `name` is whatever `slipway list` shows, which is what the user asked
/// for: a package name, or the name of one of NixOS's settings where that
/// is what Slipway turned on instead. Asking for software by name and
/// getting a setting is Slipway's own doing, so taking it away by that same
/// name has to work.
///
/// Fails when Slipway isn't looking after it, since a package the user's own
/// configuration installs has to come out of that configuration instead.
pub fn remove(dir: &Path, system: &System, name: &str) -> Result<Change> {
    require_in_use(dir, system)?;

    let mut state = State::load(dir)?;
    let package = name.parse::<PackageName>().ok();

    let removed = if let Some(package) = &package
        && state.packages.remove(package)
    {
        state.unfree.remove(package);
        true
    } else if let Some(path) = turned_on_for(&state, name) {
        if let Some(installs) = state
            .modules
            .remove(&path)
            .and_then(|choice| choice.installs)
        {
            state.unfree.remove(&installs);
        }
        true
    } else {
        false
    };

    if !removed {
        bail!(
            "Slipway isn't looking after `{name}`, so there's nothing for it to remove; `slipway list` shows what it does look after, and anything else on this computer comes from your own settings"
        );
    }

    write(dir, system, &state)?;
    Ok(Change::Made)
}

/// The setting `name` turned on: either the setting itself, or the one
/// turned on in place of installing a package of that name.
fn turned_on_for(state: &State, name: &str) -> Option<AttrPath> {
    if let Ok(path) = name.parse::<AttrPath>()
        && state.modules.contains_key(&path)
    {
        return Some(path);
    }

    let package = name.parse::<PackageName>().ok()?;
    state
        .modules
        .iter()
        .find(|(_, choice)| choice.installs.as_ref() == Some(&package))
        .map(|(path, _)| path.clone())
}

/// One thing Slipway looks after on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Looked {
    /// A package, installed as itself.
    Package(PackageName),
    /// One of NixOS's own settings, turned on — in place of installing a
    /// package when it says which.
    Module {
        path: AttrPath,
        installs: Option<PackageName>,
    },
}

impl Looked {
    /// What the user asked for, which is the name that takes it away again.
    #[must_use]
    pub fn asked_for(&self) -> String {
        match self {
            Self::Package(package) => package.to_string(),
            Self::Module { path, installs } => installs
                .as_ref()
                .map_or_else(|| path.to_string(), ToString::to_string),
        }
    }

    /// What it came to, in a few words, for a listing that has room.
    #[must_use]
    pub fn became(&self) -> String {
        match self {
            Self::Package(_) => "a package".to_owned(),
            Self::Module { path, installs: _ } => format!("NixOS's own `{path}`"),
        }
    }
}

impl fmt::Display for Looked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.asked_for())
    }
}

/// Everything Slipway looks after in `dir`, by the name it was asked for.
pub fn looked_after(dir: &Path, system: &System) -> Result<Vec<Looked>> {
    require_in_use(dir, system)?;
    let state = State::load(dir)?;

    let mut everything: Vec<Looked> = state
        .packages
        .into_iter()
        .map(Looked::Package)
        .chain(
            state
                .modules
                .into_iter()
                .map(|(path, choice)| Looked::Module {
                    path,
                    installs: choice.installs,
                }),
        )
        .collect();
    everything.sort_by_key(Looked::asked_for);
    Ok(everything)
}

/// Writes the Nix first and saves the list second, so a change that is
/// interrupted leaves the two disagreeing rather than a half-written file.
/// [`check`] says so when they disagree, and adding or removing anything
/// puts them back in step.
fn write(dir: &Path, system: &System, state: &State) -> Result<()> {
    state.config(system).write_to(dir)?;
    state.save(dir)
}

/// What [`check`] looks at, in the order it looks.
const EVERYTHING: [&str; 6] = [IN_PLACE, READABLE, UP_TO_DATE, IN_USE, READS, BUILDS];

const IN_PLACE: &str = "Slipway's folder is where it should be";
const READABLE: &str = "Slipway can read what it's looking after";
const UP_TO_DATE: &str = "Slipway's settings match that list";
const IN_USE: &str = "your system setup uses Slipway";
const READS: &str = "Nix can read your system setup";
const BUILDS: &str = "everything your system needs is ready to build";

/// One thing [`check`] looked at.
#[derive(Debug)]
pub struct Check {
    /// What was looked at, as something to show the user.
    pub what: &'static str,
    pub outcome: Outcome,
    /// Something more that was learned on the way, such as what a dry build
    /// would build. Worth showing beside a check that passed.
    pub note: Option<String>,
}

#[derive(Debug)]
pub enum Outcome {
    Passed,
    /// What is wrong, and what the user can do about it. A problem Nix
    /// reported is a [`crate::nix::eval::Failure`] underneath, so a
    /// front-end that wants the parts of it — which step, why, what Nix
    /// said — can ask for them with `downcast_ref`.
    Failed(anyhow::Error),
    /// Not looked at, because something earlier went wrong.
    NotChecked,
}

/// Everything [`check`] looked at, in order.
#[derive(Debug, Default)]
pub struct Report {
    checks: Vec<Check>,
}

impl Report {
    #[must_use]
    pub fn checks(&self) -> &[Check] {
        &self.checks
    }

    /// Whether nothing went wrong.
    #[must_use]
    pub fn passed(&self) -> bool {
        !self
            .checks
            .iter()
            .any(|check| matches!(check.outcome, Outcome::Failed(_)))
    }

    /// Records one outcome, and says whether to carry on.
    fn ran(&mut self, what: &'static str, result: Result<()>) -> bool {
        self.ran_with(what, result.map(|()| None))
    }

    /// The same, keeping whatever the check learned worth passing on.
    fn ran_with(&mut self, what: &'static str, result: Result<Option<String>>) -> bool {
        let passed = result.is_ok();
        let (outcome, note) = match result {
            Ok(note) => (Outcome::Passed, note),
            Err(err) => (Outcome::Failed(err), None),
        };
        self.checks.push(Check {
            what,
            outcome,
            note,
        });
        passed
    }

    /// Fills in the checks that weren't reached.
    fn rest(mut self) -> Self {
        for what in EVERYTHING.iter().skip(self.checks.len()) {
            self.checks.push(Check {
                what,
                outcome: Outcome::NotChecked,
                note: None,
            });
        }
        self
    }
}

/// Looks over the whole setup without changing any of it: Slipway's folder,
/// the list in it, the Nix it generated, the one line that brings it in, and
/// what Nix makes of the lot.
///
/// Each check takes the ones before it as given, so the first thing to go
/// wrong ends the run: everything after it would only report the same
/// problem again.
pub fn check(dir: &Path, system: &System) -> Report {
    let mut report = Report::default();

    if !report.ran(IN_PLACE, in_place(dir)) {
        return report.rest();
    }
    if !report.ran(READABLE, State::load(dir).map(drop)) {
        return report.rest();
    }
    if !report.ran(UP_TO_DATE, up_to_date(dir, system)) {
        return report.rest();
    }
    if !report.ran(IN_USE, require_in_use(dir, system)) {
        return report.rest();
    }

    // Both of the questions left are about the same configuration, and
    // working out how to ask them costs a question of its own.
    let target = match Target::for_system(system) {
        Ok(target) => target,
        Err(failure) => {
            report.ran(READS, Err(failure.into()));
            return report.rest();
        }
    };

    let read = target.evaluate().map(drop).map_err(anyhow::Error::from);
    if !report.ran(READS, read) {
        return report.rest();
    }

    // What a dry build would build is worth repeating: it is the nearest
    // thing to a preview of the rebuild the user is about to run.
    let built = target
        .dry_build()
        .map(|planned| Some(planned.to_string()))
        .map_err(anyhow::Error::from);
    report.ran_with(BUILDS, built);
    report
}

/// Checks the managed folder is there and is Slipway's own work.
fn in_place(dir: &Path) -> Result<()> {
    let module = dir.join(MODULE_FILE);
    let contents = match fs::read_to_string(&module) {
        Ok(contents) => contents,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => bail!(
            "{} isn't there, so Slipway isn't set up on this computer yet; run `slipway connect` to set it up",
            module.display()
        ),
        Err(err) => {
            return Err(err).with_context(|| format!("couldn't read {}", module.display()));
        }
    };
    if !config::is_managed(&contents) {
        bail!(
            "{} wasn't written by Slipway, so Slipway won't go near it; move it out of {} and run `slipway connect` again",
            module.display(),
            dir.display()
        );
    }
    Ok(())
}

/// Checks the Nix in the folder is what the list comes to, so a rebuild
/// installs what `slipway list` says it will.
fn up_to_date(dir: &Path, system: &System) -> Result<()> {
    let wanted = State::load(dir)?.config(system);
    for file in wanted.render() {
        let path = dir.join(file.name);
        let found = fs::read_to_string(&path)
            .with_context(|| format!("couldn't read {}", path.display()))?;
        if found != file.contents {
            bail!(
                "{} isn't what Slipway would write for the packages it's looking after, so a rebuild wouldn't install what `slipway list` shows; adding or removing any package writes it again",
                path.display()
            );
        }
    }
    Ok(())
}

/// Fails unless the user's configuration brings the managed folder in,
/// since packages written somewhere nothing reads wouldn't be installed.
///
/// Every change checks this first. [`crate::add`] checks it too, before
/// asking Nix anything, so a computer that isn't set up hears about that
/// rather than about Nix.
pub fn require_in_use(dir: &Path, system: &System) -> Result<()> {
    if wire::plan(&system.config, dir)?.is_some() {
        bail!(
            "{} doesn't bring in {}, so nothing Slipway installs would reach this computer; run `slipway connect` first",
            system.config.entry.display(),
            dir.display()
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Planning what adding something would come to, so a front-end can show it
// and ask before anything is written. Nothing here prints or prompts: the
// shape is the same as `plan_connection` and `connect` next door.
// ---------------------------------------------------------------------------

/// What Slipway has to go on when it plans a change.
///
/// Only `available` is required, and it is the one that decides: the list
/// of software is how a name is *understood* — what it does, whether NixOS
/// has a setting for it, whether it's free software — but whether the name
/// is a package at all is always Nix's answer, asked fresh.
pub struct Knowledge<'a> {
    pub available: &'a dyn PackageSet,
    pub catalogue: Option<&'a Catalogue>,
    pub licences: Option<&'a dyn Licences>,
}

/// How the user wants something installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prefer {
    /// However it is best installed: through NixOS's own setting for it
    /// when there is one, and as a package otherwise.
    Auto,
    /// Through this setting of NixOS's.
    Module(AttrPath),
    /// As a package, and nothing else.
    BarePackage,
}

/// How something would be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// By turning on one of NixOS's settings, which installs the software
    /// and sets up what it needs.
    Module {
        path: AttrPath,
        installs: PackageName,
    },
    /// By adding it to the packages installed for everyone.
    Package(PackageName),
}

impl fmt::Display for Install {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Module { path, .. } => write!(f, "NixOS's own `{path}`"),
            Self::Package(package) => write!(f, "the package `{package}`"),
        }
    }
}

/// Software that isn't free software, and what saying yes to it means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfree {
    /// What was asked for.
    pub package: PackageName,
    /// The names NixOS would be allowed to build, which aren't always just
    /// the one asked for.
    pub names: BTreeSet<String>,
    /// The licence, in nixpkgs' own shorthand.
    pub license: Option<String>,
}

impl Unfree {
    /// What saying yes to this means, in plain language.
    #[must_use]
    pub fn what_it_means(&self) -> String {
        let also: Vec<&str> = self
            .names
            .iter()
            .map(String::as_str)
            .filter(|name| *name != self.package.as_str())
            .collect();
        let and_also = if also.is_empty() {
            String::new()
        } else {
            format!(
                " NixOS counts {} as part of it, so {} allowed too.",
                also.iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(" and "),
                if also.len() == 1 {
                    "that is"
                } else {
                    "those are"
                }
            )
        };

        format!(
            "`{}` isn't free software: its licence doesn't let everyone read, change and pass on the source. NixOS won't build software like that unless you say so. Saying yes allows this and nothing else — not all non-free software.{and_also}",
            self.package
        )
    }
}

/// What adding something would come to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddPlan {
    /// How it would be installed.
    pub install: Install,
    /// Why, when that isn't simply "it's a package".
    pub why: Option<String>,
    /// The licence question, when there is one to ask. A front-end must
    /// ask it before calling [`apply_add`]; the core neither prints nor
    /// prompts.
    pub unfree: Option<Unfree>,
    /// Other ways it could be installed, for a front-end to offer.
    pub alternatives: Vec<Install>,
    /// Where it's documented.
    pub doc_url: Option<String>,
    /// Whether Slipway's list of software had anything to say about this
    /// name. Without it there is no way to know whether NixOS has a setting
    /// of its own for the software or whether it's free software, which is
    /// worth saying to whoever is adding it.
    pub listed: bool,
    /// Whether it is already installed that way, so there's nothing to do.
    pub already_done: bool,
}

/// Works out what adding `request` would come to, without writing anything.
///
/// Fails in plain language when the name isn't a package this computer's
/// channel has, suggesting near misses when Slipway's list of software can
/// offer any.
pub fn plan_add(
    dir: &Path,
    system: &System,
    known: &Knowledge<'_>,
    request: &PackageName,
    prefer: &Prefer,
) -> Result<AddPlan> {
    require_in_use(dir, system)?;
    let state = State::load(dir)?;
    let listed = known
        .catalogue
        .and_then(|catalogue| catalogue.package(request));

    match known
        .available
        .holds(request)
        .with_context(|| format!("couldn't check whether `{request}` is a package"))?
    {
        Holds::Package => {}
        Holds::SomethingElse => bail!(
            "`{request}` is part of the {} channel, but it isn't a package you can install; `slipway search {request}` shows what is",
            system.channel
        ),
        Holds::Nothing => bail!(
            "there's no package called `{request}` in the {} channel{}",
            system.channel,
            near_misses(known.catalogue, request)
        ),
    }

    let candidates: Vec<AttrPath> = listed
        .map(|package| package.modules.clone())
        .unwrap_or_default();
    let install = match prefer {
        Prefer::BarePackage => Install::Package(request.clone()),
        Prefer::Module(path) => {
            if let Some(catalogue) = known.catalogue
                && !catalogue.module_exists(path)
            {
                bail!(
                    "NixOS has no setting called `{path}` to turn on; `slipway options {path}` would say so too, and {} lists them all",
                    crate::index::doc_url(path)
                );
            }
            Install::Module {
                path: path.clone(),
                installs: request.clone(),
            }
        }
        Prefer::Auto => match candidates.first() {
            Some(path) => Install::Module {
                path: path.clone(),
                installs: request.clone(),
            },
            None => Install::Package(request.clone()),
        },
    };

    let why = match &install {
        // Someone who asked for software by name and got a setting turned
        // on instead is owed the reason, and the reason is a good one.
        Install::Module { path, .. } => Some(format!(
            "NixOS has a setting of its own for this, `{path}`. Turning it on installs {request} and sets up the permissions, services and settings it needs, which adding the package on its own wouldn't."
        )),
        Install::Package(_) => None,
    };

    let mut alternatives: Vec<Install> = candidates
        .iter()
        .filter(|path| match &install {
            Install::Module { path: chosen, .. } => *path != chosen,
            Install::Package(_) => true,
        })
        .map(|path| Install::Module {
            path: path.clone(),
            installs: request.clone(),
        })
        .collect();
    if matches!(install, Install::Module { .. }) {
        alternatives.push(Install::Package(request.clone()));
    }

    let already_done = match &install {
        Install::Module { path, .. } => state.modules.contains_key(path),
        Install::Package(package) => state.packages.contains(package),
    };

    Ok(AddPlan {
        unfree: (!already_done)
            .then(|| licence_question(known, listed, request, &state))
            .flatten(),
        install,
        why,
        alternatives,
        doc_url: listed.map(Package::doc_url),
        listed: listed.is_some(),
        already_done,
    })
}

/// Makes the change `plan` describes. A plan with a licence question in it
/// is only to be applied once that question has been answered yes.
pub fn apply_add(dir: &Path, system: &System, plan: &AddPlan) -> Result<Change> {
    require_in_use(dir, system)?;
    if plan.already_done {
        return Ok(Change::AlreadyDone);
    }

    let mut state = State::load(dir)?;
    match &plan.install {
        Install::Package(package) => {
            state.packages.insert(package.clone());
        }
        Install::Module { path, installs } => {
            state.modules.insert(
                path.clone(),
                ModuleChoice {
                    installs: Some(installs.clone()),
                    options: std::collections::BTreeMap::new(),
                },
            );
        }
    }
    if let Some(unfree) = &plan.unfree {
        state
            .unfree
            .entry(unfree.package.clone())
            .or_default()
            .extend(unfree.names.iter().cloned());
    }

    write(dir, system, &state)?;
    Ok(Change::Made)
}

/// Allows `names` to be built although they aren't free software, under the
/// name they were asked for.
pub fn allow(
    dir: &Path,
    system: &System,
    package: &PackageName,
    names: BTreeSet<String>,
) -> Result<Change> {
    require_in_use(dir, system)?;
    let mut state = State::load(dir)?;
    let allowed = state.unfree.entry(package.clone()).or_default();

    if names.iter().all(|name| allowed.contains(name)) {
        return Ok(Change::AlreadyDone);
    }
    allowed.extend(names);
    write(dir, system, &state)?;
    Ok(Change::Made)
}

/// Stops allowing `name`, whether it was asked for by that name or came in
/// as part of something else.
pub fn disallow(dir: &Path, system: &System, name: &str) -> Result<Change> {
    require_in_use(dir, system)?;
    let mut state = State::load(dir)?;

    let before = state.unfree.clone();
    state.unfree.retain(|package, names| {
        names.retain(|allowed| allowed != name);
        package.as_str() != name && !names.is_empty()
    });

    if state.unfree == before {
        bail!(
            "Slipway isn't allowing anything called `{name}`; `slipway check` shows what it is allowing"
        );
    }
    write(dir, system, &state)?;
    Ok(Change::Made)
}

/// The licence question for `request`, when there is one to ask.
fn licence_question(
    known: &Knowledge<'_>,
    listed: Option<&Package>,
    request: &PackageName,
    state: &State,
) -> Option<Unfree> {
    let listed = listed?;
    if !listed.unfree {
        return None;
    }

    let already: BTreeSet<String> = state.unfree.values().flatten().cloned().collect();
    let names = match known.licences {
        // Nix is the only thing that knows which names a licence check
        // will stop at, so when it can't be asked, go with the name the
        // software calls itself and let the rebuild say if that wasn't
        // enough.
        Some(licences) => licences.names_to_allow(listed, &already).ok(),
        None => None,
    }
    .unwrap_or_else(|| {
        BTreeSet::from([listed
            .pname
            .clone()
            .unwrap_or_else(|| request.as_str().to_owned())])
    });

    let wanted: BTreeSet<String> = names
        .into_iter()
        .filter(|name| !already.contains(name))
        .collect();
    (!wanted.is_empty()).then(|| Unfree {
        package: request.clone(),
        names: wanted,
        license: listed.license.clone(),
    })
}

/// What to add to "there's no package called that": the names somebody
/// probably meant, when Slipway's list of software can suggest any.
fn near_misses(catalogue: Option<&Catalogue>, request: &PackageName) -> String {
    let suggestions = catalogue
        .map(|catalogue| catalogue.did_you_mean(request))
        .unwrap_or_default();

    if suggestions.is_empty() {
        return format!(". Check the spelling, or look for it with `slipway search {request}`");
    }
    format!(
        ". Did you mean {}?",
        suggestions
            .iter()
            .map(|package| format!("`{}`", package.attr))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

// ---------------------------------------------------------------------------
// Setting one of NixOS's own settings.
// ---------------------------------------------------------------------------

/// What came of setting something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    /// The setting that was changed, in full.
    pub option: AttrPath,
    /// The module it belongs to, which has to be on for it to mean
    /// anything.
    pub module: AttrPath,
    /// What it was set to.
    pub value: config::NixValue,
    /// Whether turning it on was part of the change, which is worth saying:
    /// somebody setting an option of something that was off has turned that
    /// thing on as well.
    pub turned_on: bool,
    pub change: Change,
}

/// Sets `option` to `words`, turning on whatever it belongs to if that
/// isn't on already.
///
/// `options` is how the setting is understood: which module owns it, what
/// kind of value it takes, and whether NixOS works it out itself.
pub fn set(
    dir: &Path,
    system: &System,
    options: &crate::index::Options,
    option: &AttrPath,
    words: &[String],
) -> Result<Setting> {
    require_in_use(dir, system)?;

    let known = options.get(option).with_context(|| {
        format!(
            "nothing on this computer has a setting called `{option}`; {} lists the ones it has",
            crate::index::doc_url(option)
        )
    })?;
    if known.read_only {
        bail!(
            "`{option}` is something NixOS works out for itself, so it can't be set; {}",
            crate::index::doc_url(option)
        );
    }

    let Some((module, name)) = options.enclosing_module(option) else {
        bail!(
            "`{option}` isn't a setting of anything Slipway turns on — it belongs to the computer as a whole rather than to one piece of software. Put it in your own settings instead; Slipway leaves those alone."
        );
    };

    let mut state = State::load(dir)?;
    let turned_on = !state.modules.contains_key(&module);

    // `<module>.enable` is the module itself rather than a setting of it,
    // so setting it is turning the thing on or off.
    if name == "enable" {
        let on = match crate::index::OptionType::Bool.parse(words) {
            Ok(config::NixValue::Bool(on)) => on,
            Ok(_) | Err(_) => bail!("`{option}` is yes or no; say `true` or `false`"),
        };
        let change = if on {
            state.modules.entry(module.clone()).or_default();
            Change::Made
        } else if state.modules.remove(&module).is_some() {
            Change::Made
        } else {
            Change::AlreadyDone
        };
        if change == Change::Made {
            write(dir, system, &state)?;
        }
        return Ok(Setting {
            option: option.clone(),
            module,
            value: config::NixValue::Bool(on),
            turned_on: on && turned_on,
            change,
        });
    }

    let value = crate::index::OptionType::read(&known.type_text)
        .parse(words)
        .with_context(|| format!("`{option}` can't be set to that"))?;

    let choice = state.modules.entry(module.clone()).or_default();
    if choice.options.get(&name) == Some(&value) {
        return Ok(Setting {
            option: option.clone(),
            module,
            value,
            turned_on: false,
            change: Change::AlreadyDone,
        });
    }
    choice.options.insert(name, value.clone());
    write(dir, system, &state)?;

    Ok(Setting {
        option: option.clone(),
        module,
        value,
        turned_on,
        change: Change::Made,
    })
}

/// Puts `option` back to whatever NixOS does by default, by taking
/// Slipway's own setting of it away.
///
/// Unsetting a module's `enable` turns the module off, which is the same as
/// removing it.
pub fn unset(
    dir: &Path,
    system: &System,
    options: &crate::index::Options,
    option: &AttrPath,
) -> Result<Change> {
    require_in_use(dir, system)?;

    let mut state = State::load(dir)?;
    let (module, name) = options.enclosing_module(option).unwrap_or_else(|| {
        // Without the setting in the list, the best Slipway can do is read
        // the name the way it writes it: everything but the last part is
        // the module, the rest is the setting on it.
        let segments = option.segments();
        let (module, name) = segments.split_at(segments.len().saturating_sub(1));
        (
            module.join(".").parse().unwrap_or_else(|_| option.clone()),
            name.join("."),
        )
    });

    if name == "enable" {
        return if state.modules.remove(&module).is_some() {
            write(dir, system, &state)?;
            Ok(Change::Made)
        } else {
            bail!("Slipway hasn't turned `{module}` on, so there's nothing to turn off")
        };
    }

    let Some(choice) = state.modules.get_mut(&module) else {
        bail!(
            "Slipway isn't setting anything on `{module}`; `slipway list` shows what it looks after"
        );
    };
    if choice.options.remove(&name).is_none() {
        bail!(
            "Slipway isn't setting `{option}`, so there's nothing to put back; `slipway options {module}` shows what can be set"
        );
    }

    write(dir, system, &state)?;
    Ok(Change::Made)
}
