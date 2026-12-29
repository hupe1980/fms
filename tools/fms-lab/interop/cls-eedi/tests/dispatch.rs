//! One synthetic registration behind a Control Measures v1 receiving endpoint.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use cls_eedi::{
    engine::{Backend, BackendEvent, Clock, ControlPath, DeviceEvent, EngineError, LocalDevice, Outcome},
    wire::{Control, Limit, Message, Power, Property, Read, UseCase},
};
use energy_api::{
    Error,
    models::electricity::{CommandControl, LocationId, ReasonNegative, RequestMeta},
    server::control_measures::{self, ControlMeasuresHandler},
};
use fms_adapters::msb::{Order, Reply};
use fms_core::{prelude::*, sim};
use jiff::Timestamp;
use std::{
    error::Error as StdError,
    sync::{Arc, mpsc},
};
use tower::ServiceExt;

type Result<T> = std::result::Result<T, Box<dyn StdError>>;
const HOUSE: &str = "H405c";
const RESOURCE: &str = "C1137355923";
const ROUTE: &str = "lab-ems-405c";

struct Received {
    reference: String,
    location: LocationId,
    control: CommandControl,
}

#[derive(Clone)]
struct ReceivingMsb(mpsc::Sender<Received>);

impl ControlMeasuresHandler for ReceivingMsb {
    async fn on_konfiguration(&self, meta: RequestMeta, location: LocationId, control: CommandControl) -> std::result::Result<(), Error> {
        self.0
            .send(Received { reference: meta.reference_id().to_string(), location, control })
            .map_err(|_| Error::Http { status: 500, body: "receiver closed".into() })
    }
}

async fn submit(order: &Order, at: Timestamp) -> Result<Received> {
    let (tx, rx) = mpsc::channel();
    let request = Request::post(order.uri_at(at)?)
        .header("transactionId", order.transaction().to_string())
        .header("creationDateTime", at.to_string())
        .body(Body::empty())?;
    let reply = control_measures::router_behind_verifier(Arc::new(ReceivingMsb(tx))).oneshot(request).await?;
    assert_eq!(reply.status(), StatusCode::ACCEPTED);
    Ok(rx.try_recv()?)
}

fn route(location: &LocationId) -> Result<&'static str> {
    match location {
        LocationId::ControllableResource(sr) if sr.to_string() == RESOURCE => Ok(ROUTE),
        _ => Err("unregistered MSB resource".into()),
    }
}

/// What the receiving MSB forwards to the control box: the order's kW text read as exact watts
/// and mapped to a CLS.EEDI control by `flexibility`, not by this test's own arithmetic.
fn consumption(order: &CommandControl, receipt: Timestamp) -> Result<Limit> {
    let start: Timestamp = order.execution_time_from.parse()?;
    let end: Timestamp = order.execution_time_until.as_deref().ok_or("missing expiry")?.parse()?;
    let cap: flexibility::Power = format!("{} kW", order.maximum_power_value.0).parse()?;
    let window = flexibility::Window::new(start, end)?;
    let limit = flexibility::Limit::consumption_cap(window, cap, flexibility::Provenance::new("fms", "control-measures", start));
    let control = flexibility::cls::control(&limit, receipt)?;
    control.limits.and_then(|p| p.consumption).ok_or_else(|| "expected a consumption limit".into())
}

fn read_limit(backend: &mut Backend, device: &mut LocalDevice, route: &str, now: Clock) -> Result<Limit> {
    let id = format!("read-{}", now.elapsed_seconds);
    let read = backend.read(&id, Read::only([Property::Limits]))?;
    let DeviceEvent::Reply(state) = device.receive(route, &Message::decode(&read.encode()?)?, &format!("state-{id}"), now)? else {
        return Err("device did not return its limit state".into());
    };
    assert!(matches!(backend.receive(route, &Message::decode(&state.encode()?)?, "unused", now)?, BackendEvent::StateUpdated));
    backend.state().and_then(|s| s.limits.as_ref()?.consumption.clone()).ok_or_else(|| "missing consumption limit".into())
}

#[tokio::test(flavor = "current_thread")]
async fn reference_order_survives_delayed_and_duplicate_delivery() -> Result<()> {
    let run = sim::run(&sim::day("cold-snap").ok_or("missing reference day")?, 1)?;
    let record = run
        .log
        .records()
        .iter()
        .find(|r| matches!(&r.event, Output::Command(c) if c.connection.0 == HOUSE && c.attempt == 1))
        .ok_or("missing reference command")?;
    let Output::Command(command) = &record.event else { unreachable!() };
    let mut target = run.connections.iter().find(|c| c.id == command.connection).ok_or("missing target")?.clone();
    target.resource = Some(RESOURCE.parse()?);
    let start = record.at.as_second();
    let clock = |delta: u32| Clock::new(start + i64::from(delta), u64::from(delta));
    let instant = |delta: u32| Timestamp::from_second(clock(delta).unix_seconds);
    assert_eq!(command.limit, Kw(10.5));
    assert_eq!(command.valid_until, instant(3600)?);

    for (outcome, expected_code) in [(Outcome::Accepted, 0), (Outcome::Rejected, 3), (Outcome::Unsupported, 4)] {
        let mut order = Order::new(&record.event, &target, record.at)?;
        let received = submit(&order, record.at).await?;
        let destination = route(&received.location)?;
        let reference = &received.reference;
        assert_eq!(reference, &order.transaction().to_string());
        assert!(order.receive(reference.parse()?, &received.location, Reply::Preliminary, record.at)?.is_none());
        println!("MSB accepted {reference} for {} ({} kW). Equipment outcome pending.", received.location, received.control.maximum_power_value.0);
        assert!(consumption(&received.control, instant(3600)?).is_err());
        assert!(consumption(&received.control, Timestamp::from_second(start - 1)?).is_err());

        let limit = consumption(&received.control, instant(7)?)?;
        assert_eq!(limit, Limit { value: 10500, active: true, duration: Some(3593) });
        let control = Control { limits: Some(Power { consumption: Some(limit.clone()), production: None }), ..Control::default() };
        let mut backend = Backend::new(destination, "mock-msb");
        let mut device = LocalDevice::new(ControlPath::ControlBox, ROUTE, "mock-equipment");
        device.capabilities("capabilities", vec![UseCase::Lpc], clock(0))?;
        let bytes = backend.send_control(reference, control, clock(7))?.encode()?;
        let request = Message::decode(&bytes)?;
        assert!(matches!(device.receive("other-route", &request, "wrong", clock(7)), Err(EngineError::Route)));
        let DeviceEvent::Apply { request_id } = device.receive(destination, &request, "first", clock(7))? else {
            return Err("expected one equipment application".into());
        };
        assert_eq!(&request_id, reference);
        let applied = device.control_for_dispatch(&request_id, clock(7))?.ok_or("equipment operation missing")?;
        assert_eq!(applied.limits.and_then(|p| p.consumption), Some(limit));
        let lost = device.complete(&request_id, outcome, clock(7))?.ok_or("missing equipment reply")?;
        // Lose the reply before the backend sees it. Only the cached reply to
        // the original bytes is allowed to advance the order.
        let DeviceEvent::Reply(cached) = device.receive(destination, &Message::decode(&bytes)?, "retry", clock(17))? else {
            return Err("redelivery caused a second equipment operation".into());
        };
        assert_eq!(cached.encode()?, lost.encode()?);
        let (request_id, error_number) = match backend.receive(destination, &Message::decode(&cached.encode()?)?, "unused", clock(17))? {
            BackendEvent::Accepted { request_id } => (request_id, 0),
            BackendEvent::Refused { request_id, error_number } => (request_id, error_number),
            _ => return Err("missing correlated equipment acknowledgement".into()),
        };
        assert_eq!(&request_id, reference);
        assert_eq!(error_number, expected_code);
        let reply = if error_number == 0 { Reply::Succeeded } else { Reply::Failed(ReasonNegative::Unable) };
        let input = order.receive(reference.parse()?, &received.location, reply, instant(17)?)?;
        if error_number == 0 {
            assert!(matches!(input, Some(Input::Ack { connection, msg }) if connection == command.connection && msg == command.msg));
            let current = read_limit(&mut backend, &mut device, destination, clock(17))?;
            assert_eq!(current, Limit { value: 10500, active: true, duration: Some(3583) });
            let last = read_limit(&mut backend, &mut device, destination, clock(3599))?;
            assert_eq!(last, Limit { value: 10500, active: true, duration: Some(1) });
            let expired = read_limit(&mut backend, &mut device, destination, clock(3600))?;
            assert!(!expired.active && expired.duration.is_none());
            println!(
                "{HOUSE} → {RESOURCE} → {destination}: 10500 W accepted by simulated equipment; 7 s transit, 3583 s remaining after redelivery, inactive at {}.",
                command.valid_until
            );
        } else {
            assert!(matches!(input, Some(Input::Refused { connection, msg, .. }) if connection == command.connection && msg == command.msg));
            println!("Simulated equipment refusal {error_number} correlated to FMS message {}.", command.msg.0);
        }
        assert!(order.receive(reference.parse()?, &received.location, reply, instant(17)?)?.is_none());
    }
    Ok(())
}
