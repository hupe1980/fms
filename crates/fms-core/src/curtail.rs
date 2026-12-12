//! The curtailment rule: how a reduction's depth is shared among the SteuVE drawn on.
//!
//! Kalai–Smorodinsky: between a *fallback* (the Mindestleistung of BK6-22-300 Anlage 1
//! Ziff. 4.5, fixed by law) and a *utopia* (the operator's choice), every SteuVE keeps the same
//! share `λ = 1 − α` of its gap: `allowed = fallback + λ · (utopia − fallback)` (Shilov, Matt,
//! Bolognani, arXiv:2612.08945).
//!
//! * [`Utopia::Installed`]: the installed power. A household drawing little is cut only once
//!   the share reaches its draw. The default.
//! * [`Utopia::Demand`]: the current unconstrained demand. Everyone gives up the same share of
//!   what they draw.

use serde::{Deserialize, Serialize};

/// The allocation rule. One exists; naming it makes a limit explainable against it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    /// The same share `λ` of the gap from fallback to utopia for everyone.
    #[default]
    KalaiSmorodinsky,
}

/// The lower reference point. The Mindestleistung is the only one § 14a allows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fallback {
    /// BK6-22-300 Anlage 1 Ziff. 4.5.
    #[default]
    Mindestleistung,
}

impl<'de> Deserialize<'de> for Fallback {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let s = String::deserialize(de)?;
        if s == "mindestleistung" {
            Ok(Fallback::Mindestleistung)
        } else {
            Err(serde::de::Error::custom(format!(
                "fallback {s:?}: a § 14a reduction never goes below the Mindestleistung (BK6-22-300 Anlage 1 Ziff. 4.5); the only fallback is \"mindestleistung\""
            )))
        }
    }
}

/// The upper reference point: what each SteuVE would claim without sharing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Utopia {
    /// The installed SteuVE power.
    #[default]
    Installed,
    /// The current unconstrained SteuVE demand, as estimated.
    Demand,
}

/// The operator's curtailment rule, versioned so every limit names the edition it followed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curtailment {
    /// The rule.
    #[serde(default)]
    pub rule: Rule,
    /// The access right.
    #[serde(default)]
    pub fallback: Fallback,
    /// The claim.
    pub utopia: Utopia,
    /// The operator's edition of this configuration, e.g. `2026-12-12`.
    pub version: String,
}

impl Default for Curtailment {
    fn default() -> Self {
        Curtailment { rule: Rule::KalaiSmorodinsky, fallback: Fallback::Mindestleistung, utopia: Utopia::Installed, version: "fms".into() }
    }
}

impl Curtailment {
    /// Check the configuration.
    ///
    /// # Errors
    /// An empty or overlong version, or one with characters other than letters, digits and `.-_`.
    pub fn validate(&self) -> Result<(), String> {
        let v = &self.version;
        if v.is_empty() || v.len() > 64 || !v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
            return Err(format!("curtailment version {v:?} must be 1–64 letters, digits, '.', '-' or '_'"));
        }
        Ok(())
    }

    /// Whether this is fms's rule since 0.1, which limits do not name (their evidence stays as it was).
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Curtailment::default()
    }

    /// The name a limit's reason records, e.g. `kalai-smorodinsky/mindestleistung→demand@2026-12-12`.
    #[must_use]
    pub fn label(&self) -> String {
        let utopia = match self.utopia {
            Utopia::Installed => "installed",
            Utopia::Demand => "demand",
        };
        format!("kalai-smorodinsky/mindestleistung→{utopia}@{}", self.version)
    }

    /// One German sentence for the explanation of a limit.
    #[must_use]
    pub fn sentence_de(&self) -> &'static str {
        match self.utopia {
            Utopia::Installed => {
                "Jede beteiligte SteuVE behält denselben Anteil λ ihres Abstands von der Mindestleistung zur installierten Leistung (Kalai-Smorodinsky)."
            }
            Utopia::Demand => {
                "Jede beteiligte SteuVE behält denselben Anteil λ ihres Abstands von der Mindestleistung zu ihrem aktuellen Bedarf (Kalai-Smorodinsky)."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn the_fallback_is_the_mindestleistung_and_nothing_else() {
        let ok: Curtailment =
            serde_json::from_str(r#"{"rule":"kalai-smorodinsky","fallback":"mindestleistung","utopia":"demand","version":"2026-12-12"}"#).unwrap();
        assert_eq!(ok.utopia, Utopia::Demand);
        assert_eq!(ok.label(), "kalai-smorodinsky/mindestleistung→demand@2026-12-12");
        let err = serde_json::from_str::<Curtailment>(r#"{"fallback":"zero","utopia":"demand","version":"1"}"#).unwrap_err();
        assert!(err.to_string().contains("Ziff. 4.5"), "{err}");
        assert!(serde_json::from_str::<Curtailment>(r#"{"utopia":"demand","version":"1","floor":0}"#).is_err());
    }

    #[test]
    fn a_version_is_a_name() {
        assert!(Curtailment { version: String::new(), ..Curtailment::default() }.validate().is_err());
        assert!(Curtailment { version: "a b".into(), ..Curtailment::default() }.validate().is_err());
        assert!(Curtailment::default().validate().is_ok());
        assert!(Curtailment::default().is_default());
        assert!(!Curtailment { utopia: Utopia::Demand, ..Curtailment::default() }.is_default());
    }
}
