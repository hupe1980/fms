//! Read-only synthetic cases shipped with the desk.
use super::{Result, Review};
use crate::feeder_view::Catalog;
use crate::hex;
use clap::ValueEnum;
use fms_core::evidence::Log;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Case {
    /// A reference-day feeder with a simulated channel outage.
    ChannelOutage,
    /// A recorded two-EMS exchange with a refused limit on an overloaded transformer.
    PartialDelivery,
    /// Inspect signed power and a meter outage in a recorded feeder export.
    FeederTrends,
    /// Review a synthetic plant that follows its requested injection setpoint.
    PlantResponse,
    /// Review an acknowledged instruction with no measured change.
    PlantNoResponse,
    /// Review a plant check with missing response evidence.
    PlantMissing,
    /// A battery switches from feed-in to a charging setpoint.
    PlantBattery,
}

struct Recording {
    evidence: &'static str,
    model: &'static str,
    head: &'static str,
    catalog_digest: &'static str,
}

const CHANNEL_OUTAGE: Recording = Recording {
    evidence: include_str!("../../fixtures/channel-outage.jsonl"),
    model: include_str!("../../fixtures/channel-outage-catalog.json"),
    head: "d1f9255f6f4c8dfcc6c1e3e97794f626cdeb77a3849553d2601c9703ffa7e31a",
    catalog_digest: "bebed8fc44d4f6a42d38aabce2f4d797e8ed3538aefcfb6d1cd9f92c7507f5dc",
};
const PARTIAL_DELIVERY: Recording = Recording {
    evidence: include_str!("../../fixtures/partial-delivery.jsonl"),
    model: include_str!("../../fixtures/partial-delivery-catalog.json"),
    head: "fafbe9ba47cdd195eb05d0773087a1839310cb540a0969f08316988fb8b90ba1",
    catalog_digest: "e9c1a0e364bd7912a948e0996b4b1c90fdd7468819400f2197115952d5e6c4df",
};

impl Recording {
    fn open(&self, feeder: String) -> Result<Review> {
        let log = Log::from_jsonl(self.evidence)?;
        if log.head() != self.head {
            return Err("bundled evidence head mismatch".into());
        }
        let catalog: Catalog = serde_json::from_str(self.model)?;
        let digest = hex(&Sha256::digest(serde_json::to_vec(&catalog)?));
        if digest != self.catalog_digest {
            return Err(format!("bundled catalog mismatch (computed {digest})").into());
        }
        let mut review = Review::build(log, feeder, true, true);
        review.catalog = Some(catalog);
        review.integrity = "Bundled evidence head and feeder model verified";
        Ok(review)
    }
}

impl Case {
    pub(super) fn plant(self) -> Option<crate::plant_check::PlantCase> {
        use crate::plant_check::PlantCase;
        match self {
            Self::PlantResponse => Some(PlantCase::Response),
            Self::PlantNoResponse => Some(PlantCase::NoResponse),
            Self::PlantMissing => Some(PlantCase::Missing),
            Self::PlantBattery => Some(PlantCase::Battery),
            _ => None,
        }
    }

    pub(super) fn load(self, label: Option<String>) -> Result<Review> {
        match self {
            Self::PlantResponse | Self::PlantNoResponse | Self::PlantMissing | Self::PlantBattery => Err("this demo requires the plant-check workspace".into()),
            Self::FeederTrends => {
                let run = crate::intake::replay_bytes(include_bytes!("../../fixtures/feeder-trends.json"), None)?;
                if label.as_ref().is_some_and(|name| name != &run.feeder) {
                    return Err(format!("feeder-trends uses the feeder ID {} from its input bundle", run.feeder).into());
                }
                let mut review = Review::from_run(run);
                review.mode = "Shadow replay · synthetic feeder trends";
                Ok(review)
            }
            Self::ChannelOutage => CHANNEL_OUTAGE.open(label.unwrap_or_else(super::default_feeder)),
            Self::PartialDelivery => {
                let mut review = PARTIAL_DELIVERY.open(label.unwrap_or_else(super::default_feeder))?;
                review.mode = "Recorded demo · synthetic partial delivery";
                let opening = review
                    .incidents
                    .iter()
                    .find(|i| i.title == "Power limit" && i.subject == "ems-1" && i.outcome == "Refused")
                    .ok_or("bundled partial-delivery opening refusal missing")?;
                review.featured_incident = Some(opening.id.clone());
                Ok(review)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curated_replay_rejects_truncation_and_a_different_model() -> Result<()> {
        let prefix = PARTIAL_DELIVERY.evidence.lines().next().ok_or("empty fixture")?;
        let truncated = Recording { evidence: prefix, ..PARTIAL_DELIVERY };
        assert!(truncated.open("lab".into()).is_err_and(|e| e.to_string().contains("evidence head mismatch")));
        let wrong_model = Recording { model: CHANNEL_OUTAGE.model, ..PARTIAL_DELIVERY };
        assert!(wrong_model.open("lab".into()).is_err_and(|e| e.to_string().contains("catalog mismatch")));
        Ok(())
    }
}
