//! What the guides give an include, resolved as Recyclarr resolves it.
//!
//! The custom formats a profile is held to are those its guide profile's `formatItems`
//! name, those of every default group whose `include` names the profile's `trash_id`
//! and that is neither added nor skipped (its required and default formats), and those
//! of every group the include adds that names the profile (its required formats, its
//! default formats less those excluded, and those selected). A format's score is the
//! one its `trash_scores` give the profile's `trash_score_set`, else its `default`, and
//! one with neither is synced unscored. A profile's minimum and cutoff are its guide
//! profile's. A `trash_id` the guides do not hold is refused rather than passed over,
//! so the answer never leaves out what Recyclarr would sync.

use std::collections::{BTreeMap, BTreeSet};

use lemonfiber_ports::service::{FormatScore, Intended, IntendedProfile};
use serde::Deserialize;

use super::include::Include;

/// A guide quality profile.
#[derive(Debug, Clone, Deserialize)]
pub struct GuideProfile {
    trash_id: String,
    name: String,
    #[serde(rename = "minFormatScore")]
    minimum: i32,
    #[serde(rename = "cutoffFormatScore")]
    cutoff: i32,
    #[serde(default)]
    trash_score_set: Option<String>,
    #[serde(rename = "formatItems", default)]
    format_items: BTreeMap<String, String>,
}

/// A guide custom format.
#[derive(Debug, Clone, Deserialize)]
pub struct GuideFormat {
    trash_id: String,
    name: String,
    #[serde(default)]
    trash_scores: BTreeMap<String, i32>,
}

/// One custom format a guide group holds.
#[derive(Debug, Clone, Deserialize)]
struct Member {
    trash_id: String,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    default: bool,
}

/// The quality profiles a guide group is for.
#[derive(Debug, Clone, Default, Deserialize)]
struct Profiles {
    #[serde(default)]
    include: BTreeMap<String, String>,
}

/// A guide custom format group.
#[derive(Debug, Clone, Deserialize)]
pub struct GuideGroup {
    trash_id: String,
    #[serde(default)]
    default: Option<String>,
    #[serde(default)]
    custom_formats: Vec<Member>,
    #[serde(default)]
    quality_profiles: Profiles,
}

impl GuideGroup {
    /// Whether the group is synced without being added.
    fn by_default(&self) -> bool {
        self.default
            .as_deref()
            .is_some_and(|flag| flag.eq_ignore_ascii_case("true"))
    }

    /// Whether the group is for the profile `trash_id`.
    fn includes(&self, trash_id: &str) -> bool {
        self.quality_profiles
            .include
            .values()
            .any(|included| included.eq_ignore_ascii_case(trash_id))
    }
}

/// The guides for one curator: its quality profiles, custom formats and groups.
#[derive(Debug, Clone, Default)]
pub struct Guide {
    /// Each quality profile.
    pub profiles: Vec<GuideProfile>,
    /// Each custom format.
    pub formats: Vec<GuideFormat>,
    /// Each custom format group.
    pub groups: Vec<GuideGroup>,
}

/// The key a `trash_id` is held by: the guides match them whatever their case.
fn key(trash_id: &str) -> String {
    trash_id.to_ascii_lowercase()
}

/// What the guides give `include`: each format by name and each profile with the score
/// it gives each, with `ran` left none.
///
/// # Errors
///
/// Says which `trash_id` the guides do not hold.
pub fn resolved(include: &Include, guide: &Guide) -> Result<Intended, String> {
    let formats: BTreeMap<String, &GuideFormat> = guide
        .formats
        .iter()
        .map(|format| (key(&format.trash_id), format))
        .collect();
    let groups: BTreeMap<String, &GuideGroup> = guide
        .groups
        .iter()
        .map(|group| (key(&group.trash_id), group))
        .collect();
    let added: BTreeSet<String> = include
        .added
        .iter()
        .map(|group| key(&group.trash_id))
        .collect();
    let skipped: BTreeSet<String> = include.skipped.iter().map(|id| key(id)).collect();
    let asked_groups = include
        .added
        .iter()
        .map(|asked| {
            groups
                .get(&key(&asked.trash_id))
                .map(|group| (asked, *group))
                .ok_or_else(|| format!("the guides hold no custom format group {}", asked.trash_id))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut synced = BTreeSet::new();
    let mut profiles = Vec::new();
    for trash_id in &include.profiles {
        let profile = guide
            .profiles
            .iter()
            .find(|profile| profile.trash_id.eq_ignore_ascii_case(trash_id))
            .ok_or_else(|| format!("the guides hold no quality profile {trash_id}"))?;
        let mut held: Vec<String> = profile.format_items.values().map(|id| key(id)).collect();
        for group in groups.values().filter(|group| {
            group.by_default()
                && !added.contains(&key(&group.trash_id))
                && !skipped.contains(&key(&group.trash_id))
                && group.includes(trash_id)
        }) {
            held.extend(
                group
                    .custom_formats
                    .iter()
                    .filter(|member| member.required || member.default)
                    .map(|member| key(&member.trash_id)),
            );
        }
        for (asked, group) in asked_groups
            .iter()
            .filter(|(_, group)| group.includes(trash_id))
        {
            let select: BTreeSet<String> = asked.select.iter().map(|id| key(id)).collect();
            let exclude: BTreeSet<String> = asked.exclude.iter().map(|id| key(id)).collect();
            held.extend(
                group
                    .custom_formats
                    .iter()
                    .map(|member| (member, key(&member.trash_id)))
                    .filter(|(member, id)| {
                        member.required
                            || (member.default && !exclude.contains(id))
                            || (select.contains(id) && !exclude.contains(id))
                    })
                    .map(|(_, id)| id),
            );
        }
        let mut scores = BTreeMap::new();
        for id in held {
            let format = formats
                .get(&id)
                .ok_or_else(|| format!("the guides hold no custom format {id}"))?;
            synced.insert(format.name.clone());
            let score = profile
                .trash_score_set
                .as_deref()
                .and_then(|set| format.trash_scores.get(set))
                .or_else(|| format.trash_scores.get("default"));
            if let Some(score) = score {
                scores.entry(format.name.clone()).or_insert(*score);
            }
        }
        profiles.push(IntendedProfile {
            name: profile.name.clone(),
            minimum: profile.minimum,
            cutoff: profile.cutoff,
            scores: scores
                .into_iter()
                .map(|(format, score)| FormatScore { format, score })
                .collect(),
        });
    }
    Ok(Intended {
        formats: synced.into_iter().collect(),
        profiles,
        ran: None,
    })
}

#[cfg(test)]
mod tests;
