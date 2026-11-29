//! Finding software in the list by name or by what it does.
//!
//! What a person types is usually part of a name, so a name match beats a
//! description match by a wide margin, and an exact name beats everything.
//! After that, results are ordered by how *prominent* a package is: a name
//! the package set holds directly beats one inside a collection, a short
//! name beats a long one, and something NixOS has a setting for beats
//! something it doesn't.
//!
//! Prominence is deliberately not called popularity. nixpkgs records
//! nothing about how widely anything is used and there is nothing offline
//! to work it out from, so Slipway doesn't claim to know. A hand-written
//! list of popular packages was considered and dropped: it would go out of
//! date without anyone noticing, and we couldn't say where it came from.

use crate::{
    index::{Catalogue, Package},
    package::PackageName,
};

/// Why a package came up, so a front-end can put the best first without
/// knowing how the score was arrived at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit<'a> {
    pub package: &'a Package,
    pub score: i64,
}

/// How well a name matches. The numbers only matter against each other.
const EXACT_NAME: i64 = 1000;
const EXACT_PNAME: i64 = 900;
const SAME_BUT_FOR_CASE: i64 = 850;
const NAME_STARTS: i64 = 600;
const PNAME_STARTS: i64 = 550;
const WORD_OF_NAME: i64 = 400;
const WORD_OF_DESCRIPTION: i64 = 200;
const SOMEWHERE_IN_DESCRIPTION: i64 = 100;

/// How prominent it is, which only ever breaks a tie between matches of
/// the same kind.
const HELD_DIRECTLY: i64 = 120;
const PER_EXTRA_PART: i64 = 10;
const HAS_A_SETTING: i64 = 40;
const LONGER_THAN_ASKED_FOR: i64 = 40;
const BROKEN: i64 = 150;
const NOT_FREE_SOFTWARE: i64 = 20;

/// How many matches to walk when looking for a near miss. All of them: a
/// scan of twenty-four thousand names takes a few milliseconds, which is
/// what `slipway add` can afford to spend before refusing a typo.
const SUGGESTIONS: usize = 3;

impl Catalogue {
    /// The best `limit` matches for `query`, best first.
    #[must_use]
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit<'_>> {
        let mut hits = self.matches(query);
        hits.truncate(limit);
        hits
    }

    /// Every match for `query`, best first. Ties are broken by name, so the
    /// same question always comes back in the same order.
    #[must_use]
    pub fn matches(&self, query: &str) -> Vec<Hit<'_>> {
        let query = query.trim().to_lowercase();
        let mut hits: Vec<Hit<'_>> = self
            .packages()
            .iter()
            .filter_map(|package| scored(package, &query).map(|score| Hit { package, score }))
            .collect();

        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.package.attr.cmp(&b.package.attr))
        });
        hits
    }

    /// Names close enough to `wanted` to be what somebody meant, for when
    /// the list has nothing under it.
    #[must_use]
    pub fn did_you_mean(&self, wanted: &PackageName) -> Vec<&Package> {
        let wanted = wanted.as_str().to_lowercase();
        let allowed = if wanted.len() > 8 { 3 } else { 2 };

        let mut near: Vec<(usize, &Package)> = self
            .packages()
            .iter()
            .filter_map(|package| {
                let name = package.attr.as_str().to_lowercase();
                let by_name = edit_distance(&wanted, &name, allowed);
                let by_pname = package
                    .pname
                    .as_deref()
                    .and_then(|pname| edit_distance(&wanted, &pname.to_lowercase(), allowed));
                let holds_it =
                    (name.contains(&wanted) || wanted.contains(&name)).then_some(allowed);

                [by_name, by_pname, holds_it]
                    .into_iter()
                    .flatten()
                    .min()
                    .map(|distance| (distance, package))
            })
            .collect();

        // Closest first, and among equals the one a search would have put
        // first, so the suggestions agree with what `slipway search` says.
        near.sort_by(|(a_distance, a), (b_distance, b)| {
            a_distance
                .cmp(b_distance)
                .then_with(|| prominence(b).cmp(&prominence(a)))
                .then_with(|| a.attr.cmp(&b.attr))
        });
        near.into_iter()
            .map(|(_, package)| package)
            .take(SUGGESTIONS)
            .collect()
    }
}

/// What `package` scores for `query`, or `None` when it doesn't match at
/// all. `query` is already lower case and trimmed.
fn scored(package: &Package, query: &str) -> Option<i64> {
    if query.is_empty() {
        return None;
    }

    let attr = package.attr.as_str();
    let lower = attr.to_lowercase();
    let pname = package.pname.as_deref().map(str::to_lowercase);
    let description = package.description.as_deref().map(str::to_lowercase);

    let how_well = if attr == query {
        EXACT_NAME
    } else if pname.as_deref() == Some(query) {
        EXACT_PNAME
    } else if lower == query {
        SAME_BUT_FOR_CASE
    } else if lower.starts_with(query) {
        NAME_STARTS
    } else if pname
        .as_deref()
        .is_some_and(|pname| pname.starts_with(query))
    {
        PNAME_STARTS
    } else if words_of_name(&lower).any(|word| word.starts_with(query)) {
        WORD_OF_NAME
    } else if lower.contains(query) {
        WORD_OF_NAME - PER_EXTRA_PART
    } else if description
        .as_deref()
        .is_some_and(|text| words(text).any(|word| word.starts_with(query)))
    {
        WORD_OF_DESCRIPTION
    } else if description
        .as_deref()
        .is_some_and(|text| text.contains(query))
    {
        SOMEWHERE_IN_DESCRIPTION
    } else {
        return None;
    };

    let overshoot = i64::try_from(attr.len().saturating_sub(query.len())).unwrap_or(i64::MAX);
    Some(how_well + prominence(package) - overshoot.min(LONGER_THAN_ASKED_FOR))
}

/// How prominent a package is, whatever was searched for.
fn prominence(package: &Package) -> i64 {
    let parts = i64::try_from(package.attr.as_str().matches('.').count()).unwrap_or(i64::MAX);
    let mut score = if parts == 0 { HELD_DIRECTLY } else { 0 };
    score -= parts * PER_EXTRA_PART;
    if !package.modules.is_empty() {
        score += HAS_A_SETTING;
    }
    if package.broken {
        score -= BROKEN;
    }
    if package.unfree {
        score -= NOT_FREE_SOFTWARE;
    }
    score
}

/// The words of a package name: `firefox-esr` is `firefox` and `esr`, and
/// `python3Packages.requests` is `python3`, `packages` and `requests`.
fn words_of_name(name: &str) -> impl Iterator<Item = String> {
    name.split(['-', '_', '.', '+'])
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .into_iter()
}

/// The words of a description.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

/// How many single-character changes turn `from` into `to`, or `None` when
/// that is more than `most`.
///
/// Two rows rather than a whole table, and given up on as soon as every
/// change left would be too many — which is most of the twenty-four
/// thousand names, since they share no beginning with what was typed.
#[must_use]
pub fn edit_distance(from: &str, to: &str, most: usize) -> Option<usize> {
    let from: Vec<char> = from.chars().collect();
    let to: Vec<char> = to.chars().collect();
    if from.len().abs_diff(to.len()) > most {
        return None;
    }

    let mut previous: Vec<usize> = (0..=to.len()).collect();
    let mut current = vec![0; to.len() + 1];

    for (row, letter) in from.iter().enumerate() {
        current[0] = row + 1;
        for (column, other) in to.iter().enumerate() {
            let cost = usize::from(letter != other);
            current[column + 1] = (previous[column] + cost)
                .min(previous[column + 1] + 1)
                .min(current[column] + 1);
        }
        if current.iter().min().copied().unwrap_or(usize::MAX) > most {
            return None;
        }
        std::mem::swap(&mut previous, &mut current);
    }

    let distance = previous[to.len()];
    (distance <= most).then_some(distance)
}
