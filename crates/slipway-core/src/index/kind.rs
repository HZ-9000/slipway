//! What kind of value one of NixOS's settings takes, read out of the words
//! nixpkgs uses to describe it.
//!
//! nixpkgs describes a setting's type in prose: `boolean`, `string`,
//! `null or absolute path`, `16 bit unsigned integer; between 0 and 65535
//! (both inclusive)`, `attribute set of (submodule)`. There are over a
//! thousand different ones, and the long tail is made of types that hold
//! whole groups of settings rather than one value.
//!
//! Slipway reads the ones it can write a value for and refuses the rest in
//! plain language. Refusing is the honest answer: a setting that takes a
//! group of settings, or a piece of software, or something NixOS declines
//! to describe at all, is not something to guess at — and a wrong guess
//! ends up in the user's system configuration.

use std::fmt;

use crate::config::NixValue;

/// The kind of value a setting takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionType {
    /// Yes or no.
    Bool,
    /// Any text.
    Str,
    /// A whole number, within bounds where nixpkgs gives them.
    Int { min: Option<i64>, max: Option<i64> },
    /// One of a fixed few words.
    Enum { allowed: Vec<String> },
    /// Any number of something.
    List(Box<OptionType>),
    /// That, or nothing at all.
    Nullable(Box<OptionType>),
    /// Something Slipway won't write a value for, and why.
    Unsupported {
        as_written: String,
        why: &'static str,
    },
}

/// Why Slipway won't write a value of some kind. Each of these is a reason
/// a person can act on, which is the point of refusing rather than trying.
const A_GROUP: &str = "holds a whole group of settings rather than one value";
const SOFTWARE: &str = "takes a piece of software rather than a value";
const A_DECIMAL: &str = "takes a decimal number, which Slipway can't write yet";
const UNSAID: &str = "doesn't say what kind of value it takes";
const SEVERAL_KINDS: &str =
    "takes more than one kind of value, and Slipway can't tell which you meant";
const UNKNOWN: &str = "takes a kind of value Slipway can't write";

impl OptionType {
    /// Reads nixpkgs' own description of a type.
    #[must_use]
    pub fn read(as_written: &str) -> Self {
        let text = as_written.trim();

        if let Some(rest) = text.strip_prefix("null or ") {
            return Self::Nullable(Box::new(Self::read(unbracketed(rest))));
        }
        if let Some(rest) = text.strip_prefix("list of ") {
            let of = Self::read(unbracketed(rest));
            return if of.can_be_written() {
                Self::List(Box::new(of))
            } else {
                Self::unsupported(as_written, of.why().unwrap_or(UNKNOWN))
            };
        }
        if let Some(rest) = text.strip_prefix("one of ") {
            let allowed = quoted_words(rest);
            if !allowed.is_empty() {
                return Self::Enum { allowed };
            }
        }

        if text == "boolean" {
            return Self::Bool;
        }

        // The kinds Slipway won't write are ruled out before the ones it
        // will, because their descriptions mention the ones it will:
        // `attribute set of (string or signed integer or boolean)` is a
        // group of settings, not a whole number, however much of the
        // sentence says integer.
        if let Some(why) = why_not(text) {
            return Self::unsupported(as_written, why);
        }
        if is_text(text) {
            return Self::Str;
        }
        if let Some(number) = whole_number(text) {
            return number;
        }

        Self::unsupported(as_written, UNKNOWN)
    }

    fn unsupported(as_written: &str, why: &'static str) -> Self {
        Self::Unsupported {
            as_written: as_written.trim().to_owned(),
            why,
        }
    }

    /// Whether Slipway can write a value of this kind at all.
    #[must_use]
    pub fn can_be_written(&self) -> bool {
        !matches!(self, Self::Unsupported { .. })
    }

    /// Why it can't, when it can't.
    #[must_use]
    pub fn why(&self) -> Option<&'static str> {
        match self {
            Self::Unsupported { why, .. } => Some(why),
            Self::List(of) | Self::Nullable(of) => of.why(),
            _ => None,
        }
    }

    /// The value `words` come to, or why they don't.
    ///
    /// Every value is given as separate words rather than one string with
    /// commas in it, because commas turn up in file names and in text.
    pub fn parse(&self, words: &[String]) -> Result<NixValue, BadValue> {
        match self {
            Self::Unsupported { as_written, why } => Err(BadValue {
                reason: format!("this setting {why} (NixOS calls it `{as_written}`)"),
            }),
            Self::List(of) => words
                .iter()
                .map(|word| of.parse(std::slice::from_ref(word)))
                .collect::<Result<Vec<_>, _>>()
                .map(NixValue::List),
            // `null or (list of string)`: nothing at all, or as many words
            // as the list wants.
            Self::Nullable(of) => {
                if words.len() == 1 && words[0] == "null" {
                    Ok(NixValue::Null)
                } else {
                    of.parse(words)
                }
            }
            _ => {
                let [word] = words else {
                    return Err(BadValue {
                        reason: format!(
                            "this setting takes {}, so give it one value rather than {}",
                            self.plain_language(),
                            words.len()
                        ),
                    });
                };
                self.parse_one(word)
            }
        }
    }

    fn parse_one(&self, word: &str) -> Result<NixValue, BadValue> {
        let wanted = || BadValue {
            reason: format!(
                "`{word}` isn't {}, which is what this setting takes",
                self.plain_language()
            ),
        };

        match self {
            Self::Bool => match word.to_lowercase().as_str() {
                "true" | "yes" | "on" | "1" => Ok(NixValue::Bool(true)),
                "false" | "no" | "off" | "0" => Ok(NixValue::Bool(false)),
                _ => Err(wanted()),
            },
            Self::Str => Ok(NixValue::String(word.to_owned())),
            Self::Int { min, max } => {
                let number: i64 = word.parse().map_err(|_| wanted())?;
                if min.is_some_and(|min| number < min) || max.is_some_and(|max| number > max) {
                    return Err(wanted());
                }
                Ok(NixValue::Int(number))
            }
            Self::Enum { allowed } => {
                if allowed.iter().any(|one| one == word) {
                    Ok(NixValue::String(word.to_owned()))
                } else {
                    Err(wanted())
                }
            }
            Self::Nullable(of) => {
                if word == "null" {
                    Ok(NixValue::Null)
                } else {
                    of.parse_one(word)
                }
            }
            // Handled by `parse`, which never passes these on.
            Self::List(_) | Self::Unsupported { .. } => Err(wanted()),
        }
    }

    /// What it takes, in words a person who doesn't know Nix can act on.
    #[must_use]
    pub fn plain_language(&self) -> String {
        match self {
            Self::Bool => "yes or no".to_owned(),
            Self::Str => "any text".to_owned(),
            Self::Int {
                min: None,
                max: None,
            } => "a whole number".to_owned(),
            Self::Int {
                min: Some(min),
                max: None,
            } => format!("a whole number, {min} or more"),
            Self::Int {
                min: None,
                max: Some(max),
            } => format!("a whole number, up to {max}"),
            Self::Int {
                min: Some(min),
                max: Some(max),
            } => format!("a whole number from {min} to {max}"),
            Self::Enum { allowed } => format!("one of: {}", allowed.join(", ")),
            Self::List(of) => format!("any number of {}", of.plain_language()),
            Self::Nullable(of) => format!("{}, or nothing", of.plain_language()),
            Self::Unsupported { why, .. } => (*why).to_owned(),
        }
    }
}

/// Why a kind of value is one Slipway won't write, from the words nixpkgs
/// used to describe it — or `None` when nothing says it can't be.
fn why_not(text: &str) -> Option<&'static str> {
    if text.contains("submodule") || text.contains("attribute set") || text.contains("attrs") {
        Some(A_GROUP)
    } else if text.contains("package") {
        Some(SOFTWARE)
    } else if text.contains("floating point") {
        Some(A_DECIMAL)
    } else if text.contains("unspecified") || text == "anything" || text.contains("raw value") {
        Some(UNSAID)
    } else if text.contains(" or ") && !is_text(text) {
        // `string or list of string` is two kinds; `path, not containing
        // "or"` is one, which is why the text kinds get a say first.
        Some(SEVERAL_KINDS)
    } else {
        None
    }
}

/// Whether nixpkgs' description names a kind of text.
///
/// `string matching the pattern …` is text as far as Slipway is concerned:
/// it writes the text, and NixOS checks the pattern and says so plainly if
/// it doesn't fit — which is a better error than anything Slipway could
/// make up about a regular expression.
fn is_text(text: &str) -> bool {
    const KINDS: [&str; 6] = [
        "string",
        "path",
        "absolute path",
        "non-empty string",
        "printable string without spaces",
        "single-line string",
    ];

    KINDS.contains(&text)
        || text.starts_with("string matching the pattern ")
        || text.starts_with("strings concatenated with ")
        || text.ends_with("single-line string")
        || text.starts_with("path, not containing")
        || text.starts_with("string, not containing")
}

/// The whole-number kind nixpkgs' description names, with any bounds it
/// gives.
///
/// nixpkgs writes bounds two ways: `between 0 and 65535 (both inclusive)`,
/// and `16 bit unsigned integer`, which means nothing above 65535.
fn whole_number(text: &str) -> Option<OptionType> {
    if !text.contains("integer") {
        return None;
    }

    let mut min = text.contains("unsigned").then_some(0);
    let mut max = None;

    if text.contains("meaning >0") || text.contains("positive integer") {
        min = Some(1);
    }
    if let Some(bits) = text
        .split_whitespace()
        .next()
        .and_then(|first| first.parse::<u32>().ok())
        && text.contains("bit")
    {
        max = Some(2_i64.saturating_pow(bits) - 1);
    }
    if let Some((from, rest)) = text.split_once(" and ")
        && let Some(low) = from
            .rsplit_once("between ")
            .and_then(|(_, low)| low.parse().ok())
        && let Some(high) = rest
            .split_whitespace()
            .next()
            .and_then(|high| high.parse().ok())
    {
        min = Some(low);
        max = Some(high);
    }

    Some(OptionType::Int { min, max })
}

/// `(submodule)` is `submodule`: nixpkgs brackets a type inside another.
fn unbracketed(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(text)
}

/// The words in `one of "yes", "no", "maybe"`.
fn quoted_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once('"') {
        let Some((word, left)) = after.split_once('"') else {
            break;
        };
        words.push(word.to_owned());
        rest = left;
    }
    words
}

/// Why a value isn't one this setting takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadValue {
    reason: String,
}

impl fmt::Display for BadValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for BadValue {}
