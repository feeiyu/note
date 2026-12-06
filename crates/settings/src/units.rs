//! Unit conversion is data, not an evaluator special case.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnitRule {
    pub name: String,
    #[serde(default)]
    pub builtin: Option<BuiltinUnitRule>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// Relative scales; the smallest configured scale defines unitless addends.
    pub units: BTreeMap<String, f64>,
    /// Compatible output families. Shared units (such as B) can occur in more
    /// than one sequence. An empty list treats all units as one sequence.
    #[serde(default)]
    pub unit_sequences: Vec<Vec<String>>,
    #[serde(default)]
    pub output_unit: OutputUnit,
    #[serde(default = "default_decimal_places")]
    pub max_decimal_places: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinUnitRule {
    Storage,
    Time,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutputUnit {
    Fixed {
        unit: String,
    },
    LargestInExpression,
    SmallestInExpression,
    #[default]
    BestFit,
}

fn default_decimal_places() -> u8 {
    2
}

pub fn default_unit_rules() -> Vec<UnitRule> {
    vec![
        UnitRule {
            name: "storage".into(),
            builtin: Some(BuiltinUnitRule::Storage),
            enabled: true,
            units: [
                ("B", 1.),
                ("KB", 1_000.),
                ("MB", 1_000_000.),
                ("GB", 1_000_000_000.),
                ("KiB", 1_024.),
                ("MiB", 1_048_576.),
                ("GiB", 1_073_741_824.),
            ]
            .into_iter()
            .map(|(name, scale)| (name.into(), scale))
            .collect(),
            unit_sequences: [["B", "KB", "MB", "GB"], ["B", "KiB", "MiB", "GiB"]]
                .into_iter()
                .map(|sequence| sequence.into_iter().map(str::to_owned).collect())
                .collect(),
            output_unit: OutputUnit::default(),
            max_decimal_places: default_decimal_places(),
        },
        UnitRule {
            name: "time".into(),
            builtin: Some(BuiltinUnitRule::Time),
            enabled: true,
            units: [
                ("ms", 1.),
                ("s", 1000.),
                ("min", 60000.),
                ("h", 3600000.),
                ("d", 86400000.),
            ]
            .into_iter()
            .map(|(name, scale)| (name.into(), scale))
            .collect(),
            unit_sequences: vec![
                ["ms", "s", "min", "h", "d"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            ],
            output_unit: OutputUnit::default(),
            max_decimal_places: default_decimal_places(),
        },
    ]
}

impl UnitRule {
    /// Scale first, then name: aliases with equal scales have a stable order.
    pub fn smallest_unit(&self) -> Option<(&str, f64)> {
        self.units
            .iter()
            .min_by(|(an, av), (bn, bv)| av.total_cmp(bv).then(an.cmp(bn)))
            .map(|(name, scale)| (name.as_str(), *scale))
    }
}

pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<UnitRule>, D::Error> {
    // Adopt legacy presets without losing output preferences. Preserve custom
    // definitions; a conflicting newly introduced builtin starts disabled.
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let explicitly_empty = values.is_empty();
    let presets = default_unit_rules();
    let mut rules = Vec::with_capacity(values.len());
    for value in values {
        let has_sequences = value.get("unit_sequences").is_some();
        let legacy = value.get("builtin").is_none();
        let mut rule: UnitRule = serde_json::from_value(value).map_err(serde::de::Error::custom)?;
        for preset in &presets {
            let legacy_name = rule.name == preset.name
                || (preset.builtin == Some(BuiltinUnitRule::Time)
                    && matches!(rule.name.as_str(), "Time" | "时间"));
            if legacy && legacy_name && rule.units == preset.units {
                rule.builtin = preset.builtin;
                rule.name = preset.name.clone();
                rule.unit_sequences = preset.unit_sequences.clone();
            } else if !has_sequences && rule.builtin == preset.builtin && rule.builtin.is_some() {
                rule.unit_sequences = preset.unit_sequences.clone();
            }
        }
        rules.push(rule);
    }
    for mut preset in presets {
        if rules.iter().any(|rule| rule.builtin == preset.builtin) {
            continue;
        }
        if let Some(index) = rules.iter().position(|rule| rule.name == preset.name) {
            let mut suffix = 1;
            loop {
                let name = format!("{} ({suffix})", preset.name);
                if !rules.iter().any(|rule| rule.name == name) {
                    rules[index].name = name;
                    break;
                }
                suffix += 1;
            }
        }
        preset.enabled = !explicitly_empty
            && !rules.iter().filter(|rule| rule.enabled).any(|rule| {
                rule.units
                    .keys()
                    .any(|unit| preset.units.contains_key(unit))
            });
        rules.push(preset);
    }
    validate(&rules).map_err(serde::de::Error::custom)?;
    Ok(rules)
}

pub fn validate(rules: &[UnitRule]) -> Result<(), String> {
    let presets = default_unit_rules();
    let mut names = BTreeSet::new();
    let mut symbols = BTreeSet::new();
    let mut builtins = BTreeSet::new();
    for rule in rules {
        if let Some(kind) = rule.builtin {
            let canonical = presets.iter().find(|r| r.builtin == Some(kind)).unwrap();
            if !builtins.insert(kind)
                || rule.name != canonical.name
                || rule.units != canonical.units
                || rule.unit_sequences != canonical.unit_sequences
            {
                return Err(i18n::t!("validation.unit_builtin_locked").into());
            }
        }
        if rule.name.trim().is_empty() || !names.insert(&rule.name) {
            return Err(i18n::t!("validation.unit_rule_names").into());
        }
        if rule.units.is_empty() {
            return Err(i18n::t!("validation.unit_rule_empty", rule = rule.name));
        }
        for (unit, scale) in &rule.units {
            // Alphabetic symbols keep unit names distinct from arithmetic and
            // numbers. Unicode letters allow custom units such as 米 and µs.
            let error =
                if unit.is_empty() || unit.len() > 32 || !unit.chars().all(char::is_alphabetic) {
                    Some("validation.unit_symbol")
                } else if rule.enabled && !symbols.insert(unit) {
                    Some("validation.unit_duplicate")
                } else if !scale.is_finite() || *scale <= 0. {
                    Some("validation.unit_scale")
                } else {
                    None
                };
            if let Some(key) = error {
                return Err(i18n::t!(key, rule = rule.name, unit = unit));
            }
        }
        let mut sequences = BTreeSet::new();
        for sequence in &rule.unit_sequences {
            let members: BTreeSet<_> = sequence.iter().collect();
            if members.is_empty()
                || members.len() != sequence.len()
                || members.iter().any(|unit| !rule.units.contains_key(*unit))
                || !sequences.insert(members)
            {
                return Err(i18n::t!("validation.unit_sequence", rule = rule.name));
            }
        }
        if let OutputUnit::Fixed { unit } = &rule.output_unit
            && !rule.units.contains_key(unit)
        {
            return Err(i18n::t!(
                "validation.unit_output",
                rule = rule.name,
                unit = unit
            ));
        }
        if rule.max_decimal_places > 15 {
            return Err(i18n::t!(
                "validation.range",
                key = format!("unit_rules.{}.max_decimal_places", rule.name),
                min = 0,
                max = 15
            ));
        }
    }
    if builtins.len() != presets.len() {
        return Err(i18n::t!("validation.unit_builtin_locked").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    #[test]
    fn defaults_and_output_modes_round_trip() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.unit_rules, default_unit_rules());
        assert_eq!(defaults.unit_rules[0].smallest_unit(), Some(("B", 1.)));
        assert_eq!(defaults.unit_rules[0].units["GB"], 1_000_000_000.);
        assert_eq!(defaults.unit_rules[0].units["GiB"], 1_073_741_824.);
        for mode in [
            OutputUnit::Fixed { unit: "MB".into() },
            OutputUnit::LargestInExpression,
            OutputUnit::SmallestInExpression,
            OutputUnit::BestFit,
        ] {
            let mut settings = defaults.clone();
            settings.unit_rules[0].output_unit = mode;
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(restored, settings);
        }
        let empty: Settings = serde_json::from_str(r#"{"unit_rules":[]}"#).unwrap();
        assert_eq!(empty.unit_rules.len(), 2);
        assert!(
            empty
                .unit_rules
                .iter()
                .all(|rule| !rule.enabled && rule.builtin.is_some())
        );
        let custom: Settings =
            serde_json::from_str(r#"{"unit_rules":[{"name":"length","units":{"cm":0.01,"m":1}}]}"#)
                .unwrap();
        assert_eq!(custom.unit_rules[0].max_decimal_places, 2);
        assert_eq!(custom.unit_rules[0].output_unit, OutputUnit::BestFit);
        assert_eq!(custom.unit_rules[0].smallest_unit(), Some(("cm", 0.01)));
    }

    #[gpui::test]
    fn legacy_preset_gains_sequences_without_changing_custom_rules(cx: &mut gpui::TestAppContext) {
        let mut legacy = serde_json::to_value(Settings::default()).unwrap();
        legacy["unit_rules"].as_array_mut().unwrap().remove(1);
        legacy["unit_rules"][0]
            .as_object_mut()
            .unwrap()
            .remove("builtin");
        legacy["unit_rules"][0]
            .as_object_mut()
            .unwrap()
            .remove("unit_sequences");
        legacy["unit_rules"][0]["max_decimal_places"] = 5.into();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, serde_json::to_string(&legacy).unwrap()).unwrap();
        cx.update(|cx| {
            theme::init(cx);
            crate::init_at(path.clone(), cx);
            assert_eq!(
                crate::get(cx).unit_rules[0].unit_sequences,
                default_unit_rules()[0].unit_sequences
            );
            assert_eq!(crate::get(cx).unit_rules[0].max_decimal_places, 5);
            crate::update(cx, |s| s.tab_size = 2);
            let saved: Settings =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(saved.unit_rules, crate::get(cx).unit_rules);
        });
        legacy["unit_rules"][0]["unit_sequences"] = serde_json::json!([]);
        let explicit: Settings = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(
            explicit.unit_rules[0].unit_sequences,
            default_unit_rules()[0].unit_sequences
        );
        assert!(
            explicit
                .unit_rules
                .iter()
                .any(|rule| rule.builtin == Some(BuiltinUnitRule::Time))
        );
        legacy["unit_rules"][0]
            .as_object_mut()
            .unwrap()
            .remove("unit_sequences");
        legacy["unit_rules"][0]["units"]["KB"] = 2000.into();
        let custom: Settings = serde_json::from_value(legacy).unwrap();
        assert!(custom.unit_rules[0].unit_sequences.is_empty());
        assert!(custom.unit_rules[0].builtin.is_none());
        assert_eq!(custom.unit_rules[0].units["KB"], 2000.);
        assert!(
            !custom
                .unit_rules
                .iter()
                .find(|rule| rule.builtin == Some(BuiltinUnitRule::Storage))
                .unwrap()
                .enabled
        );
    }

    #[gpui::test]
    fn builtin_definitions_are_locked_but_preferences_and_enabled_are_persistent(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            crate::init_at(path.clone(), cx);
            for index in 0..default_unit_rules().len() {
                let before = crate::get(cx).clone();
                crate::update(cx, |s| {
                    s.unit_rules.remove(index);
                });
                assert!(crate::error(cx).is_some());
                assert_eq!(crate::get(cx), &before);
                crate::update(cx, |s| s.unit_rules[index].name.push('x'));
                assert!(crate::error(cx).is_some());
                assert_eq!(crate::get(cx), &before);
                crate::update(cx, |s| s.unit_rules[index].builtin = None);
                assert!(crate::error(cx).is_some());
                assert_eq!(crate::get(cx), &before);
                crate::update(cx, |s| {
                    s.unit_rules[index].units.insert("invalid".into(), 123.);
                });
                assert!(crate::error(cx).is_some());
                assert_eq!(crate::get(cx), &before);
                crate::update(cx, |s| {
                    s.unit_rules[index].enabled = false;
                    s.unit_rules[index].max_decimal_places = 5;
                    s.unit_rules[index].output_unit = OutputUnit::SmallestInExpression;
                });
                assert!(crate::error(cx).is_none());
            }
            let saved = std::fs::read_to_string(&path).unwrap();
            crate::update(cx, |s| s.unit_rules.clear());
            assert!(crate::error(cx).is_some());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
            crate::init_at(path.clone(), cx);
            assert_eq!(crate::get(cx).unit_rules.len(), 2);
            assert!(crate::get(cx).unit_rules.iter().all(|rule| !rule.enabled
                && rule.max_decimal_places == 5
                && rule.output_unit == OutputUnit::SmallestInExpression));
        });
    }

    #[test]
    fn legacy_named_time_rule_is_adopted_without_duplicates() {
        let mut legacy = serde_json::to_value(Settings::default()).unwrap();
        for rule in legacy["unit_rules"].as_array_mut().unwrap() {
            rule.as_object_mut().unwrap().remove("builtin");
        }
        legacy["unit_rules"][1]["name"] = "时间".into();
        legacy["unit_rules"][1]["max_decimal_places"] = 4.into();
        let migrated: Settings = serde_json::from_value(legacy).unwrap();
        assert_eq!(migrated.unit_rules.len(), 2);
        assert_eq!(migrated.unit_rules[1].builtin, Some(BuiltinUnitRule::Time));
        assert_eq!(migrated.unit_rules[1].name, "time");
        assert_eq!(migrated.unit_rules[1].max_decimal_places, 4);
    }

    #[gpui::test]
    fn invalid_rules_never_publish_or_overwrite(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            crate::init_at(path.clone(), cx);
            crate::update(cx, |s| s.unit_rules[0].max_decimal_places = 4);
            let saved = crate::get(cx).clone();
            let contents = std::fs::read_to_string(&path).unwrap();
            for edit in [
                |s: &mut Settings| {
                    s.unit_rules[0].units.insert("B".into(), 0.);
                },
                |s: &mut Settings| {
                    s.unit_rules[0].units.insert("B".into(), -1.);
                },
                |s: &mut Settings| {
                    s.unit_rules[0].units.insert("B".into(), f64::INFINITY);
                },
                |s: &mut Settings| {
                    s.unit_rules[0].units.insert("B/s".into(), 1.);
                },
                |s: &mut Settings| s.unit_rules[0].units.clear(),
                |s: &mut Settings| s.unit_rules[0].max_decimal_places = 16,
                |s: &mut Settings| s.unit_rules[0].unit_sequences.push(Vec::new()),
                |s: &mut Settings| s.unit_rules[0].unit_sequences.push(vec!["TB".into()]),
                |s: &mut Settings| {
                    s.unit_rules[0]
                        .unit_sequences
                        .push(vec!["MB".into(), "MB".into()])
                },
                |s: &mut Settings| {
                    let mut duplicate = s.unit_rules[0].unit_sequences[0].clone();
                    duplicate.reverse();
                    s.unit_rules[0].unit_sequences.push(duplicate);
                },
                |s: &mut Settings| {
                    s.unit_rules[0].output_unit = OutputUnit::Fixed { unit: "TB".into() }
                },
                |s: &mut Settings| s.unit_rules.push(s.unit_rules[0].clone()),
                |s: &mut Settings| {
                    let mut rule = s.unit_rules[0].clone();
                    rule.name = "other".into();
                    s.unit_rules.push(rule);
                },
            ] {
                let mut invalid = saved.clone();
                edit(&mut invalid);
                assert!(validate(&invalid.unit_rules).is_err());
                if invalid.unit_rules[0].units.values().all(|v| v.is_finite()) {
                    let json = serde_json::to_string(&invalid).unwrap();
                    assert!(serde_json::from_str::<Settings>(&json).is_err());
                }
                crate::update(cx, edit);
                assert!(crate::error(cx).is_some());
                assert_eq!(crate::get(cx), &saved);
                assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
            }
            // A malformed externally edited file is preserved as well.
            std::fs::write(&path, r#"{"unit_rules":[{"name":"bad","units":{}}]}"#).unwrap();
            crate::update(cx, |s| s.tab_size = 2);
            assert_eq!(crate::get(cx), &saved);
            assert!(std::fs::read_to_string(&path).unwrap().contains("\"bad\""));
        });
    }
}
