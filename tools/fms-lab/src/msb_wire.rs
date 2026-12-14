//! Control Measures v1 receivers shared by the in-process and socket exercises.
use crate::capture::Recorder;
use energy_api::{
    Error,
    models::electricity::{CommandControl, CommandRegular, LocationId, PreliminaryStatePositive, ReasonNegative, RequestMeta, StateNegative, StatePositive},
    server::control_measures::ControlMeasuresHandler,
};
use fms_adapters::ingress::Operation;
use fms_adapters::msb::Reply;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;
pub(super) struct Received<T> {
    pub reference: Uuid,
    pub transaction: Uuid,
    pub location: LocationId,
    pub data: T,
}

#[derive(Clone)]
pub(super) struct Msb(pub mpsc::Sender<Received<Value>>, pub Option<std::sync::Arc<Recorder>>);
#[derive(Clone)]
pub(super) struct Operator(pub mpsc::Sender<Received<Reply>>);

fn deliver<T>(tx: &mpsc::Sender<Received<T>>, meta: RequestMeta, reference: &str, location: LocationId, data: T) -> std::result::Result<(), Error> {
    let reference = Uuid::parse_str(reference).map_err(|_| Error::Http { status: 400, body: "invalid reference".into() })?;
    let transaction = meta.transaction_id;
    tx.try_send(Received { reference, transaction, location, data }).map_err(|_| Error::Http { status: 503, body: "receiver unavailable".into() })
}

pub(super) const FIRST_RESOURCE: &str = "C1137355923";
const SECOND_RESOURCE: &str = "C1137355949";

fn registered(location: &LocationId) -> std::result::Result<(), Error> {
    if matches!(location.to_string().as_str(), FIRST_RESOURCE | SECOND_RESOURCE) {
        Ok(())
    } else {
        Err(Error::Http { status: 404, body: "unknown development resource".into() })
    }
}

impl Msb {
    /// The answer references the order's first transaction (API guideline 1.0b § 3.4.1).
    fn admit(&self, meta: RequestMeta, location: LocationId, operation: Operation, data: Value) -> Result<(), Error> {
        registered(&location)?;
        let reference = meta.reference_id();
        let permit = self.0.try_reserve().map_err(|_| Error::Http { status: 503, body: "receiver unavailable".into() })?;
        if let Some(recorder) = &self.1 {
            recorder.record(reference, location.to_string(), operation).map_err(|_| Error::Http { status: 503, body: "capture unavailable".into() })?;
        }
        permit.send(Received { reference, transaction: reference, location, data });
        Ok(())
    }
}
impl ControlMeasuresHandler for Msb {
    async fn on_konfiguration(&self, meta: RequestMeta, loc: LocationId, cmd: CommandControl) -> std::result::Result<(), Error> {
        let operation = Operation::limit(&cmd.maximum_power_value.0).ok_or_else(|| Error::Http { status: 400, body: "invalid ceiling".into() })?;
        self.admit(meta, loc, operation, json!(cmd))
    }
    async fn on_initial_zustand(&self, meta: RequestMeta, loc: LocationId, cmd: CommandRegular) -> std::result::Result<(), Error> {
        self.admit(meta, loc, Operation::Release {}, json!(cmd))
    }
}

impl ControlMeasuresHandler for Operator {
    async fn on_vorlaeufigepositiveantwort(
        &self,
        meta: RequestMeta,
        reference: String,
        loc: LocationId,
        _: PreliminaryStatePositive,
    ) -> std::result::Result<(), Error> {
        deliver(&self.0, meta, &reference, loc, Reply::Preliminary)
    }
    async fn on_positive_antwort(&self, meta: RequestMeta, reference: String, loc: LocationId, _: StatePositive) -> std::result::Result<(), Error> {
        deliver(&self.0, meta, &reference, loc, Reply::Succeeded)
    }
    async fn on_negative_antwort(
        &self,
        meta: RequestMeta,
        reference: String,
        loc: LocationId,
        _: StateNegative,
        reason: ReasonNegative,
    ) -> std::result::Result<(), Error> {
        deliver(&self.0, meta, &reference, loc, Reply::Failed(reason))
    }
}

pub(super) fn responses(refuse: bool) -> [(&'static str, &'static str, Value); 2] {
    let final_reply = if refuse {
        ("negativeAntwort", "resultNegative", json!({"stateNegative":"failed","reasonNegative":"unable"}))
    } else {
        ("positiveAntwort", "resultPositive", json!({"statePositive":"succeeded"}))
    };
    [("vorlaeufigePositiveAntwort", "preliminaryResultPositive", json!({"preliminaryStatePositive":"possible"})), final_reply]
}

pub(super) fn callback_uri(reference: Uuid, location: &LocationId, operation: &str, field: &str, body: &Value) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("referenceId", &reference.to_string())
        .append_pair("locationId", &location.to_string())
        .append_pair(field, &body.to_string())
        .finish();
    format!("/[Post]/steuerbefehl/{operation}/?{query}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use energy_api::models::electricity::SrId;

    #[test]
    fn full_callback_queue_cannot_leave_an_admission_in_the_transcript() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("ingress");
        let (tx, mut rx) = mpsc::channel(1);
        let msb = Msb(tx, Some(std::sync::Arc::new(Recorder::create(&path)?)));
        let location = LocationId::ControllableResource(SrId::new("C1137355923")?);
        let (first, refused) = (RequestMeta::new(None), RequestMeta::new(None));
        msb.admit(first, location.clone(), Operation::Release {}, json!({}))?;
        assert!(msb.admit(refused, location, Operation::Release {}, json!({})).is_err());
        let (first, refused) = (first.transaction_id, refused.transaction_id);
        assert_eq!(rx.try_recv()?.reference, first);
        assert!(rx.try_recv().is_err());
        let rows = std::fs::read_to_string(path)?;
        assert_eq!(rows.lines().count(), 1);
        assert!(rows.contains(&first.to_string()) && !rows.contains(&refused.to_string()));
        Ok(())
    }
}
