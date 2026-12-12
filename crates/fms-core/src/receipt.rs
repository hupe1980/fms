//! What happened to an order on its way to the metering point operator.
//!
//! The engine decides a limit; a sender outside the engine hands it to the MSB (Control Measures)
//! and appends one [`Receipt`] per observed stage to the evidence log as
//! [`crate::engine::Output::Dispatch`]. Receipts carry their own clock readings so the time from
//! grid state to order (BK6-22-300 Anlage 1 Ziff. 4.2: five minutes) and the time to the
//! acknowledgement can be read from the log alone (`fms timing`).
//!
//! A receipt is a fact about the wire, never a decision: [`Receipt::engine_input`] turns the
//! terminal ones into the acknowledgement or refusal the engine already understands.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::command::MessageId;
pub use crate::evidence::ReceiptStage as Stage;
use crate::model::{ConnectionId, SrId};

/// One observed stage of one order to a commissioned MSB.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    /// Control target.
    pub connection: ConnectionId,
    /// Market resource (SR-ID) the order addressed.
    pub resource: SrId,
    /// The engine's command or release.
    pub msg: MessageId,
    /// The order closes a previous restriction.
    pub release: bool,
    /// The first attempt's `transactionId`; later attempts send it as `initialTransactionId`.
    pub order_reference: String,
    /// Attempt number, from 1.
    pub attempt: u32,
    /// What was observed.
    pub stage: Stage,
    /// When the engine decided the limit from the grid state (limits only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<Timestamp>,
    /// When the first attempt left (the clock read at the last check before sending).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_issue_at: Option<Timestamp>,
    /// When this stage was observed.
    pub observed_at: Timestamp,
    /// Transaction id of the MSB's callback, when one carried this stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_transaction: Option<String>,
    /// Refusal reason, or why the order was withheld or is unresolved. Never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Receipt {
    /// Seconds from the grid decision to the first issue, for a limit that left.
    #[must_use]
    pub fn issue_seconds(&self) -> Option<f64> {
        Some(self.first_issue_at?.duration_since(self.decided_at?).as_secs_f64())
    }

    /// Whether the order's fate is settled with this receipt.
    #[must_use]
    pub fn terminal(&self) -> bool {
        matches!(self.stage, Stage::ReportedSuccess | Stage::ReportedFailure | Stage::Withheld | Stage::Unresolved)
    }

    /// The engine input this receipt implies: success acknowledges, failure and withholding refuse,
    /// every other stage (and an unresolved order, which the engine's own timeout covers) is silent.
    #[must_use]
    pub fn engine_input(&self) -> Option<crate::engine::Input> {
        use crate::engine::Input;
        let connection = self.connection.clone();
        let msg = self.msg;
        match self.stage {
            Stage::ReportedSuccess => Some(Input::Ack { connection, msg }),
            Stage::ReportedFailure => Some(Input::Refused { connection, msg, why: format!("MSB: {}", self.detail.as_deref().unwrap_or("refused")) }),
            Stage::Withheld => Some(Input::Refused { connection, msg, why: format!("withheld: {}", self.detail.as_deref().unwrap_or("not sent")) }),
            Stage::Submission | Stage::Accepted | Stage::Preliminary | Stage::Unresolved => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::engine::{Input, Output};

    fn receipt(stage: Stage) -> Receipt {
        Receipt {
            connection: "H01".into(),
            resource: SrId::new("C1137355923").unwrap(),
            msg: MessageId(7),
            release: false,
            order_reference: "0b6c2c1e-0000-4000-8000-000000000001".into(),
            attempt: 1,
            stage,
            decided_at: Some("2027-01-15T17:00:00Z".parse().unwrap()),
            first_issue_at: Some("2027-01-15T17:00:41Z".parse().unwrap()),
            observed_at: "2027-01-15T17:00:42Z".parse().unwrap(),
            callback_transaction: None,
            detail: None,
        }
    }

    #[test]
    fn a_receipt_survives_the_log() {
        let out = Output::Dispatch(receipt(Stage::Accepted));
        let text = serde_json::to_string(&out).unwrap();
        assert!(text.contains("\"dispatch\""), "{text}");
        assert_eq!(Output::from_json(&text).unwrap(), out);
        assert_eq!(receipt(Stage::Accepted).issue_seconds(), Some(41.0));
    }

    #[test]
    fn only_a_settled_answer_reaches_the_engine() {
        assert!(matches!(receipt(Stage::ReportedSuccess).engine_input(), Some(Input::Ack { .. })));
        assert!(matches!(receipt(Stage::ReportedFailure).engine_input(), Some(Input::Refused { .. })));
        assert!(matches!(receipt(Stage::Withheld).engine_input(), Some(Input::Refused { .. })));
        for s in [Stage::Submission, Stage::Accepted, Stage::Preliminary, Stage::Unresolved] {
            assert!(receipt(s).engine_input().is_none(), "{s:?}");
        }
    }
}
