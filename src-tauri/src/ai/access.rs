//! How much of a connection may leave the machine (AC-12). A saved local
//! connection keeps its level on the saved record; unset follows the label,
//! so relabeling moves the default. A connection that isn't saved always
//! follows the label.

use super::settings::AiAccess;

pub fn is_production(env_label: Option<&str>) -> bool {
    env_label.is_some_and(|l| l.eq_ignore_ascii_case("production"))
}

/// Unset access follows the label: Production sends the schema only.
pub fn label_default(env_label: Option<&str>) -> AiAccess {
    if is_production(env_label) {
        AiAccess::Schema
    } else {
        AiAccess::SchemaResults
    }
}

pub fn effective(stored: Option<AiAccess>, env_label: Option<&str>) -> AiAccess {
    stored.unwrap_or_else(|| label_default(env_label))
}

/// Raising a Production connection to Schema and results needs the named
/// confirm once, at the moment it is raised.
pub fn needs_production_ack(current: AiAccess, next: AiAccess, env_label: Option<&str>) -> bool {
    is_production(env_label)
        && next == AiAccess::SchemaResults
        && current != AiAccess::SchemaResults
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_follows_the_label() {
        assert_eq!(effective(None, Some("Production")), AiAccess::Schema);
        assert_eq!(effective(None, Some("production")), AiAccess::Schema);
        assert_eq!(effective(None, Some("Staging")), AiAccess::SchemaResults);
        assert_eq!(effective(None, None), AiAccess::SchemaResults);
    }

    #[test]
    fn a_saved_level_wins_over_the_label() {
        assert_eq!(effective(Some(AiAccess::Off), None), AiAccess::Off);
        assert_eq!(
            effective(Some(AiAccess::SchemaResults), Some("Production")),
            AiAccess::SchemaResults
        );
    }

    #[test]
    fn only_raising_production_to_results_asks() {
        let prod = Some("Production");
        assert!(needs_production_ack(
            AiAccess::Schema,
            AiAccess::SchemaResults,
            prod
        ));
        assert!(needs_production_ack(
            AiAccess::Off,
            AiAccess::SchemaResults,
            prod
        ));
        assert!(!needs_production_ack(
            AiAccess::SchemaResults,
            AiAccess::SchemaResults,
            prod
        ));
        assert!(!needs_production_ack(
            AiAccess::SchemaResults,
            AiAccess::Schema,
            prod
        ));
        assert!(!needs_production_ack(
            AiAccess::Schema,
            AiAccess::SchemaResults,
            Some("Dev")
        ));
    }
}
