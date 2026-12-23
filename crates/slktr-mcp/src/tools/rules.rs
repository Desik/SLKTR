//! Smart Crate rules as arguments: the stored format, decoded strictly and validated.

use super::ToolError;
use serde::Deserialize;
use serde_json::Value;
use slktr_core::smart_crate::{SmartCrateRule, TextMatchOp};
use slktr_core::track_meta::MusicalKey;

/// [`SmartCrateRule`] ignores unknown members; a misspelt one here must not be dropped silently.
#[derive(Deserialize)]
#[serde(tag = "field", rename_all = "snake_case", deny_unknown_fields)]
enum Rule {
    Bpm {
        min: Option<f64>,
        max: Option<f64>,
        #[serde(default)]
        half_double: bool,
    },
    Key {
        key: String,
        #[serde(default)]
        harmonic: bool,
    },
    Genre {
        #[serde(default)]
        op: TextMatchOp,
        value: String,
    },
    RiddimTag {
        #[serde(default)]
        op: TextMatchOp,
        value: String,
    },
}

fn validate(rule: Rule) -> Result<SmartCrateRule, String> {
    let text = |value: String| {
        if value.trim().is_empty() {
            Err("`value` must not be blank".to_owned())
        } else {
            Ok(value)
        }
    };
    Ok(match rule {
        Rule::Bpm {
            min,
            max,
            half_double,
        } => {
            if min.is_none() && max.is_none() {
                return Err("a bpm rule needs `min`, `max` or both".into());
            }
            if [min, max]
                .into_iter()
                .flatten()
                .any(|bpm| !bpm.is_finite() || bpm <= 0.0)
            {
                return Err("`min` and `max` must be positive numbers".into());
            }
            if min.zip(max).is_some_and(|(min, max)| min > max) {
                return Err("`min` is above `max`".into());
            }
            SmartCrateRule::Bpm {
                min,
                max,
                half_double,
            }
        }
        Rule::Key { key, harmonic } => {
            if MusicalKey::parse(&key).is_none() {
                return Err(format!("unknown key \"{key}\"; use Am, 8A or 1m notation"));
            }
            SmartCrateRule::Key { key, harmonic }
        }
        Rule::Genre { op, value } => SmartCrateRule::Genre {
            op,
            value: text(value)?,
        },
        Rule::RiddimTag { op, value } => SmartCrateRule::RiddimTag {
            op,
            value: text(value)?,
        },
    })
}

pub fn parse(rules: Vec<Value>) -> Result<Vec<SmartCrateRule>, ToolError> {
    rules
        .into_iter()
        .enumerate()
        .map(|(index, rule)| {
            serde_json::from_value(rule)
                .map_err(|error| error.to_string())
                .and_then(validate)
                .map_err(|error| ToolError::InvalidParams(format!("rules[{index}]: {error}")))
        })
        .collect()
}
