//! What the adapter answers a preset is held to is what Recyclarr 8.8.1 synced for it.
//!
//! `fixtures/recyclarr-8.8.1/synced` holds, for each include the plugin ships, the custom
//! formats a fresh Sonarr or Radarr held, and the quality profile it held, after
//! Recyclarr 8.8.1 synced that include into it from the guides at the commit each names;
//! `recordings/recyclarr/files` holds those guides as Recyclarr's clone held them, where
//! its run leaves them in its configuration directory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lemonfiber_ports::media::preset::Preset;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{Catalogued, Failure, Profiled, Syncing as _};
use recyclarr_adapter::recyclarr::guidance::guidance;
use recyclarr_adapter::recyclarr::{Recyclarr, CONFIGURATION};

/// The quality profile a curator held after the sync.
#[derive(Debug, serde::Deserialize)]
struct Profile {
    name: String,
    #[serde(rename = "minFormatScore")]
    minimum: i32,
    #[serde(rename = "cutoffFormatScore")]
    cutoff: i32,
    #[serde(rename = "formatItems")]
    scores: BTreeMap<String, i32>,
}

/// What a curator held after Recyclarr synced one include into it.
#[derive(Debug, serde::Deserialize)]
struct Synced {
    custom_formats: Vec<String>,
    profile: Profile,
}

/// A configuration directory of its own, removed when dropped.
struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copied(from: &Path, to: &Path) {
    let _ = std::fs::create_dir_all(to);
    for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            copied(&path, &to.join(entry.file_name()));
        } else {
            let _ = std::fs::copy(&path, to.join(entry.file_name()));
        }
    }
}

fn repository(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// Recyclarr's configuration directory as the plugin ships it, with the recorded guides
/// in its clone.
fn configuration(name: &str) -> Directory {
    let directory = Directory(
        std::env::temp_dir().join(format!("recyclarr-synced-{name}-{}", std::process::id())),
    );
    let _ = std::fs::remove_dir_all(&directory.0);
    copied(&repository("config/recyclarr"), &directory.0);
    copied(&repository("recordings/recyclarr/files"), &directory.0);
    directory
}

/// What the core asks of the curator of `which` held to `preset`.
fn profiled(which: Kind, preset: Preset) -> Profiled {
    Profiled {
        which,
        host: "curator".to_owned(),
        port: 8989,
        api_key: "curatorkey".to_owned(),
        preset,
    }
}

#[tokio::test]
async fn every_preset_is_answered_as_recyclarr_synced_its_include() {
    let directory = configuration("shipped");
    assert!(directory.0.join(CONFIGURATION).is_file());
    let recyclarr = Recyclarr::at(&directory.0);

    for which in [Kind::Tv, Kind::Movies] {
        for preset in Preset::ALL {
            let include = guidance(which, preset).file().trim_end_matches(".yml");
            let recorded = std::fs::read(repository(&format!(
                "fixtures/recyclarr-8.8.1/synced/{include}.json"
            )))
            .unwrap_or_default();
            let synced: Synced = serde_json::from_slice(&recorded)
                .unwrap_or_else(|why| unreachable!("{include} was recorded: {why}"));
            let answered = recyclarr.intended(&profiled(which, preset)).await;

            let Ok(Catalogued::Read { intended }) = answered else {
                unreachable!("{include}: {answered:?}");
            };
            assert_eq!(intended.formats, synced.custom_formats, "{include}");
            assert_eq!(intended.ran, None, "{include}");
            let [profile] = intended.profiles.as_slice() else {
                unreachable!("{include}: {:?}", intended.profiles);
            };
            assert_eq!(
                (&profile.name, profile.minimum, profile.cutoff),
                (
                    &synced.profile.name,
                    synced.profile.minimum,
                    synced.profile.cutoff
                ),
                "{include}"
            );
            let answered: BTreeMap<String, i32> = profile
                .scores
                .iter()
                .map(|scored| (scored.format.clone(), scored.score))
                .collect();
            for (format, score) in &answered {
                assert_eq!(
                    synced.profile.scores.get(format),
                    Some(score),
                    "{include}: {format}"
                );
            }
            for (format, score) in synced
                .profile
                .scores
                .iter()
                .filter(|(_, score)| **score != 0)
            {
                assert_eq!(answered.get(format), Some(score), "{include}: {format}");
            }
        }
    }
}

#[tokio::test]
async fn guides_or_a_configuration_beside_the_ones_synced_are_never_answered_as_synced() {
    let providers = configuration("providers");
    let _ = std::fs::write(
        providers.0.join("settings.yml"),
        "resource_providers:\n  - name: mine\n",
    );
    let beside = configuration("beside");
    let _ = std::fs::create_dir_all(beside.0.join("configs"));
    let _ = std::fs::write(beside.0.join("configs/mine.yml"), "sonarr: {}\n");

    for (directory, said) in [
        (
            providers,
            "settings.yml adds guides beside the official ones",
        ),
        (
            beside,
            "configs/mine.yml configures Recyclarr beside recyclarr.yml",
        ),
    ] {
        let answered = Recyclarr::at(&directory.0)
            .intended(&profiled(Kind::Tv, Preset::Balanced))
            .await;

        assert!(
            matches!(&answered, Err(Failure::Refused { detail, .. }) if detail == said),
            "{answered:?}"
        );
    }
}
