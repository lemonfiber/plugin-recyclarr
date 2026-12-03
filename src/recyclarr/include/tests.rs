use super::{read, Added, Include};

fn group(trash_id: &str, select: &[&str], exclude: &[&str]) -> Added {
    Added {
        trash_id: trash_id.to_owned(),
        select: select.iter().map(|id| (*id).to_owned()).collect(),
        exclude: exclude.iter().map(|id| (*id).to_owned()).collect(),
    }
}

#[test]
fn every_shipped_include_is_read_as_its_profile_and_the_groups_it_adds() {
    let shipped = [
        (
            include_str!("../../../config/recyclarr/includes/sonarr-web-1080p.yml"),
            "72dae194fc92bf828f32cde7744e51a1",
            vec![
                "158188097a58d7687dee647e04af0da3",
                "74aff4168620ed49dcc67e92b2c2a5b4",
                "85fae4a2294965b75710ef2989c850eb",
                "59c3af66780d08332fdc64e68297098f",
            ],
        ),
        (
            include_str!("../../../config/recyclarr/includes/sonarr-web-2160p.yml"),
            "d1498e7d189fbe6c7110ceaabb7473e6",
            vec![
                "e3f37512790f00d0e89e54fe5e790d1c",
                "74aff4168620ed49dcc67e92b2c2a5b4",
                "85fae4a2294965b75710ef2989c850eb",
                "59c3af66780d08332fdc64e68297098f",
            ],
        ),
        (
            include_str!("../../../config/recyclarr/includes/radarr-sqp-1-web-1080p.yml"),
            "90a3370d2d30cbaf08d9c23b856a12c8",
            vec!["15b1cf0b6f1a1493856a4355907affee"],
        ),
        (
            include_str!("../../../config/recyclarr/includes/radarr-hd-bluray-web.yml"),
            "d1d67249d3890e49bc12e275d989a7e9",
            vec![
                "f8bf8eab4617f12dfdbd16303d8da245",
                "a3ac6af01d78e4f21fcb75f601ac96df",
            ],
        ),
        (
            include_str!("../../../config/recyclarr/includes/radarr-remux-web-1080p.yml"),
            "9ca12ea80aa55ef916e3751f4b874151",
            vec![
                "f8bf8eab4617f12dfdbd16303d8da245",
                "a3ac6af01d78e4f21fcb75f601ac96df",
            ],
        ),
        (
            include_str!("../../../config/recyclarr/includes/radarr-uhd-bluray-web.yml"),
            "64fb5f9858489bdac2af690e27c8f42f",
            vec![
                "ff204bbcecdd487d1cefcefdbf0c278d",
                "a3ac6af01d78e4f21fcb75f601ac96df",
            ],
        ),
    ];

    for (text, profile, groups) in shipped {
        assert_eq!(
            read(text),
            Ok(Include {
                profiles: vec![profile.to_owned()],
                added: groups.into_iter().map(|id| group(id, &[], &[])).collect(),
                skipped: Vec::new(),
            })
        );
    }
}

#[test]
fn a_line_uncommented_under_select_or_exclude_is_read_and_quotes_are_dropped() {
    let text = "\
quality_profiles:
- trash_id: 'aa'   # a profile
  reset_unmatched_scores:
    enabled: true
    except:
      - Something
custom_format_groups:
  skip:
    - dd
  add:
    - trash_id: bb
      select:
        - \"cc\"
      exclude:
        # - ee
        - ff
    -
      trash_id: gg
";

    assert_eq!(
        read(text),
        Ok(Include {
            profiles: vec!["aa".to_owned()],
            added: vec![group("bb", &["cc"], &["ff"]), group("gg", &[], &[])],
            skipped: vec!["dd".to_owned()],
        })
    );
}

#[test]
fn an_empty_include_asks_for_nothing() {
    assert_eq!(read("# nothing\n\n"), Ok(Include::default()));
    assert_eq!(
        read("quality_profiles:\ncustom_format_groups:\n"),
        Ok(Include::default())
    );
}

#[test]
fn anything_the_reading_does_not_follow_is_refused_by_name() {
    let refused = [
        (
            "custom_formats:\n  - trash_ids:\n      - a\n",
            "custom_formats is not read",
        ),
        ("- a\n", "an include that is not a map is not read"),
        (
            "quality_profiles:\n  - trash_id: a\n    score_set: x\n",
            "a quality profile's score_set is not read",
        ),
        (
            "quality_profiles:\n  - name: mine\n",
            "a quality profile's name is not read",
        ),
        (
            "quality_profiles:\n  - reset_unmatched_scores:\n      enabled: true\n",
            "a quality profile without a trash_id is not read",
        ),
        (
            "custom_format_groups:\n  add:\n    - trash_id: a\n      select_all: true\n",
            "a custom format group's select_all is not read",
        ),
        (
            "custom_format_groups:\n  add:\n    - select: []\n",
            "\"[]\" is not read",
        ),
        (
            "custom_format_groups:\n  add:\n    - exclude:\n",
            "a custom format group without a trash_id is not read",
        ),
        (
            "custom_format_groups:\n  replace: true\n",
            "custom_format_groups' replace is not read",
        ),
        ("quality_profiles: x\n", "quality_profiles is not a list"),
        (
            "custom_format_groups:\n  - a\n",
            "custom_format_groups is not a map",
        ),
        (
            "quality_profiles:\n  - a\n",
            "a quality profile is not a map",
        ),
        (
            "quality_profiles:\n  - trash_id:\n      x: y\n",
            "trash_id is not a plain value",
        ),
        ("custom_format_groups:\n  skip: x\n", "skip is not a list"),
        ("  indented: x\nflat: y\n", "\"indented: x\" is not read"),
        ("flat: y\n    deeper: z\n", "\"deeper: z\" is not read"),
        ("just words\n", "\"just words\" is not read"),
        ("key: &anchor x\n", "\"&anchor x\" is not read"),
        ("key: !secret x\n", "\"!secret x\" is not read"),
    ];

    for (text, why) in refused {
        assert_eq!(read(text), Err(why.to_owned()), "{text}");
    }
}
