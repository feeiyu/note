//! Bounded local arithmetic with configuration-defined, compatible quantities.
//! Scalars stay scalar in products; only addition/subtraction promotes them to
//! the smallest unit of the participating rule. No intermediate rounding.
use settings::{OutputUnit, UnitRule};

#[derive(Clone, Copy, Debug)]
enum Kind<'a> {
    Number(f64),
    Unit {
        rule: usize,
        name: &'a str,
        scale: f64,
    },
    Symbol(char),
    Word,
    Label,
}

struct Token<'a> {
    kind: Kind<'a>,
    start: usize,
    end: usize,
}

fn unit<'a>(name: &'a str, rules: &[UnitRule]) -> Option<Kind<'a>> {
    rules.iter().enumerate().find_map(|(rule, config)| {
        if !config.enabled {
            return None;
        }
        config.units.get(name).map(|scale| Kind::Unit {
            rule,
            name,
            scale: *scale,
        })
    })
}

pub(super) fn starts_with_unit(suffix: impl Iterator<Item = char>, rules: &[UnitRule]) -> bool {
    let name: String = suffix
        .skip_while(|ch| ch.is_whitespace())
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .take(33)
        .collect();
    unit(&name, rules).is_some()
}

fn tokens<'a>(text: &'a str, rules: &[UnitRule]) -> Option<Vec<Token<'a>>> {
    // Keep malformed decimals and unknown identifiers whole: neither may be
    // retried as a shorter, valid arithmetic suffix.
    static TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[0-9.]+|[\p{Alphabetic}_][\p{Alphabetic}\p{Number}_]*|[^\s]").unwrap()
    });
    TOKEN
        .find_iter(text)
        .map(|token| {
            let word = token.as_str();
            let ch = word.chars().next()?;
            let kind = match ch {
                '0'..='9' | '.' => Kind::Number(word.parse().ok()?),
                ':' | '：' => Kind::Label,
                ch if "+-*/()=^%×÷−＝".contains(ch) => Kind::Symbol(ch),
                _ => unit(word, rules).unwrap_or(Kind::Word),
            };
            Some(Token {
                kind,
                start: token.start(),
                end: token.end(),
            })
        })
        .collect()
}

pub(super) fn prediction(line: &str, rules: &[UnitRule]) -> Option<String> {
    if line.chars().count() > 257 {
        return None;
    }
    let tokens = tokens(line, rules)?;
    let start = if let Some(index) = tokens
        .iter()
        .rposition(|token| matches!(token.kind, Kind::Word | Kind::Label))
    {
        let boundary = &tokens[index];
        let next = tokens.get(index + 1)?;
        if matches!(boundary.kind, Kind::Word) {
            // Never salvage a shorter expression after an unknown unit or a
            // malformed operand. Prose labels must have a separate boundary.
            if boundary.end == next.start {
                return None;
            }
            let preceding = tokens[..index]
                .iter()
                .rev()
                .take_while(|token| !matches!(token.kind, Kind::Word | Kind::Label));
            if preceding
                .into_iter()
                .any(|token| matches!(token.kind, Kind::Number(_) | Kind::Unit { .. }))
            {
                return None;
            }
        }
        index + 1
    } else {
        0
    };
    let tokens = &tokens[start..];
    if line[tokens.first()?.start..].trim().len() > 256 {
        return None;
    }
    let mut rule_index = None;
    let mut used = Vec::new();
    for token in tokens {
        if let Kind::Unit { rule, name, scale } = token.kind {
            if rule_index.is_some_and(|previous| previous != rule) {
                return None;
            }
            rule_index = Some(rule);
            used.push((name, scale));
        }
    }
    let rule = rule_index.map(|index| &rules[index]);
    let mut parser = Parser {
        tokens,
        offset: 0,
        operations: 0,
        minimum_scale: rule
            .and_then(UnitRule::smallest_unit)
            .map_or(1., |(_, scale)| scale),
    };
    let value = parser.sum()?;
    if parser.offset != tokens.len() || (parser.operations == 0 && rule.is_none()) {
        return None;
    }
    let result = if let Some(rule) = rule {
        let (number, suffix) = if value.quantity {
            let (name, scale) = match &rule.output_unit {
                OutputUnit::Fixed { unit } => (unit.as_str(), *rule.units.get(unit)?),
                OutputUnit::LargestInExpression => largest(used.into_iter())?,
                OutputUnit::SmallestInExpression => smallest(used.into_iter())?,
                OutputUnit::BestFit => {
                    let eligible = best_fit_units(rule, &used);
                    largest(
                        eligible
                            .iter()
                            .copied()
                            .filter(|(_, scale)| *scale <= value.number.abs()),
                    )
                    .or_else(|| smallest(eligible.into_iter()))?
                }
            };
            (value.number / scale, name)
        } else {
            (value.number, "")
        };
        if !number.is_finite() {
            return None;
        }
        format!("{}{suffix}", decimal(number, rule.max_decimal_places))
    } else {
        plain_number(value.number)
    };
    Some(format!(" = {result}"))
}

/// Prefer the sequences identified by the most specific explicitly used
/// symbols. MB identifies one sequence; shared B must not also activate MiB.
/// Mixed exclusive symbols enable both sequences; B alone enables both.
fn best_fit_units<'a>(rule: &'a UnitRule, used: &[(&'a str, f64)]) -> Vec<(&'a str, f64)> {
    if rule.unit_sequences.is_empty() {
        return rule
            .units
            .iter()
            .map(|(name, scale)| (name.as_str(), *scale))
            .collect();
    }
    let sequences = |name: &'a str| {
        rule.unit_sequences
            .iter()
            .filter(move |sequence| sequence.iter().any(|unit| unit == name))
    };
    let specificity = used
        .iter()
        .map(|(name, _)| sequences(name).count())
        .filter(|count| *count > 0)
        .min();
    let mut preferred = std::collections::BTreeSet::new();
    for (name, _) in used {
        let count = sequences(name).count();
        if count == 0 {
            // A configured symbol outside a sequence is its own family.
            preferred.insert(*name);
        } else if Some(count) == specificity {
            preferred.extend(sequences(name).flatten().map(String::as_str));
        }
    }
    rule.units
        .iter()
        .filter(|(name, _)| preferred.contains(name.as_str()))
        .map(|(name, scale)| (name.as_str(), *scale))
        .collect()
}

fn smallest<'a>(units: impl Iterator<Item = (&'a str, f64)>) -> Option<(&'a str, f64)> {
    units.min_by(|(an, av), (bn, bv)| av.total_cmp(bv).then(an.cmp(bn)))
}

fn largest<'a>(units: impl Iterator<Item = (&'a str, f64)>) -> Option<(&'a str, f64)> {
    // Equal-scale aliases always use the lexicographically first name.
    units.max_by(|(an, av), (bn, bv)| av.total_cmp(bv).then(bn.cmp(an)))
}

fn trim_decimal(text: String) -> String {
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    if text == "-0" { "0".into() } else { text }
}

fn decimal(value: f64, places: u8) -> String {
    let scale = 10f64.powi(i32::from(places));
    let scaled = value * scale;
    // Round halves away from zero, including a half displaced by ordinary
    // floating-point conversion noise (e.g. 1.005 * 100).
    let rounded = if scaled.is_finite() && scaled.abs() < (1u64 << 52) as f64 {
        let magnitude = scaled.abs();
        let half = (magnitude.fract() - 0.5).abs() <= magnitude * f64::EPSILON * 2.;
        let integer = if half {
            magnitude.floor() + 1.
        } else {
            magnitude.round()
        };
        integer.copysign(scaled) / scale
    } else {
        value
    };
    trim_decimal(format!(
        "{rounded:.precision$}",
        precision = usize::from(places)
    ))
}

fn plain_number(value: f64) -> String {
    // Preserve the existing pure-number presentation independently of rules.
    let exponent = if value == 0. {
        0
    } else {
        value.abs().log10().floor() as i32
    };
    if !(-6..15).contains(&exponent) {
        format!("{value:.14e}")
    } else {
        trim_decimal(format!(
            "{value:.precision$}",
            precision = (14 - exponent).max(0) as usize
        ))
    }
}

#[derive(Clone, Copy)]
struct Value {
    number: f64,
    quantity: bool,
}

impl Value {
    fn checked(number: f64, quantity: bool) -> Option<Self> {
        number.is_finite().then_some(Self { number, quantity })
    }
}

struct Parser<'a> {
    tokens: &'a [Token<'a>],
    offset: usize,
    operations: usize,
    minimum_scale: f64,
}

impl Parser<'_> {
    fn take(&mut self, symbol: char) -> bool {
        if matches!(self.tokens.get(self.offset).map(|token| token.kind), Some(Kind::Symbol(ch)) if ch == symbol)
        {
            self.offset += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Option<Value> {
        let mut value = self.product()?;
        loop {
            let sign = if self.take('+') {
                1.
            } else if self.take('-') {
                -1.
            } else {
                return Some(value);
            };
            let rhs = self.product()?;
            let quantity = value.quantity || rhs.quantity;
            let promote = |operand: Value| {
                operand.number
                    * if quantity && !operand.quantity {
                        self.minimum_scale
                    } else {
                        1.
                    }
            };
            value = Value::checked(promote(value) + sign * promote(rhs), quantity)?;
            self.operations += 1;
        }
    }

    fn product(&mut self) -> Option<Value> {
        let mut value = self.atom()?;
        loop {
            if self.take('*') {
                let rhs = self.atom()?;
                if value.quantity && rhs.quantity {
                    return None;
                }
                value = Value::checked(value.number * rhs.number, value.quantity || rhs.quantity)?;
            } else if self.take('/') {
                let rhs = self.atom()?;
                if rhs.number == 0. || (!value.quantity && rhs.quantity) {
                    return None;
                }
                value = Value::checked(value.number / rhs.number, value.quantity && !rhs.quantity)?;
            } else {
                return Some(value);
            }
            self.operations += 1;
        }
    }

    fn atom(&mut self) -> Option<Value> {
        if self.take('-') {
            let value = self.atom()?;
            return Value::checked(-value.number, value.quantity);
        }
        if self.take('+') {
            return self.atom();
        }
        if self.take('(') {
            let value = self.sum()?;
            return self.take(')').then_some(value);
        }
        let Kind::Number(number) = self.tokens.get(self.offset)?.kind else {
            return None;
        };
        self.offset += 1;
        if let Some(Kind::Unit { scale, .. }) = self.tokens.get(self.offset).map(|token| token.kind)
        {
            self.offset += 1;
            Value::checked(number * scale, true)
        } else {
            Value::checked(number, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decimal, prediction, starts_with_unit};
    use settings::{OutputUnit, UnitRule, default_unit_rules};

    #[test]
    fn builtin_time_and_disabled_rules_use_the_same_evaluator() {
        let mut rules = default_unit_rules();
        assert_eq!(prediction("1h + 30min", &rules).as_deref(), Some(" = 1.5h"));
        assert_eq!(prediction("1s + 500", &rules).as_deref(), Some(" = 1.5s"));
        rules[1].enabled = false;
        assert!(prediction("1h + 30min", &rules).is_none());
        assert!(prediction("90s", &rules).is_none());
        assert_eq!(prediction("12+4", &rules).as_deref(), Some(" = 16"));
        assert_eq!(prediction("9MB * 10", &rules).as_deref(), Some(" = 90MB"));
        rules[0].enabled = false;
        assert!(prediction("9MB * 10", &rules).is_none());
        let mut custom = rules[1].clone();
        custom.name = "custom duration".into();
        custom.builtin = None;
        custom.enabled = true;
        rules.push(custom);
        settings::validate_unit_rules(&rules).unwrap();
        assert_eq!(prediction("90s", &rules).as_deref(), Some(" = 1.5min"));
    }

    #[test]
    fn storage_uses_configured_decimal_and_binary_scales() {
        let rules = default_unit_rules();
        for (expression, expected) in [
            ("10MB + 1GB + 1024B + 1024", " = 1.01GB"),
            ("1024B", " = 1KiB"),
            ("102400B", " = 100KiB"),
            ("1024KB", " = 1.02MB"),
            ("1024KiB", " = 1MiB"),
            ("1GiB + 512MiB", " = 1.5GiB"),
            ("1GB + 1GiB", " = 1.93GiB"),
            ("-1024B", " = -1KiB"),
            ("1B - 1B", " = 0B"),
            ("0.001KB", " = 1B"),
            ("0.5B", " = 0.5B"),
            ("aa 1MB + 500KB", " = 1.5MB"),
            ("总计： 1024 B", " = 1KiB"),
            ("1GB / 1MB", " = 1000"),
            ("(1MiB + 1MiB) / 2", " = 1MiB"),
            ("2 * 512B", " = 1KiB"),
        ] {
            assert_eq!(
                prediction(expression, &rules).as_deref(),
                Some(expected),
                "{expression}"
            );
        }
    }

    #[test]
    fn best_fit_prefers_explicit_unit_sequences() {
        let mut rules = default_unit_rules();
        for (expression, expected) in [
            ("9MB * 10", " = 90MB"),
            ("9KB * 1024 * 10", " = 92.16MB"),
            ("9KB * 1000 * 10", " = 90MB"),
            ("9KiB * 1024 * 10", " = 90MiB"),
            ("9MB * 10 + 1B", " = 90MB"),
            ("1B + 9MB * 10", " = 90MB"),
            ("9MiB * 10 + 1B", " = 90MiB"),
            ("1B + 9MiB * 10", " = 90MiB"),
            ("1GB + 1GiB", " = 1.93GiB"),
            ("1GiB + 1GB", " = 1.93GiB"),
            ("1024B", " = 1KiB"),
            ("0MB", " = 0B"),
            ("-9MB * 10", " = -90MB"),
        ] {
            assert_eq!(
                prediction(expression, &rules).as_deref(),
                Some(expected),
                "{expression}"
            );
        }
        // Input and configuration order do not choose a different family.
        rules[0].unit_sequences.reverse();
        assert_eq!(
            prediction("9MB * 10 + 1B", &rules).as_deref(),
            Some(" = 90MB")
        );
        // Other output policies are not constrained by sequence membership.
        rules[0].output_unit = OutputUnit::Fixed { unit: "MiB".into() };
        assert_eq!(
            prediction("9MB * 10", &rules).as_deref(),
            Some(" = 85.83MiB")
        );
        rules[0].output_unit = OutputUnit::BestFit;
        rules[0].unit_sequences.clear();
        assert_eq!(
            prediction("9MB * 10", &rules).as_deref(),
            Some(" = 85.83MiB")
        );
    }

    #[test]
    fn custom_sequences_control_best_fit_without_storage_special_cases() {
        let rule = UnitRule {
            name: "energy".into(),
            builtin: None,
            enabled: true,
            units: [
                ("J", 1.),
                ("kJ", 1000.),
                ("cal", 4.184),
                ("kcal", 4184.),
                ("tick", 2.),
            ]
            .into_iter()
            .map(|(name, factor)| (name.into(), factor))
            .collect(),
            unit_sequences: vec![
                vec!["J".into(), "kJ".into()],
                vec!["cal".into(), "kcal".into()],
            ],
            output_unit: OutputUnit::BestFit,
            max_decimal_places: 2,
        };
        for (expression, expected) in [
            ("9J * 1000", " = 9kJ"),
            ("9cal * 1000", " = 9kcal"),
            ("0.1cal", " = 0.1cal"),
            ("0cal", " = 0cal"),
            ("1kcal / 1000", " = 1cal"),
            ("1tick * 1000", " = 1000tick"),
        ] {
            assert_eq!(
                prediction(expression, std::slice::from_ref(&rule)).as_deref(),
                Some(expected),
                "{expression}"
            );
        }
    }

    #[test]
    fn all_output_modes_and_decimal_limits() {
        let mut rules = default_unit_rules();
        for (mode, expected) in [
            (OutputUnit::BestFit, " = 1.01GB"),
            (OutputUnit::LargestInExpression, " = 1.01GB"),
            (OutputUnit::SmallestInExpression, " = 1010002048B"),
            (OutputUnit::Fixed { unit: "MB".into() }, " = 1010MB"),
        ] {
            rules[0].output_unit = mode;
            assert_eq!(
                prediction("10MB + 1GB + 1024B + 1024", &rules).as_deref(),
                Some(expected)
            );
        }
        rules[0].output_unit = OutputUnit::Fixed { unit: "GB".into() };
        rules[0].max_decimal_places = 8;
        assert_eq!(
            prediction("10MB + 1GB + 1024B + 1024", &rules).as_deref(),
            Some(" = 1.01000205GB")
        );
        rules[0].max_decimal_places = 2;
        assert_eq!(prediction("1GB / 3 * 3", &rules).as_deref(), Some(" = 1GB"));
        rules[0].max_decimal_places = 0;
        assert_eq!(prediction("1.5GB", &rules).as_deref(), Some(" = 2GB"));
        assert_eq!(prediction("-1.5GB", &rules).as_deref(), Some(" = -2GB"));
        assert_eq!(decimal(1.005, 2), "1.01");
        assert_eq!(decimal(-1.005, 2), "-1.01");
        assert_eq!(decimal(-0.001, 2), "0");
        assert_eq!(decimal(1.5, 2), "1.5");
        // Unitless addends do not count as explicitly occurring units.
        rules[0].output_unit = OutputUnit::SmallestInExpression;
        rules[0].max_decimal_places = 4;
        assert_eq!(
            prediction("1MB + 500000", &rules).as_deref(),
            Some(" = 1.5MB")
        );
    }

    #[test]
    fn generic_rules_and_smallest_unit_promotion() {
        let length = UnitRule {
            name: "length".into(),
            builtin: None,
            enabled: true,
            units: [("cm", 0.01), ("m", 1.), ("km", 1000.)]
                .into_iter()
                .map(|(name, scale)| (name.into(), scale))
                .collect(),
            unit_sequences: Vec::new(),
            output_unit: OutputUnit::BestFit,
            max_decimal_places: 2,
        };
        let mut rules = vec![default_unit_rules().remove(0), length];
        for (expression, expected) in [
            ("1m + 25", " = 1.25m"),
            ("25 + 1m", " = 1.25m"),
            ("1m - (10 + 15)", " = 75cm"),
            ("(1m + 25) * 2", " = 2.5m"),
            ("1m / 25cm", " = 4"),
            ("1m / 3m", " = 0.33"),
            ("1m * (1m / 1m)", " = 1m"),
        ] {
            assert_eq!(
                prediction(expression, &rules).as_deref(),
                Some(expected),
                "{expression}"
            );
        }
        rules[0].units.remove("B");
        rules[0].output_unit = OutputUnit::Fixed { unit: "KB".into() };
        assert_eq!(
            prediction("1GB + 1024", &rules).as_deref(),
            Some(" = 1001024KB")
        );
        rules[1].units = [("毫米".into(), 1.), ("米".into(), 1000.)]
            .into_iter()
            .collect();
        assert_eq!(prediction("1米 + 500", &rules).as_deref(), Some(" = 1.5米"));
        assert_eq!(prediction("12+4", &[]).as_deref(), Some(" = 16"));
        assert!(prediction("1MB+1KB", &[]).is_none());
    }

    #[test]
    fn invalid_quantities_never_fall_back_to_a_shorter_expression() {
        let mut rules = default_unit_rules();
        rules.push(UnitRule {
            name: "length".into(),
            builtin: None,
            enabled: true,
            units: [("m".into(), 1.)].into_iter().collect(),
            unit_sequences: Vec::new(),
            output_unit: OutputUnit::BestFit,
            max_decimal_places: 2,
        });
        for expression in [
            "1GB + 1m",
            "1GB / 1m",
            "1GB * 1MB",
            "2 / 1GB",
            "1GB / 0",
            "1GB / (1MB - 1MB)",
            "1XYZ + 2GB",
            "1 XYZ + 2GB",
            "1GB + unknown + 2GB",
            "10mb",
            "10MB +",
            "(1GB+2MB",
            "1GB + 1GB = 2GB",
            "10MB ^ 2",
            "10MB % 2",
            "10MB 20MB",
            "abc12+4",
            "https://12+4",
            "2(3+4)",
            "1.2.3GB",
        ] {
            assert_eq!(prediction(expression, &rules), None, "{expression}");
        }
        assert!(
            prediction(
                &format!(
                    "{}GB * 999999999999999999999999999999999999999999999999999999999999999999",
                    "9".repeat(230)
                ),
                &rules
            )
            .is_none()
        );
        assert!(starts_with_unit(" \t MiB + 20".chars(), &rules));
        assert!(!starts_with_unit(" ordinary prose".chars(), &rules));
    }
}
