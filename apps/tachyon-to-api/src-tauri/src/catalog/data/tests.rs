use super::*;

fn data(revision: u64, models: &[(&str, Entry)]) -> ModelData {
    ModelData {
        format: FORMAT,
        revision,
        updated: String::new(),
        default_capacity: 1_000_000,
        models: models.iter().map(|(m, e)| (m.to_string(), e.clone())).collect(),
    }
}

fn capacity(bytes: usize) -> Entry {
    Entry { capacity: Some(bytes), ..Entry::default() }
}

#[ignore = "needs the measured model data the open-source edition leaves out"]
#[test]
fn the_built_in_file_parses_and_has_the_measured_models() {
    let data = builtin();
    assert_eq!(data.format, FORMAT);
    let catalog = Catalog::new(data, false, BTreeMap::new());
    assert_eq!(catalog.capacity("CLAUDE_OPUS_5_5"), Capacity { bytes: 2_200_000, source: Source::Builtin });
    assert_eq!(catalog.capacity("SOME_NEW_MODEL"), Capacity { bytes: 1_780_000, source: Source::Default });
    assert_eq!(catalog.efforts("GEMINI_4_ARGON"), ["LIGHT", "MEDIUM", "MAX"]);
    assert_eq!(catalog.efforts("GPT_5_5"), ["LIGHT", "MEDIUM", "HIGH", "MAX"]);
    assert!(catalog.efforts("GPT_4_OMNI").is_empty());
    assert_eq!(catalog.efforts("CLAUDE_OPUS_5_5"), EFFORTS);
    assert!(!catalog.usable("GPT_O4_MINI") && catalog.usable("GPT_6_LUNA"));
}

#[test]
fn user_values_win_then_the_newest_file() {
    let mut catalog = Catalog::new(data(5, &[("A", capacity(300_000))]), false, BTreeMap::new());
    assert!(!catalog.adopt(data(5, &[("A", capacity(999_000))]))); // not newer
    assert!(!catalog.adopt(data(4, &[])));
    assert_eq!(catalog.capacity("A"), Capacity { bytes: 300_000, source: Source::Builtin });
    assert!(catalog.adopt(data(6, &[("A", capacity(400_000))])));
    assert_eq!(catalog.capacity("A"), Capacity { bytes: 400_000, source: Source::Remote });
    assert_eq!(catalog.capacity("B").source, Source::Default);

    catalog.overrides.insert("A".into(), 250_000);
    assert_eq!(catalog.capacity("A"), Capacity { bytes: 250_000, source: Source::Override });
    assert_eq!(catalog.file_capacity("A"), Capacity { bytes: 400_000, source: Source::Remote });
}

#[test]
fn bad_copies_are_refused() {
    let good = r#"{"format": 1, "revision": 2, "default_capacity": 1000000, "models": {"A": {"capacity": 50000, "efforts": ["light", "SUPER"], "extra": 1}}, "later": true}"#;
    let data = ModelData::parse(good).unwrap();
    let catalog = Catalog::new(data, true, BTreeMap::new());
    assert_eq!(catalog.efforts("A"), ["LIGHT"]); // unknown tiers and fields are ignored
    for bad in [
        r#"{"format": 2, "revision": 2, "default_capacity": 1000000}"#,
        r#"{"format": 1, "revision": 2, "default_capacity": 5}"#,
        r#"{"format": 1, "revision": 2, "default_capacity": 1000000, "models": {"A": {"capacity": 0}}}"#,
        r#"{"format": 1, "default_capacity": 1000000}"#,
        "<html>",
    ] {
        assert!(ModelData::parse(bad).is_err(), "{bad}");
    }
}
