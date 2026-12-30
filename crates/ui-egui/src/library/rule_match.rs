//! How a filter rule compares a field with its value.

use serde::{Deserialize, Serialize};

/// How a filter rule compares an entry's field with the rule's value, ignoring case, as the reference's third rule menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleMatch {
    /// The field holds the value.
    #[default]
    Contains,
    /// The field does not hold the value.
    DoesNotContain,
    /// The field is the value.
    Equal,
    /// The field is not the value.
    NotEqual,
    /// The field starts with the value.
    StartsWith,
}

impl RuleMatch {
    /// Every comparison, in the order the rule menu lists them.
    pub const ALL: [RuleMatch; 5] = [RuleMatch::Contains, RuleMatch::DoesNotContain, RuleMatch::Equal, RuleMatch::NotEqual, RuleMatch::StartsWith];

    /// The menu label.
    pub fn label(self) -> &'static str {
        match self {
            RuleMatch::Contains => "Contains",
            RuleMatch::DoesNotContain => "Does not contain",
            RuleMatch::Equal => "Equal",
            RuleMatch::NotEqual => "Not Equal",
            RuleMatch::StartsWith => "Starts with",
        }
    }

    /// Whether `field` passes against `value`, both already in lower case.
    pub fn passes(self, field: &str, value: &str) -> bool {
        match self {
            RuleMatch::Contains => field.contains(value),
            RuleMatch::DoesNotContain => !field.contains(value),
            RuleMatch::Equal => field == value,
            RuleMatch::NotEqual => field != value,
            RuleMatch::StartsWith => field.starts_with(value),
        }
    }
}
