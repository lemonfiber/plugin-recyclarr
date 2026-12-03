use lemonfiber_ports::service::{FormatScore, IntendedProfile};
use serde_json::json;

use super::{resolved, Guide, GuideFormat, GuideGroup, GuideProfile};
use crate::recyclarr::include::{Added, Include};

fn format(trash_id: &str, name: &str, scores: &serde_json::Value) -> GuideFormat {
    serde_json::from_value(json!({"trash_id": trash_id, "name": name, "trash_scores": scores}))
        .unwrap_or_else(|why| unreachable!("a format: {why}"))
}

fn group(value: serde_json::Value) -> GuideGroup {
    serde_json::from_value(value).unwrap_or_else(|why| unreachable!("a group: {why}"))
}

fn profile(value: serde_json::Value) -> GuideProfile {
    serde_json::from_value(value).unwrap_or_else(|why| unreachable!("a profile: {why}"))
}

fn scored(scores: &[(&str, i32)]) -> Vec<FormatScore> {
    scores
        .iter()
        .map(|(format, score)| FormatScore {
            format: (*format).to_owned(),
            score: *score,
        })
        .collect()
}

fn guide() -> Guide {
    Guide {
        profiles: vec![
            profile(json!({
                "trash_id": "P1", "name": "Web", "minFormatScore": 0, "cutoffFormatScore": 10000,
                "formatItems": {"Repack": "f-repack", "Unscored": "f-unscored"}
            })),
            profile(json!({
                "trash_id": "p2", "name": "Set", "minFormatScore": 5, "cutoffFormatScore": 20,
                "trash_score_set": "special", "formatItems": {"Repack": "f-repack"}
            })),
        ],
        formats: vec![
            format("F-REPACK", "Repack", &json!({"default": 5, "special": 7})),
            format("f-unscored", "Unscored", &json!({"other": 3})),
            format("f-required", "Required", &json!({"default": -100})),
            format("f-default", "Default", &json!({"default": 10})),
            format("f-optional", "Optional", &json!({"default": 20})),
            format("f-auto", "Auto", &json!({"default": 30})),
            format("f-auto-optional", "AutoOptional", &json!({"default": 40})),
            format("f-skipped", "Skipped", &json!({"default": 50})),
            format("f-elsewhere", "Elsewhere", &json!({"default": 60})),
        ],
        groups: vec![
            group(json!({
                "trash_id": "g-added", "name": "Added",
                "custom_formats": [
                    {"trash_id": "f-required", "required": true},
                    {"trash_id": "f-default", "required": false, "default": true},
                    {"trash_id": "f-optional", "required": false}
                ],
                "quality_profiles": {"include": {"Web": "p1", "Set": "p2"}}
            })),
            group(json!({
                "trash_id": "g-auto", "name": "Auto", "default": "true",
                "custom_formats": [
                    {"trash_id": "f-auto", "required": true},
                    {"trash_id": "f-auto-optional", "required": false}
                ],
                "quality_profiles": {"include": {"Web": "p1"}}
            })),
            group(json!({
                "trash_id": "g-skipped", "name": "Skipped", "default": "TRUE",
                "custom_formats": [{"trash_id": "f-skipped", "required": true}],
                "quality_profiles": {"include": {"Web": "p1"}}
            })),
            group(json!({
                "trash_id": "g-elsewhere", "name": "Elsewhere", "default": "true",
                "custom_formats": [{"trash_id": "f-elsewhere", "required": true}],
                "quality_profiles": {"include": {"Other": "p9"}}
            })),
            group(json!({
                "trash_id": "g-not-default", "name": "Not default", "default": "false",
                "custom_formats": [{"trash_id": "f-elsewhere", "required": true}],
                "quality_profiles": {"include": {"Web": "p1"}}
            })),
        ],
    }
}

fn include(select: &[&str], exclude: &[&str]) -> Include {
    Include {
        profiles: vec!["p1".to_owned()],
        added: vec![Added {
            trash_id: "G-ADDED".to_owned(),
            select: select.iter().map(|id| (*id).to_owned()).collect(),
            exclude: exclude.iter().map(|id| (*id).to_owned()).collect(),
        }],
        skipped: vec!["g-skipped".to_owned()],
    }
}

#[test]
fn a_profile_holds_its_format_items_the_default_groups_for_it_and_what_each_added_group_gives() {
    let intended = resolved(&include(&[], &[]), &guide());

    assert_eq!(
        intended.as_ref().map(|intended| &intended.formats),
        Ok(&["Auto", "Default", "Repack", "Required", "Unscored"]
            .map(str::to_owned)
            .to_vec())
    );
    assert_eq!(
        intended.map(|intended| (intended.profiles, intended.ran)),
        Ok((
            vec![IntendedProfile {
                name: "Web".to_owned(),
                minimum: 0,
                cutoff: 10000,
                scores: scored(&[
                    ("Auto", 30),
                    ("Default", 10),
                    ("Repack", 5),
                    ("Required", -100)
                ]),
            }],
            None
        ))
    );
}

#[test]
fn a_selected_format_is_held_and_an_excluded_one_is_not_though_selected() {
    let intended = resolved(
        &include(&["f-optional"], &["f-default", "f-required"]),
        &guide(),
    );

    assert_eq!(
        intended.map(|intended| intended.formats),
        Ok(["Auto", "Optional", "Repack", "Required", "Unscored"]
            .map(str::to_owned)
            .to_vec())
    );
    let excluded_though_selected = resolved(&include(&["f-optional"], &["f-optional"]), &guide());
    assert!(excluded_though_selected
        .is_ok_and(|intended| !intended.formats.contains(&"Optional".to_owned())));
}

#[test]
fn a_profiles_score_set_gives_each_score_and_the_default_where_the_set_has_none() {
    let mut asked = include(&[], &[]);
    asked.profiles = vec!["P2".to_owned()];

    let intended = resolved(&asked, &guide());

    assert_eq!(
        intended.map(|intended| intended.profiles),
        Ok(vec![IntendedProfile {
            name: "Set".to_owned(),
            minimum: 5,
            cutoff: 20,
            scores: scored(&[("Default", 10), ("Repack", 7), ("Required", -100)]),
        }])
    );
}

#[test]
fn an_added_group_not_for_the_profile_gives_it_nothing_and_an_added_default_group_is_added_once() {
    let asked = Include {
        profiles: vec!["p1".to_owned()],
        added: vec![
            Added {
                trash_id: "g-elsewhere".to_owned(),
                ..Added::default()
            },
            Added {
                trash_id: "g-auto".to_owned(),
                ..Added::default()
            },
        ],
        skipped: Vec::new(),
    };

    let intended = resolved(&asked, &guide());

    assert_eq!(
        intended.map(|intended| intended.formats),
        Ok(["Auto", "Repack", "Skipped", "Unscored"]
            .map(str::to_owned)
            .to_vec())
    );
}

#[test]
fn a_trash_id_the_guides_do_not_hold_is_refused_naming_it() {
    let mut no_profile = include(&[], &[]);
    no_profile.profiles = vec!["p-gone".to_owned()];
    let mut no_group = include(&[], &[]);
    if let Some(group) = no_group.added.first_mut() {
        group.trash_id = "g-gone".to_owned();
    }
    let mut no_format = guide();
    no_format.formats.retain(|format| format.name != "Auto");

    assert_eq!(
        resolved(&no_profile, &guide()),
        Err("the guides hold no quality profile p-gone".to_owned())
    );
    assert_eq!(
        resolved(&no_group, &guide()),
        Err("the guides hold no custom format group g-gone".to_owned())
    );
    assert_eq!(
        resolved(&include(&[], &[]), &no_format),
        Err("the guides hold no custom format f-auto".to_owned())
    );
}
