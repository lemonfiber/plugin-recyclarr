use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use lemonfiber_ports::media::preset::Preset;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{
    Applied, Catalogued, Failure, FormatScore, Intended, IntendedProfile, Profiled, Syncing as _,
};

use super::guidance::rewrite;
use super::{Recyclarr, CONFIGURATION, CORE_SHIPPED, LARGEST_EDIT, PRESETS, SECRETS, SHIPPED};

const KEY: &str = "curatorkey";

/// A configuration directory of its own, removed when dropped.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("recyclarr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::create_dir_all(&path);
        Self(path)
    }

    fn holding(name: &str, configuration: &str) -> Self {
        let directory = Self::new(name);
        let _ = std::fs::write(directory.0.join(CONFIGURATION), configuration);
        directory
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap_or_default()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn profiled(which: Kind, preset: Preset) -> Profiled {
    Profiled {
        which,
        host: "radarr".to_owned(),
        port: 7878,
        api_key: KEY.to_owned(),
        preset,
    }
}

#[tokio::test]
async fn a_preset_applied_is_written_with_its_key_owner_only_and_reads_back() {
    let directory = Directory::holding("apply", SHIPPED);
    let recyclarr = Recyclarr::at(&directory.0);

    assert!(matches!(
        recyclarr
            .apply(&profiled(Kind::Movies, Preset::Maximum))
            .await,
        Ok(Applied::OnRestart)
    ));

    let written = directory.file(CONFIGURATION);
    assert!(written.starts_with("# lemonfiber wrote this; sha256 "));
    assert!(written.contains("radarr-uhd-bluray-web.yml"));
    assert!(written.contains("api_key: !secret radarr_api_key"));
    assert!(!written.contains(KEY));
    assert_eq!(
        directory.file(SECRETS),
        format!("radarr_api_key: \"{KEY}\"\n")
    );
    let mode = std::fs::metadata(directory.0.join(SECRETS))
        .map(|held| held.permissions().mode() & 0o777)
        .unwrap_or_default();
    assert_eq!(mode, 0o600);
    assert_eq!(
        recyclarr.applied(Kind::Movies).await.ok(),
        Some(Some(Preset::Maximum))
    );
    assert_eq!(recyclarr.applied(Kind::Tv).await.ok(), Some(None));
}

#[tokio::test]
async fn each_curator_keeps_its_own_key_and_preset_and_an_operators_secret_stays() {
    let directory = Directory::new("both");
    let _ = std::fs::write(
        directory.0.join(SECRETS),
        "sonarr_api_key: \"old\"\nmine: \"kept\"\n",
    );
    let recyclarr = Recyclarr::at(&directory.0);

    assert!(recyclarr
        .apply(&profiled(Kind::Tv, Preset::HighQuality))
        .await
        .is_ok());
    assert!(recyclarr
        .apply(&profiled(Kind::Movies, Preset::SpaceSaving))
        .await
        .is_ok());

    let secrets = directory.file(SECRETS);
    assert!(secrets.contains("mine: \"kept\""));
    assert!(secrets.contains(&format!("sonarr_api_key: \"{KEY}\"")));
    assert!(secrets.contains(&format!("radarr_api_key: \"{KEY}\"")));
    assert!(!secrets.contains("old"));
    assert_eq!(
        recyclarr.applied(Kind::Tv).await.ok(),
        Some(Some(Preset::HighQuality))
    );
    assert_eq!(
        recyclarr.applied(Kind::Movies).await.ok(),
        Some(Some(Preset::SpaceSaving))
    );
}

#[tokio::test]
async fn a_configuration_the_core_wrote_is_taken_as_ours() {
    for series in Preset::ALL {
        let core = rewrite(
            &rewrite(CORE_SHIPPED, Kind::Tv, series),
            Kind::Movies,
            Preset::Maximum,
        );
        let directory = Directory::holding("core", &core);

        let applied = Recyclarr::at(&directory.0)
            .apply(&profiled(Kind::Tv, Preset::Balanced))
            .await;

        assert!(applied.is_ok(), "{series:?}: {applied:?}");
        let written = directory.file(CONFIGURATION);
        assert!(written.contains("api_key: !secret sonarr_api_key"));
        assert!(written.contains("api_key: !env_var RADARR_API_KEY"));
        assert!(written.contains("radarr-uhd-bluray-web.yml"));
    }
}

#[tokio::test]
async fn a_configuration_changed_by_hand_is_named_and_never_written_over() {
    let directory = Directory::holding("edited", SHIPPED);
    let recyclarr = Recyclarr::at(&directory.0);
    assert!(recyclarr
        .apply(&profiled(Kind::Tv, Preset::Balanced))
        .await
        .is_ok());
    let edited = directory
        .file(CONFIGURATION)
        .replace("sonarr-web-1080p", "sonarr-mine");
    let _ = std::fs::write(directory.0.join(CONFIGURATION), &edited);

    for answer in [
        recyclarr.apply(&profiled(Kind::Tv, Preset::Maximum)).await,
        recyclarr.applied(Kind::Tv).await.map(|_| Applied::Now),
    ] {
        assert!(
            matches!(&answer, Err(Failure::Refused { detail, .. }) if detail.contains(CONFIGURATION)),
            "{answer:?}"
        );
    }
    assert_eq!(directory.file(CONFIGURATION), edited);
}

#[tokio::test]
async fn a_preset_record_changed_by_hand_is_customised() {
    let directory = Directory::holding("record", SHIPPED);
    let recyclarr = Recyclarr::at(&directory.0);
    assert!(recyclarr
        .apply(&profiled(Kind::Tv, Preset::Balanced))
        .await
        .is_ok());

    let _ = std::fs::write(directory.0.join(PRESETS), r#"{"tv":"maximum"}"#);
    let moved = recyclarr.applied(Kind::Tv).await;
    let _ = std::fs::write(directory.0.join(PRESETS), "not json");
    let broken = recyclarr.applied(Kind::Tv).await;

    for answer in [moved, broken] {
        assert!(matches!(answer, Err(Failure::Refused { .. })), "{answer:?}");
    }
}

#[tokio::test]
async fn an_address_or_key_out_of_its_grammar_is_refused_before_anything_is_written() {
    let directory = Directory::holding("grammar", SHIPPED);
    let recyclarr = Recyclarr::at(&directory.0);

    for (host, port, key) in [
        ("radarr\n", 7878, KEY),
        ("", 7878, KEY),
        ("radarr", 0, KEY),
        ("a/b", 7878, KEY),
        ("radarr", 7878, "a\"b"),
        ("radarr", 7878, ""),
    ] {
        let mut asked = profiled(Kind::Movies, Preset::Balanced);
        host.clone_into(&mut asked.host);
        asked.port = port;
        key.clone_into(&mut asked.api_key);
        assert!(matches!(
            recyclarr.apply(&asked).await,
            Err(Failure::Refused { .. })
        ));
    }
    assert_eq!(directory.file(CONFIGURATION), SHIPPED);
    assert!(directory.file(SECRETS).is_empty());
}

#[tokio::test]
async fn a_link_or_a_file_that_is_not_text_is_refused_naming_it() {
    let linked = Directory::new("linked");
    let outside = Directory::holding("linked-outside", SHIPPED);
    let _ = std::os::unix::fs::symlink(outside.0.join(CONFIGURATION), linked.0.join(CONFIGURATION));
    let binary = Directory::new("binary");
    let _ = std::fs::write(binary.0.join(CONFIGURATION), [0xff, 0xfe]);

    for at in [&linked, &binary] {
        let refused = Recyclarr::at(&at.0)
            .apply(&profiled(Kind::Tv, Preset::Balanced))
            .await;
        assert!(
            matches!(&refused, Err(Failure::Refused { detail, .. }) if detail.contains(CONFIGURATION)),
            "{refused:?}"
        );
    }
    assert_eq!(outside.file(CONFIGURATION), SHIPPED);
}

#[tokio::test]
async fn a_directory_that_is_not_there_is_unavailable() {
    let recyclarr = Recyclarr::at(Path::new("/nonexistent/recyclarr-configuration"));

    assert!(!recyclarr.answers().await);
    assert!(matches!(
        recyclarr.apply(&profiled(Kind::Tv, Preset::Balanced)).await,
        Err(Failure::Unavailable { .. })
    ));
}

#[tokio::test]
async fn a_configuration_that_is_the_adapters_own_has_no_edit_and_reapply_is_apply() {
    let directory = Directory::holding("own", SHIPPED);
    let recyclarr = Recyclarr::at(&directory.0);

    assert!(matches!(
        recyclarr.edited(&profiled(Kind::Tv, Preset::Maximum)).await,
        Ok(None)
    ));
    let reapplied = recyclarr
        .reapply(&profiled(Kind::Tv, Preset::Maximum))
        .await;

    assert!(
        matches!(&reapplied, Ok(done) if done.replaced.is_none() && done.applied == Applied::OnRestart),
        "{reapplied:?}"
    );
    assert_eq!(
        recyclarr.applied(Kind::Tv).await.ok(),
        Some(Some(Preset::Maximum))
    );
}

#[tokio::test]
async fn a_hand_edit_is_answered_whole_beside_what_putting_the_profiles_back_writes() {
    let directory = Directory::holding("handed", SHIPPED);
    let recyclarr = Recyclarr::at(&directory.0);
    assert!(recyclarr
        .apply(&profiled(Kind::Movies, Preset::Maximum))
        .await
        .is_ok());
    let edited = "sonarr:\n  mine:\n    base_url: http://elsewhere:1\n";
    let _ = std::fs::write(directory.0.join(CONFIGURATION), edited);

    let answer = recyclarr
        .edited(&profiled(Kind::Tv, Preset::Balanced))
        .await;

    let Ok(Some(edit)) = answer else {
        unreachable!("a hand edit is answered: {answer:?}");
    };
    assert_eq!(edit.path, "recyclarr.yml");
    assert_eq!(edit.on_disk, edited);
    assert!(edit.preset.starts_with("# lemonfiber wrote this; sha256 "));
    assert!(edit.preset.contains("sonarr-web-1080p.yml"));
    assert!(edit.preset.contains("radarr-uhd-bluray-web.yml"));
    assert!(!edit.preset.contains(KEY));
    assert_eq!(directory.file(CONFIGURATION), edited);
}

#[tokio::test]
async fn reapply_writes_over_a_hand_edit_and_answers_what_it_replaced() {
    let directory = Directory::holding("reapply", "sonarr:\n  mine: {}\n");
    let _ = std::fs::write(directory.0.join(PRESETS), "not json");
    let recyclarr = Recyclarr::at(&directory.0);

    let answer = recyclarr
        .reapply(&profiled(Kind::Tv, Preset::Maximum))
        .await;

    let Ok(done) = answer else {
        unreachable!("reapply writes: {answer:?}");
    };
    assert_eq!(done.applied, Applied::OnRestart);
    assert_eq!(
        done.replaced.map(|edit| (edit.on_disk, edit.preset)),
        Some((
            "sonarr:\n  mine: {}\n".to_owned(),
            directory.file(CONFIGURATION)
        ))
    );
    assert_eq!(
        recyclarr.applied(Kind::Tv).await.ok(),
        Some(Some(Preset::Maximum))
    );
    assert!(directory.file(SECRETS).contains(KEY));
}

#[tokio::test]
async fn an_edit_larger_than_an_edit_carries_is_refused_and_left() {
    let large = format!("# {}\n", "a".repeat(LARGEST_EDIT));
    let directory = Directory::holding("large", &large);
    let recyclarr = Recyclarr::at(&directory.0);

    for answer in [
        recyclarr
            .edited(&profiled(Kind::Tv, Preset::Balanced))
            .await
            .map(|_| ()),
        recyclarr
            .reapply(&profiled(Kind::Tv, Preset::Balanced))
            .await
            .map(|_| ()),
    ] {
        assert!(
            matches!(&answer, Err(Failure::Refused { detail, .. }) if detail.contains("larger than")),
            "{answer:?}"
        );
    }
    assert_eq!(directory.file(CONFIGURATION), large);
}

#[tokio::test]
async fn an_edit_asked_with_a_curator_out_of_grammar_is_refused() {
    let directory = Directory::holding("edit-grammar", SHIPPED);
    let mut asked = profiled(Kind::Tv, Preset::Balanced);
    asked.port = 0;

    assert!(matches!(
        Recyclarr::at(&directory.0).edited(&asked).await,
        Err(Failure::Refused { .. })
    ));
}

#[test]
fn every_secret_the_shipped_configuration_names_is_shipped_blank() {
    let secrets = include_str!("../../config/recyclarr/secrets.yml");
    let named: Vec<&str> = SHIPPED
        .lines()
        .filter_map(|line| line.split_once("!secret ").map(|(_, name)| name.trim()))
        .collect();

    assert_eq!(named, ["sonarr_api_key", "radarr_api_key"]);
    for name in named {
        assert!(
            secrets.lines().any(|line| line == format!("{name}: \"\"")),
            "{name}"
        );
    }
}

/// Write `contents` at `path` beneath `directory`, with every directory on the way.
fn put(directory: &Directory, path: &str, contents: &str) {
    let at = directory.0.join(path);
    if let Some(parent) = at.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(at, contents);
}

/// A configuration directory holding the shipped configuration, the include the
/// Balanced television preset names, and guides for it.
fn guided(name: &str) -> Directory {
    let directory = Directory::holding(name, SHIPPED);
    put(
        &directory,
        "includes/sonarr-web-1080p.yml",
        "quality_profiles:\n  - trash_id: p1\ncustom_format_groups:\n  add:\n    - trash_id: g1\n",
    );
    let guides = "resources/trash-guides/git/official";
    put(
        &directory,
        &format!("{guides}/metadata.json"),
        r#"{"json_paths": {"sonarr": {"custom_formats": ["docs/json/sonarr/cf"],
            "quality_profiles": ["docs/json/sonarr/quality-profiles"],
            "custom_format_groups": ["docs/json/sonarr/cf-groups"]}}}"#,
    );
    put(
        &directory,
        &format!("{guides}/docs/json/sonarr/quality-profiles/web-1080p.json"),
        r#"{"trash_id": "p1", "name": "WEB-1080p", "minFormatScore": 0,
            "cutoffFormatScore": 10000, "formatItems": {"Repack": "f1"}}"#,
    );
    put(
        &directory,
        &format!("{guides}/docs/json/sonarr/cf/repack.json"),
        r#"{"trash_id": "f1", "name": "Repack", "trash_scores": {"default": 5}}"#,
    );
    put(
        &directory,
        &format!("{guides}/docs/json/sonarr/cf/lq.json"),
        r#"{"trash_id": "f2", "name": "LQ", "trash_scores": {"default": -10000}}"#,
    );
    put(
        &directory,
        &format!("{guides}/docs/json/sonarr/cf/README.md"),
        "not a guide",
    );
    put(
        &directory,
        &format!("{guides}/docs/json/sonarr/cf-groups/unwanted.json"),
        r#"{"trash_id": "g1", "name": "Unwanted", "custom_formats":
            [{"trash_id": "f2", "required": true}],
            "quality_profiles": {"include": {"WEB-1080p": "p1"}}}"#,
    );
    directory
}

#[test]
fn a_curators_state_is_named_as_recyclarr_names_it() {
    assert_eq!(super::state_name("http://sonarr:8989"), "baa8de56199cb645");
    assert_eq!(super::state_name("http://radarr:7878"), "7de96ad84fa57af3");
}

#[tokio::test]
async fn intended_is_what_the_guides_give_the_presets_include_and_when_the_sync_last_ran() {
    let directory = guided("intended");
    let recyclarr = Recyclarr::at(&directory.0);
    let asked = profiled(Kind::Tv, Preset::Balanced);
    let never = recyclarr.intended(&asked).await;
    put(
        &directory,
        "state/sonarr/7de96ad84fa57af3/quality-profile-mappings.json",
        "{}",
    );
    let synced = std::fs::metadata(
        directory
            .0
            .join("state/sonarr/7de96ad84fa57af3/quality-profile-mappings.json"),
    )
    .and_then(|held| held.modified())
    .ok()
    .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
    .and_then(|since| i64::try_from(since.as_secs()).ok());

    let ran = recyclarr.intended(&asked).await;

    let expected = |ran| Catalogued::Read {
        intended: Intended {
            formats: vec!["LQ".to_owned(), "Repack".to_owned()],
            profiles: vec![IntendedProfile {
                name: "WEB-1080p".to_owned(),
                minimum: 0,
                cutoff: 10000,
                scores: vec![
                    FormatScore {
                        format: "LQ".to_owned(),
                        score: -10000,
                    },
                    FormatScore {
                        format: "Repack".to_owned(),
                        score: 5,
                    },
                ],
            }],
            ran,
        },
    };
    assert_eq!(never.ok(), Some(expected(None)));
    assert!(synced.is_some());
    assert_eq!(ran.ok(), Some(expected(synced)));
}

#[tokio::test]
async fn guides_that_cannot_be_read_are_answered_unreadable_with_why() {
    let missing = Directory::holding("no-guides", SHIPPED);
    put(
        &missing,
        "includes/sonarr-web-1080p.yml",
        "quality_profiles:\n  - trash_id: p1\n",
    );
    let broken = guided("broken-guide");
    put(
        &broken,
        "resources/trash-guides/git/official/docs/json/sonarr/cf/broken.json",
        "{",
    );
    let broken_profile = guided("broken-profile-guide");
    put(
        &broken_profile,
        "resources/trash-guides/git/official/docs/json/sonarr/quality-profiles/broken.json",
        "{",
    );
    let broken_group = guided("broken-group-guide");
    put(
        &broken_group,
        "resources/trash-guides/git/official/docs/json/sonarr/cf-groups/broken.json",
        "{",
    );
    let linked = guided("linked-guide");
    let guides = linked
        .0
        .join("resources/trash-guides/git/official/docs/json/sonarr");
    let _ = std::fs::rename(guides.join("cf"), linked.0.join("cf-elsewhere"));
    let _ = std::os::unix::fs::symlink(linked.0.join("cf-elsewhere"), guides.join("cf"));
    let climbing = guided("climbing-guide");
    put(
        &climbing,
        "resources/trash-guides/git/official/metadata.json",
        r#"{"json_paths": {"sonarr": {"custom_formats": ["docs/../../../outside"],
            "quality_profiles": [], "custom_format_groups": []}}}"#,
    );
    let unnamed = guided("unnamed-guide");
    put(
        &unnamed,
        "resources/trash-guides/git/official/metadata.json",
        r#"{"json_paths": {}}"#,
    );
    let unparsed = guided("unparsed-metadata");
    put(
        &unparsed,
        "resources/trash-guides/git/official/metadata.json",
        "[",
    );
    let unknown = guided("unknown-profile");
    put(
        &unknown,
        "includes/sonarr-web-1080p.yml",
        "quality_profiles:\n  - trash_id: p-gone\n",
    );
    let asked = profiled(Kind::Tv, Preset::Balanced);

    let why = |directory: &Directory| {
        let recyclarr = Recyclarr::at(&directory.0);
        let asked = asked.clone();
        async move {
            match recyclarr.intended(&asked).await {
                Ok(Catalogued::Unreadable { why }) => why,
                other => format!("{other:?}"),
            }
        }
    };
    assert_eq!(
        why(&missing).await,
        "the guides' metadata.json is not there"
    );
    assert!(why(&broken)
        .await
        .starts_with("docs/json/sonarr/cf/broken.json is not a guide file"));
    assert!(why(&broken_profile)
        .await
        .starts_with("docs/json/sonarr/quality-profiles/broken.json is not a guide file"));
    assert!(why(&broken_group)
        .await
        .starts_with("docs/json/sonarr/cf-groups/broken.json is not a guide file"));
    assert_eq!(why(&linked).await, "cf is a link or not a plain file");
    assert_eq!(why(&climbing).await, r#"".." is not one plain file name"#);
    assert_eq!(
        why(&unnamed).await,
        "the guides' metadata.json names no sonarr"
    );
    assert!(why(&unparsed)
        .await
        .starts_with("the guides' metadata.json is not read"));
    assert_eq!(
        why(&unknown).await,
        "the guides hold no quality profile p-gone"
    );
}

#[tokio::test]
async fn intended_is_refused_where_recyclarr_reads_what_the_answer_would_leave_out() {
    let asked = profiled(Kind::Tv, Preset::Balanced);
    let refusal = |directory: &Directory| {
        let recyclarr = Recyclarr::at(&directory.0);
        let asked = asked.clone();
        async move {
            match recyclarr.intended(&asked).await {
                Err(Failure::Refused { detail, .. }) => detail,
                other => format!("{other:?}"),
            }
        }
    };
    let other_config = guided("other-config");
    put(&other_config, "configs/mine.yaml", "sonarr: {}\n");
    put(&other_config, "configs/notes.txt", "kept");
    let providers = guided("providers");
    put(
        &providers,
        "settings.yml",
        "# resource_providers: commented\nresource_providers:\n  - name: mine\n",
    );
    let edited_include = guided("edited-include");
    put(
        &edited_include,
        "includes/sonarr-web-1080p.yml",
        "custom_formats:\n  - trash_ids:\n      - f1\n",
    );
    let no_include = guided("no-include");
    let _ = std::fs::remove_file(no_include.0.join("includes/sonarr-web-1080p.yml"));
    let binary_include = guided("binary-include");
    let _ = std::fs::write(
        binary_include.0.join("includes/sonarr-web-1080p.yml"),
        [0xff, 0xfe],
    );
    let by_hand = guided("by-hand");
    put(&by_hand, CONFIGURATION, "sonarr: {}\n");
    let commented = guided("commented-settings");
    put(&commented, "settings.yml", "# resource_providers:\n");

    assert_eq!(
        refusal(&other_config).await,
        "configs/mine.yaml configures Recyclarr beside recyclarr.yml"
    );
    assert_eq!(
        refusal(&providers).await,
        "settings.yml adds guides beside the official ones"
    );
    assert_eq!(
        refusal(&edited_include).await,
        "includes/sonarr-web-1080p.yml: custom_formats is not read"
    );
    assert_eq!(
        refusal(&no_include).await,
        "includes/sonarr-web-1080p.yml is not there"
    );
    assert_eq!(
        refusal(&binary_include).await,
        "includes/sonarr-web-1080p.yml is not text"
    );
    assert_eq!(
        refusal(&by_hand).await,
        "recyclarr.yml was changed by hand, so it is left as it is"
    );
    assert!(Recyclarr::at(&commented.0).intended(&asked).await.is_ok());
}

#[tokio::test]
async fn guides_grown_past_what_is_read_are_answered_unreadable() {
    let directory = guided("large-guides");
    let root = lemonfiber_adapter_kit::shared::Shared::at(
        &directory.0.join("resources/trash-guides/git/official"),
    );
    let mut held = super::LARGEST_GUIDES;

    let read = Recyclarr::guide_files(
        &root,
        &["docs/json/sonarr/cf".to_owned()],
        &mut held,
        super::MOST_GUIDE_DIRECTORIES,
    )
    .await;

    assert_eq!(
        read.err().map(|why| why.to_string()),
        Some(format!(
            "the guides are larger than the {} bytes read",
            super::LARGEST_GUIDES
        ))
    );
}

#[tokio::test]
async fn a_guide_file_in_a_directory_beneath_is_read_as_recyclarr_reads_it() {
    let flat = guided("flat-guides");
    let nested = guided("nested-guides");
    let guides = nested
        .0
        .join("resources/trash-guides/git/official/docs/json/sonarr");
    let _ = std::fs::create_dir_all(guides.join("cf-groups/default"));
    let _ = std::fs::rename(
        guides.join("cf-groups/unwanted.json"),
        guides.join("cf-groups/default/unwanted.json"),
    );
    let _ = std::fs::create_dir_all(guides.join("cf/unwanted/lq"));
    let _ = std::fs::rename(
        guides.join("cf/lq.json"),
        guides.join("cf/unwanted/lq/lq.json"),
    );
    let asked = profiled(Kind::Tv, Preset::Balanced);

    let read = Recyclarr::at(&nested.0).intended(&asked).await;

    assert!(guides.join("cf/unwanted/lq/lq.json").is_file());
    assert!(matches!(read, Ok(Catalogued::Read { .. })), "{read:?}");
    assert_eq!(
        read.ok(),
        Recyclarr::at(&flat.0).intended(&asked).await.ok()
    );
}

#[tokio::test]
async fn guides_holding_more_directories_than_are_walked_are_answered_unreadable() {
    let directory = guided("deep-guides");
    put(
        &directory,
        "resources/trash-guides/git/official/docs/json/sonarr/cf/deeper/x.json",
        "{}",
    );
    let root = lemonfiber_adapter_kit::shared::Shared::at(
        &directory.0.join("resources/trash-guides/git/official"),
    );

    let read = Recyclarr::guide_files(&root, &["docs/json/sonarr/cf".to_owned()], &mut 0, 1).await;

    assert_eq!(
        read.err().map(|why| why.to_string()),
        Some("docs/json/sonarr/cf holds more than 1 directories".to_owned())
    );
}
