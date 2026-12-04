//! Publish a commissioned whole-site import cap through OpenADR 3 (1.1.0).
//!
//! The caller provisions the programme and supplies a business-logic client with its own
//! credentials and TLS provider. Persist the event ID alongside the FMS decision before sending
//! further work. Reconcile an ambiguous POST with the VTN before considering another creation.
use ::openadr::{
    client::{BusinessLogic, Client},
    model::{Event, EventRequest, ObjectId, ReportDescriptor, Target},
};
use flexibility::{Limit, Power, Provenance, Window};
use fms::prelude::{Command, ConnectionId, ControlMode, SrId};
use jiff::Timestamp;
use std::error::Error;

/// Meter boundary established at commissioning. An FMS ceiling applies to flexible equipment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeterScope {
    /// All site import passes through the single commissioned flexible-load target.
    DedicatedFlexibleLoad,
    /// The meter also includes unrelated or unknown consumption.
    MixedOrUnknown,
}

/// Commissioned route from one electrical premises and controlled resource to a programme target.
pub struct SiteCapBinding {
    /// FMS electrical premises.
    pub premises: ConnectionId,
    /// Commissioned FMS control target.
    pub ems: ConnectionId,
    /// Market resource on the dated assignment.
    pub resource: SrId,
    /// OpenADR programme authorized for this exchange.
    pub program: ObjectId,
    /// Target granted by the programme administrator to the receiving VEN.
    pub target: Target,
    /// Relationship between the site meter and the controlled load.
    pub meter_scope: MeterScope,
}

impl SiteCapBinding {
    /// Build one finite event for a first delivery. The original start and end survive dispatch delay.
    pub fn event(&self, order: &Command, now: Timestamp) -> Result<EventRequest, Box<dyn Error + Send + Sync>> {
        let assignment = order.assignment.as_ref().ok_or("a commissioned EMS assignment is required")?;
        if self.meter_scope != MeterScope::DedicatedFlexibleLoad
            || assignment.mode != ControlMode::Ems
            || assignment.premises != self.premises
            || assignment.resource.as_ref() != Some(&self.resource)
            || order.connection != self.ems
        {
            return Err("the order does not cover the commissioned whole-site import".into());
        }
        if order.attempt != 1 || now < order.decided_at || now >= order.valid_until {
            return Err("only a current first delivery can create a site-cap event".into());
        }
        if !order.limit.0.is_finite() || !order.floor.0.is_finite() || order.floor.0 <= 0.0 || order.limit.0 < order.floor.0 {
            return Err("invalid import cap or protected floor".into());
        }
        // FMS decides in kW; OpenADR carries exact kW from whole watts, so the cap is fixed
        // to the watt here, as the MSB adapter writes it, and flexibility writes the event.
        let watts: Power = format!("{:.3} kW", order.limit.0).parse()?;
        let window = Window::new(order.decided_at, order.valid_until)?;
        let provenance = Provenance::new("fms", order.msg.0.to_string(), order.decided_at);
        let event = flexibility::openadr::event(self.program.clone(), &[Limit::consumption_cap(window, watts, provenance)])?
            .with_targets(vec![self.target.clone()])
            .with_event_name(format!("fms-{}-{}", order.connection, order.msg.0));
        let mut receipt = ReportDescriptor::new("EVENT_STATUS".parse()?);
        receipt.frequency = 0; // Ad hoc receipt defined by this profile.
        Ok(event.with_report_descriptors(vec![receipt]))
    }

    /// Submit the validated event once. The VTN assigns its ID.
    pub async fn publish(&self, client: &Client<BusinessLogic>, order: &Command, now: Timestamp) -> Result<Event, Box<dyn Error + Send + Sync>> {
        Ok(client.events().create(&self.event(order, now)?).await?)
    }
}
