use std::{
    io::{self, BufRead as _, Write as _},
    path::PathBuf,
    process::ExitCode,
};

use clap::{Parser, Subcommand};
use log::info;
use slipway_core::{
    NixVersions,
    index::{About, OptionType, Progress, WhenMissing},
    managed::{Change, Install, Outcome, Prefer},
    nix::{eval::Failure, explain::Explained},
    package::PackageName,
    system::{ChannelSource, ConfigKind, System},
};

/// Set up and manage the software installed on a NixOS computer.
#[derive(Parser)]
#[command(author, version, about)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug, Clone)]
enum Commands {
    /// Show which NixOS this computer runs, where its system setup lives, and which
    /// versions of Nix (the package manager behind NixOS) slipway can find
    Detect {
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Connect your system setup to slipway, so the software you add with slipway
    /// gets installed. Shows what it adds and asks before changing anything
    Connect {
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// Make the change without asking first
        #[arg(short, long)]
        yes: bool,
    },
    /// Add a package (a piece of software) to your system setup
    Add {
        /// Name of the package, for example `firefox` or `python3Packages.requests`
        package: PackageName,
        /// Add the software on its own, without the setting NixOS has for it
        #[arg(long, conflicts_with = "module")]
        package_only: bool,
        /// Turn on this setting of NixOS's instead of the one slipway would pick
        #[arg(long, value_name = "SETTING", conflicts_with = "package_only")]
        module: Option<String>,
        /// Answer yes to anything slipway would otherwise ask
        #[arg(short, long)]
        yes: bool,
        /// Don't go through the software first if slipway hasn't yet
        #[arg(long)]
        no_build: bool,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Remove something slipway added from your system setup
    Remove {
        /// What `slipway list` calls it, for example `firefox`
        package: PackageName,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Show the settings NixOS has for something, and what each one is for
    Options {
        /// What to show the settings of, for example `services.openssh`
        #[arg(value_name = "SETTING")]
        module: String,
        /// Show the description of each one in full, not just its first line
        #[arg(short, long)]
        long: bool,
        /// Include the settings of anything inside it
        #[arg(short, long)]
        all: bool,
        /// Say there's no list rather than going through the software first
        #[arg(long)]
        no_build: bool,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Change one of those settings
    Set {
        /// The setting, for example `services.openssh.ports`
        #[arg(value_name = "SETTING")]
        option: String,
        /// What to set it to. Several values make a list
        #[arg(required = true, value_name = "VALUE")]
        values: Vec<String>,
        /// Say there's no list rather than going through the software first
        #[arg(long)]
        no_build: bool,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Put one of those settings back to what NixOS does by default
    Unset {
        /// The setting, for example `services.openssh.ports`
        #[arg(value_name = "SETTING")]
        option: String,
        /// Say there's no list rather than going through the software first
        #[arg(long)]
        no_build: bool,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Allow a piece of software that isn't free software to be installed
    Allow {
        /// Name of the package, for example `vscode`
        package: PackageName,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Stop allowing one
    Disallow {
        /// The name slipway is allowing
        package: PackageName,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Find software by name, or by what it does, among everything this computer
    /// can install
    Search {
        /// What to look for, such as `firefox` or `photo editor`
        #[arg(required = true, value_name = "WORDS")]
        query: Vec<String>,
        /// How many matches to show
        #[arg(
            long,
            value_name = "COUNT",
            default_value_t = 20,
            value_parser = clap::value_parser!(u32).range(1..)
        )]
        limit: u32,
        /// Show every match, however many there are
        #[arg(short, long)]
        all: bool,
        /// Say everything slipway knows about each match, not one line each
        #[arg(short, long)]
        long: bool,
        /// Say there's no list rather than going through the software first
        #[arg(long)]
        no_build: bool,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Show what slipway has found out about the software this computer can
    /// install, and go through it again if you ask
    Index {
        /// Go through the software again from scratch
        #[arg(long)]
        rebuild: bool,
        /// Print only the folder the list is kept in
        #[arg(long = "where")]
        where_it_is: bool,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// List what slipway looks after, one per line
    List {
        /// Also say what each one came to
        #[arg(short, long)]
        long: bool,
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
    },
    /// Check your system setup for problems without changing anything
    Check {
        /// Where your system setup is, if it isn't in /etc/nixos
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// Also show everything Nix said about any problem, word for word
        #[arg(long)]
        details: bool,
    },
    /// Set up slipway's own settings folder
    Configure {
        /// Create the settings folder (~/.config/slipway) and show what slipway can find
        #[arg(short, long, required = true)]
        init: bool,
    },
}

fn main() -> ExitCode {
    env_logger::init();
    info!("Welcome To Slipway!");

    let cli = Cli::parse();

    match run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Commands) -> anyhow::Result<()> {
    match command {
        Commands::Detect { config } => {
            print_system(&slipway_core::detect_system(config)?);
            print_nix_versions(&slipway_core::detect());
        }
        Commands::Connect { config, yes } => connect(config, yes)?,
        Commands::Add {
            package,
            package_only,
            module,
            yes,
            no_build,
            config,
        } => add(config, &package, package_only, module, yes, no_build)?,
        Commands::Remove { package, config } => remove(config, &package)?,
        Commands::Options {
            module,
            long,
            all,
            no_build,
            config,
        } => options(config, &module, long, all, no_build)?,
        Commands::Set {
            option,
            values,
            no_build,
            config,
        } => set(config, &option, &values, no_build)?,
        Commands::Unset {
            option,
            no_build,
            config,
        } => unset(config, &option, no_build)?,
        Commands::Allow { package, config } => allow(config, &package)?,
        Commands::Disallow { package, config } => disallow(config, &package)?,
        Commands::Search {
            query,
            limit,
            all,
            long,
            no_build,
            config,
        } => search(config, &query.join(" "), limit, all, long, no_build)?,
        Commands::Index {
            rebuild,
            where_it_is,
            config,
        } => index(config, rebuild, where_it_is)?,
        Commands::List { long, config } => list(config, long)?,
        Commands::Check { config, details } => check(config, details)?,
        Commands::Configure { init: _ } => {
            let config_directory = slipway_core::init_config_dir()?;
            println!("Settings folder:      {}", config_directory.display());
            print_nix_versions(&slipway_core::detect());
        }
    }

    Ok(())
}

fn add(
    config: Option<PathBuf>,
    package: &PackageName,
    package_only: bool,
    module: Option<String>,
    yes: bool,
    no_build: bool,
) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;

    let prefer = match (package_only, module) {
        (true, _) => Prefer::BarePackage,
        (false, Some(module)) => Prefer::Module(module.parse()?),
        (false, None) => Prefer::Auto,
    };

    let mut plan = slipway_core::plan_add(
        &system,
        package,
        &prefer,
        when_missing(no_build),
        &mut print_progress,
    )?;

    if plan.already_done {
        println!("{package} is already one of your packages.");
        return Ok(());
    }

    // Everything else Slipway could say about this comes from its list of
    // software, so when the list has nothing on this name, say so once
    // rather than quietly offering less.
    if !plan.listed {
        println!(
            "Slipway's list of software doesn't have `{package}` in it, so it can't say whether NixOS has a setting of its own for it, or whether it's free software. `slipway index` goes through the software this computer can install."
        );
    }

    // Which of NixOS's settings sets up which software is worked out from
    // the names, and a name is a guess: `programs.fuse` installs nothing
    // called fuse. So the guess is shown rather than quietly acted on, and
    // saying no still installs the software — just as the package.
    if let (Some(why), Prefer::Auto) = (&plan.why, &prefer) {
        println!("{why}");
        println!();
        if !yes && !confirm_or("Turn it on? (`n` adds the software on its own)", true)? {
            plan = slipway_core::plan_add(
                &system,
                package,
                &Prefer::BarePackage,
                WhenMissing::Refuse,
                &mut print_progress,
            )?;
        }
    }

    if let Some(unfree) = &plan.unfree {
        println!("{}", unfree.what_it_means());
        println!();
        if !yes && !confirm("Allow it?")? {
            println!("Nothing was changed.");
            return Ok(());
        }
    }

    match slipway_core::apply_add(&system, &plan)? {
        Change::AlreadyDone => println!("{package} is already one of your packages."),
        Change::Made => {
            match &plan.install {
                Install::Module { path, .. } => {
                    println!("Added {package}, by turning on `{path}`.");
                }
                Install::Package(_) => println!("Added {package}."),
            }
            println!("Run `sudo nixos-rebuild switch` to install it.");
        }
    }
    Ok(())
}

fn remove(config: Option<PathBuf>, package: &PackageName) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;

    slipway_core::remove(&system, package.as_str())?;
    println!("Removed {package}.");
    println!("Run `sudo nixos-rebuild switch` to take it off this computer.");
    Ok(())
}

fn options(
    config: Option<PathBuf>,
    module: &str,
    long: bool,
    all: bool,
    no_build: bool,
) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;
    let module = module.parse()?;
    let settings = slipway_core::settings_of(
        &system,
        &module,
        all,
        when_missing(no_build),
        &mut print_progress,
    )?;

    let widest = settings
        .iter()
        .map(|option| option.path.to_string().len())
        .max()
        .unwrap_or(0);

    for option in &settings {
        let takes = OptionType::read(&option.type_text).plain_language();
        if long {
            println!("{}", option.path);
            print_indented(&format!("Takes:   {takes}"));
            if let Some(default) = &option.default_text {
                print_indented(&format!("Unless set: {default}"));
            }
            if let Some(description) = &option.description {
                print_indented(description);
            }
            print_indented(&option.doc_url());
            println!();
        } else {
            println!(
                "{:widest$}  {takes}{}",
                option.path,
                option
                    .summary()
                    .map(|summary| format!("  {summary}"))
                    .unwrap_or_default()
            );
        }
    }

    eprintln!(
        "{} setting{} of `{module}`. Change one with `slipway set <setting> <value>`.",
        thousands(settings.len()),
        if settings.len() == 1 { "" } else { "s" }
    );
    if !all {
        eprintln!("`--all` also shows the settings of anything inside it.");
    }
    Ok(())
}

fn set(
    config: Option<PathBuf>,
    option: &str,
    values: &[String],
    no_build: bool,
) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;
    let setting = slipway_core::set_option(
        &system,
        &option.parse()?,
        values,
        when_missing(no_build),
        &mut print_progress,
    )?;

    if setting.change == Change::AlreadyDone {
        println!("{} is already set to that.", setting.option);
        return Ok(());
    }

    println!("Set {} to {}.", setting.option, values.join(" "));
    if setting.turned_on {
        println!(
            "That also turned `{}` on, since the setting belongs to it.",
            setting.module
        );
    }
    println!("Run `sudo nixos-rebuild switch` to use it.");
    Ok(())
}

fn unset(config: Option<PathBuf>, option: &str, no_build: bool) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;
    slipway_core::unset_option(
        &system,
        &option.parse()?,
        when_missing(no_build),
        &mut print_progress,
    )?;

    println!("{option} is back to what NixOS does by default.");
    println!("Run `sudo nixos-rebuild switch` to use it.");
    Ok(())
}

fn allow(config: Option<PathBuf>, package: &PackageName) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;

    match slipway_core::allow(&system, package)? {
        Change::AlreadyDone => println!("{package} is already allowed."),
        Change::Made => {
            println!("Allowed {package}, and nothing else.");
            println!("Run `sudo nixos-rebuild switch` to install it.");
        }
    }
    Ok(())
}

fn disallow(config: Option<PathBuf>, package: &PackageName) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;

    slipway_core::disallow(&system, package.as_str())?;
    println!("No longer allowing {package}.");
    println!("Run `sudo nixos-rebuild switch` to take it off this computer.");
    Ok(())
}

fn list(config: Option<PathBuf>, long: bool) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;
    let looked_after = slipway_core::list(&system)?;

    // Standard output stays a plain list of names, so it can be piped and
    // every line is something `slipway remove` takes; there being none to
    // list is something to say, not a name.
    if looked_after.is_empty() {
        eprintln!(
            "slipway isn't looking after anything yet. Add something with `slipway add <package>`, or find it with `slipway search <words>`."
        );
    }

    let widest = looked_after
        .iter()
        .map(|one| one.asked_for().len())
        .max()
        .unwrap_or(0);
    for one in looked_after {
        if long {
            println!("{:widest$}  {}", one.asked_for(), one.became());
        } else {
            println!("{one}");
        }
    }
    Ok(())
}

fn search(
    config: Option<PathBuf>,
    query: &str,
    limit: u32,
    all: bool,
    long: bool,
    no_build: bool,
) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;
    let catalogue = slipway_core::catalogue(&system, when_missing(no_build), &mut print_progress)?;
    say_if_unsure(catalogue.about());

    // Found once and cut down afterwards, so that saying how many there
    // were costs nothing.
    let matched = catalogue.matches(query);
    let found = if all {
        matched.as_slice()
    } else {
        &matched[..matched.len().min(limit as usize)]
    };
    if found.is_empty() {
        anyhow::bail!(
            "nothing this computer can install matches `{query}`. Try fewer words, or a word from what the software does rather than its name."
        );
    }

    let widest = |of: fn(&slipway_core::index::Package) -> usize| {
        found.iter().map(|hit| of(hit.package)).max().unwrap_or(0)
    };
    let name_column = widest(|package| package.attr.as_str().len());
    let version_column = widest(|package| package.version.as_deref().unwrap_or("").len());

    // The name comes first on every line and nothing before it, so a line
    // can be read by eye or cut out by a script and handed to `slipway
    // add`.
    if long {
        for hit in found {
            print_package(hit.package);
        }
        print_how_many(found.len(), matched.len());
        return Ok(());
    }

    for hit in found {
        let package = hit.package;
        let mut rest = Vec::new();
        if let Some(summary) = package.summary() {
            rest.push(summary.to_owned());
        }
        if let Some(module) = package.module() {
            rest.push(format!("[NixOS sets this up itself: {module}]"));
        }
        if package.unfree {
            rest.push("[not free software]".to_owned());
        }
        if package.broken {
            rest.push("[known not to build]".to_owned());
        }
        println!(
            "{:name$}  {:version$}  {}",
            package.attr.as_str(),
            package.version.as_deref().unwrap_or(""),
            rest.join("  "),
            name = name_column,
            version = version_column
        );
    }

    print_how_many(found.len(), matched.len());
    Ok(())
}

/// Everything the list holds about one piece of software, for somebody
/// deciding whether it's the one they want.
fn print_package(package: &slipway_core::index::Package) {
    println!("{}", package.attr);
    if let Some(version) = &package.version {
        print_indented(&format!("Version: {version}"));
    }
    if let Some(description) = &package.description {
        print_indented(description);
    }
    if let Some(command) = &package.main_program {
        print_indented(&format!("Run it with: {command}"));
    }
    if let Some(module) = package.module() {
        print_indented(&format!(
            "NixOS sets this up itself: {module} (`slipway add {}` turns it on)",
            package.attr
        ));
    }
    if package.unfree {
        print_indented(&format!(
            "Not free software{}; `slipway add` asks before allowing it",
            package
                .license
                .as_deref()
                .map(|license| format!(" ({license})"))
                .unwrap_or_default()
        ));
    }
    if package.broken {
        print_indented("Known not to build at the moment");
    }
    if let Some(homepage) = &package.homepage {
        print_indented(homepage);
    }
    print_indented(&package.doc_url());
    println!();
}

fn print_how_many(shown: usize, matched: usize) {
    if matched > shown {
        eprintln!(
            "Showing {} of {} matches; `--all` shows the rest.",
            thousands(shown),
            thousands(matched)
        );
    }
    eprintln!("Add one with `slipway add <name>`.");
}

fn index(config: Option<PathBuf>, rebuild: bool, where_it_is: bool) -> anyhow::Result<()> {
    // Where the list is kept doesn't depend on the computer's setup, so
    // this answers even where Slipway can't find a setup to read.
    if where_it_is {
        println!("{}", slipway_core::cache_dir()?.display());
        return Ok(());
    }

    let system = slipway_core::detect_system(config)?;

    let about = if rebuild {
        Some(slipway_core::rebuild_index(&system, &mut print_progress)?)
    } else {
        slipway_core::index_status(&system)?
    };

    let Some(about) = about else {
        println!("Slipway hasn't gone through the software on this computer yet.");
        println!("Run `slipway index --rebuild` to do that, or just search and it will.");
        return Ok(());
    };

    println!("Software:             {}", thousands(about.packages));
    println!("Settings:             {}", thousands(about.options));
    println!("Channel:              {}", about.channel);
    if let Some(revision) = &about.revision {
        println!("Revision:             {revision}");
    }
    println!("Read from:            {}", about.nixpkgs.display());
    println!(
        "Kept in:              {}",
        slipway_core::cache_dir()?.display()
    );
    println!("Gone through:         {}", how_long_ago(&about));
    if about.skipped > 0 {
        println!(
            "Left out:             {} settings named in a way slipway can't write",
            thousands(about.skipped)
        );
    }
    say_if_unsure(&about);
    Ok(())
}

/// Whether to go through the software when there's no list yet, or to say
/// so and stop. A script would rather fail than wait half a minute.
fn when_missing(no_build: bool) -> WhenMissing {
    if no_build {
        WhenMissing::Refuse
    } else {
        WhenMissing::Build
    }
}

/// Going through the software takes long enough that saying nothing would
/// look like a hang. It goes to standard error, so the answer on standard
/// output stays a plain answer.
fn print_progress(progress: Progress) {
    match progress {
        Progress::Starting { steps } => {
            eprintln!(
                "Going through the software this computer can install, in {steps} parts. This takes about half a minute, and slipway keeps the answer until your channel changes."
            );
        }
        Progress::Step { done, of, what } => eprintln!("  {what}: {done} of {of}"),
        Progress::Done { packages, options } => eprintln!(
            "Found {} pieces of software and {} settings.",
            thousands(packages),
            thousands(options)
        ),
    }
}

/// A list Slipway can't be certain is current says so, every time it's
/// read: a quiet wrong answer is worse than a slow right one.
fn say_if_unsure(about: &About) {
    if about.might_be_stale() {
        eprintln!(
            "This computer's software doesn't come from a folder slipway can check for changes, so this list may be out of date. `slipway index --rebuild` goes through it again."
        );
    }
}

/// When the list was gone through, in the words someone would use.
fn how_long_ago(about: &About) -> String {
    let Ok(ago) = about.built.elapsed() else {
        return "just now".to_owned();
    };
    let seconds = ago.as_secs();
    let (count, unit) = match seconds {
        0..60 => return "just now".to_owned(),
        60..3600 => (seconds / 60, "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// A count with a comma every three digits, because `24,284` reads and
/// `24284` has to be counted.
fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn check(config: Option<PathBuf>, details: bool) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;
    let report = slipway_core::check(&system);
    let mut nix_had_more_to_say = false;

    println!("Checking {}:", system.config.entry.display());
    for check in report.checks() {
        match &check.outcome {
            Outcome::Passed => match &check.note {
                Some(note) => println!("  ok       {} ({note})", check.what),
                None => println!("  ok       {}", check.what),
            },
            Outcome::Failed(problem) => {
                println!("  PROBLEM  {}", check.what);
                // A problem Nix reported comes with what it affects and
                // something to try; Slipway's own say so in one sentence.
                match problem.downcast_ref::<Failure>() {
                    Some(failure) => {
                        print_explained(&failure.explain());
                        if details {
                            print_quoting("Nix said", &failure.output);
                        } else if !failure.output.is_empty() {
                            nix_had_more_to_say = true;
                        }
                    }
                    None => print_indented(&format!("{problem:#}")),
                }
            }
            Outcome::NotChecked => println!("  skipped  {}", check.what),
        }
    }
    println!();

    if report.passed() {
        println!("Everything checks out.");
        return Ok(());
    }

    if nix_had_more_to_say {
        println!("Run `slipway check --details` to see everything Nix said.");
        println!();
    }

    let problems = report
        .checks()
        .iter()
        .filter(|check| matches!(check.outcome, Outcome::Failed(_)))
        .count();
    anyhow::bail!(
        "slipway found {problems} {} with your setup, as above",
        if problems == 1 { "problem" } else { "problems" }
    )
}

/// Prints what went wrong, what it affects and what to try, each under the
/// check it came from.
fn print_explained(explained: &Explained) {
    print_indented(&explained.problem);
    if let Some(affects) = &explained.affects {
        print_indented(&format!("Affects: {affects}"));
    }
    print_indented(&format!("Try:     {}", explained.next_step));
}

fn print_indented(text: &str) {
    for line in text.lines() {
        println!("           {line}");
    }
}

/// Prints something said elsewhere, marked off so it's clear whose words
/// they are.
fn print_quoting(whose: &str, said: &str) {
    print_indented(&format!("{whose}:"));
    for line in said.lines() {
        println!("             | {line}");
    }
}

fn connect(config: Option<PathBuf>, yes: bool) -> anyhow::Result<()> {
    let system = slipway_core::detect_system(config)?;
    let wiring = slipway_core::plan_connection(&system)?;

    match &wiring {
        None => println!(
            "{} already uses slipway, so it doesn't need changing.",
            system.config.entry.display()
        ),
        Some(wiring) => {
            println!("Slipway will add this to {}:\n", wiring.path.display());
            print!("{}", wiring.diff());
            println!();
            if !yes && !confirm("Make this change?")? {
                println!("Nothing was changed.");
                return Ok(());
            }
        }
    }

    slipway_core::connect(&system, wiring.as_ref())?;
    if wiring.is_some() {
        println!(
            "Connected. Slipway's settings live in {}.",
            slipway_core::config::managed_dir(&system.config.dir).display()
        );
    }

    // Nix only sees the files git tracks in a configuration kept in git.
    if system.config.dir.join(".git").exists() {
        println!(
            "Your system setup is kept in git, so run `git -C {} add slipway` before rebuilding.",
            system.config.dir.display()
        );
    }
    Ok(())
}

/// Asks a yes/no question, taking anything but yes (including no answer at
/// all) as no.
fn confirm(question: &str) -> anyhow::Result<bool> {
    confirm_or(question, false)
}

/// The same, where simply pressing enter should mean yes: a question whose
/// answer is nearly always yes, and where no is a different way of doing
/// the same thing rather than a refusal.
fn confirm_or(question: &str, default: bool) -> anyhow::Result<bool> {
    print!("{question} {} ", if default { "[Y/n]" } else { "[y/N]" });
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;

    Ok(match answer.trim().to_lowercase().as_str() {
        "" => default,
        "y" | "yes" => true,
        _ => false,
    })
}

fn print_system(system: &System) {
    let nixos = &system.nixos;
    match &nixos.build {
        Some(build) => println!(
            "NixOS:                {} (build {build})",
            nixos.pretty_name
        ),
        None => println!("NixOS:                {}", nixos.pretty_name),
    }

    let stability = if system.channel.is_unstable() {
        "unstable"
    } else {
        "stable"
    };
    let source = match system.channel_source {
        ChannelSource::FlakeLock => "from flake.lock",
        ChannelSource::BuildVersion => "from the NixOS version",
    };
    println!(
        "Channel:              {} ({stability}, {source})",
        system.channel
    );

    let kind = match system.config.kind {
        ConfigKind::Flake => "flake",
        ConfigKind::ConfigurationNix => "configuration.nix, no flake",
    };
    println!(
        "System config:        {} ({kind})",
        system.config.entry.display()
    );

    let on_off = |enabled| if enabled { "enabled" } else { "not enabled" };
    match &system.features {
        Ok(features) => {
            println!("nix-command:          {}", on_off(features.nix_command));
            println!("flakes:               {}", on_off(features.flakes));
        }
        Err(err) => println!("Nix features:         unavailable ({err:#})"),
    }
}

fn print_nix_versions(versions: &NixVersions) {
    match &versions.on_path {
        Ok(version) => println!("Nix (on PATH):        {version}"),
        Err(err) => println!("Nix (on PATH):        unavailable ({err:#})"),
    }

    match &versions.store {
        Ok(version) => println!("Nix (store):          {version}"),
        Err(err) => println!("Nix (store):          unavailable ({err:#})"),
    }
}
