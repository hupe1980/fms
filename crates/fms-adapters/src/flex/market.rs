//! The grid operator's side of a local flexibility market, as UFTP 3.1 messages (spec 040):
//! a FlexRequest from forecast congestion, then FlexOrders from the offers in merit order.
//! Deterministic throughout: message ids and order references are UUIDv5 over the inputs, so
//! the same forecast and offers give the same documents, and no agent decides.

use std::collections::BTreeMap;

use jiff::Timestamp;
use uftp::rust_decimal::{Decimal, RoundingStrategy};
use uftp::{ActivationFactor, Currency, FlexHeader, FlexOffer, FlexOrder, FlexRequest, FlexRequestIsp, IspSpan, MessageUuid, Metadata, OfferOption};

use super::{Error, Result};

/// The namespace FMS derives its UFTP message ids in.
const NAMESPACE: uuid::Uuid = uuid::Uuid::from_u128(0x6f6d_7366_2d66_6c65_782d_6d61_726b_6574);

/// A message id that is a function of `parts`; each part is length-prefixed, so different
/// parts never give one name.
#[must_use]
pub fn derived_id(parts: &[&str]) -> MessageUuid {
    let name: String = parts.iter().map(|p| format!("{}:{p};", p.len())).collect();
    MessageUuid::from_uuid(uuid::Uuid::new_v5(&NAMESPACE, name.as_bytes()))
}

/// The change one ISP needs, in watts: negative for less consumption (overload by
/// consumption), positive for more (overload by feed-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Need {
    /// The ISP, from 1.
    pub isp: u32,
    /// The change.
    pub watts: i64,
}

/// The FlexRequest for `needs` on the day `header` names: every ISP of the day, with the
/// asset's `rating_w` as the band `[−rating, +rating]`, `requested` where a need is,
/// `available` elsewhere, consecutive ISPs of one kind merged. `None` when nothing is needed.
///
/// # Errors
/// A day uftp cannot divide into ISPs, or a need outside the day.
pub fn request(header: FlexHeader, expiration: Timestamp, rating_w: i64, needs: &[Need]) -> Result<Option<FlexRequest>> {
    let grid = uftp::DayGrid::new(header.period, header.time_zone.clone(), header.isp_duration).map_err(|e| Error::new("market.period", e.to_string()))?;
    let count = grid.count();
    let needed: BTreeMap<u32, i64> = needs.iter().filter(|n| n.watts != 0).map(|n| (n.isp, n.watts)).collect();
    if let Some(outside) = needed.keys().find(|isp| **isp == 0 || **isp > count) {
        return Err(Error::new("isps", format!("ISP {outside} is outside the day's 1–{count}")));
    }
    if needed.is_empty() {
        return Ok(None);
    }
    let mut isps: Vec<FlexRequestIsp> = Vec::new();
    let mut start = 1;
    while start <= count {
        let requested = needed.contains_key(&start);
        let mut end = start;
        while end < count && needed.contains_key(&(end + 1)) == requested {
            end += 1;
        }
        let span = IspSpan::new(start, end - start + 1).map_err(|e| Error::new("isps", e.to_string()))?;
        isps.push(if requested { FlexRequestIsp::requested(span, -rating_w, rating_w) } else { FlexRequestIsp::available(span, -rating_w, rating_w) });
        start = end + 1;
    }
    Ok(Some(FlexRequest::new(header, expiration, isps)))
}

/// An offer FMS did not order from, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The offer's message id.
    pub offer: String,
    /// The option, when one option was skipped.
    pub option: Option<String>,
    /// Why.
    pub reason: String,
}

/// The orders, what they leave uncovered, and what was not ordered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// In merit order.
    pub orders: Vec<FlexOrder>,
    /// The need no order covers, per ISP.
    pub shortfall: Vec<Need>,
    /// Offers and options not ordered.
    pub skipped: Vec<Skipped>,
}

/// Order from `offers` what covers `needs` of `request`, cheapest per watt-ISP first.
///
/// Only offers answering the request (its message id, congestion point and day), from its
/// recipient, in `currency` and not expired at `at` are considered. An option is ordered only
/// when it reduces a remaining need and worsens no needed ISP; its activation factor is the
/// smallest in hundredths that covers the remaining need it can serve, and at least its
/// minimum. Ties go to the lower offer id, then option reference.
#[must_use]
pub fn select(request: &FlexRequest, needs: &[Need], offers: &[FlexOffer], currency: Currency, at: Timestamp) -> Selection {
    let wanted: BTreeMap<u32, i64> = needs.iter().filter(|n| n.watts != 0).map(|n| (n.isp, n.watts)).collect();
    let mut remaining = wanted.clone();
    let mut skipped = Vec::new();
    let mut candidates: Vec<(Decimal, &FlexOffer, &OfferOption)> = Vec::new();
    let rh = &request.header;
    for offer in offers {
        let skip = |reason: &str| Skipped { offer: offer.header.meta.message_id.to_string(), option: None, reason: reason.into() };
        let h = &offer.header;
        let reason = if offer.flex_request_message_id != Some(rh.meta.message_id) {
            Some("answers another request")
        } else if h.congestion_point != rh.congestion_point || h.period != rh.period || h.time_zone != rh.time_zone {
            Some("is for another congestion point or day")
        } else if h.meta.sender_domain != rh.meta.recipient_domain || h.meta.recipient_domain != rh.meta.sender_domain {
            Some("comes from another party than the request went to")
        } else if offer.currency != currency {
            Some("is priced in another currency")
        } else if offer.expiration <= at {
            Some("has expired")
        } else {
            None
        };
        if let Some(reason) = reason {
            skipped.push(skip(reason));
            continue;
        }
        for option in &offer.options {
            let energy: i64 = option.isps.iter().map(|i| i.power.unsigned_abs().saturating_mul(u64::from(i.span.duration())) as i64).sum();
            if energy == 0 {
                skipped.push(Skipped { option: Some(option.option_reference.clone()), ..skip("offers no power") });
                continue;
            }
            candidates.push((option.price.value() / Decimal::from(energy), offer, option));
        }
    }
    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.header.meta.message_id.to_string().cmp(&b.1.header.meta.message_id.to_string()))
            .then_with(|| a.2.option_reference.cmp(&b.2.option_reference))
    });
    let mut orders = Vec::new();
    for (_, offer, option) in candidates {
        let skip = |reason: String| Skipped { offer: offer.header.meta.message_id.to_string(), option: Some(option.option_reference.clone()), reason };
        let isps = || option.isps.iter().flat_map(|i| (i.span.start()..=i.span.end()).map(move |isp| (isp, i.power)));
        if let Some((isp, _)) = isps().find(|(isp, p)| wanted.get(isp).is_some_and(|w| *p != 0 && p.signum() != w.signum())) {
            skipped.push(skip(format!("worsens needed ISP {isp}")));
            continue;
        }
        let need = isps()
            .filter_map(|(isp, p)| {
                remaining.get(&isp).filter(|r| **r != 0 && p != 0).map(|r| Decimal::from(r.unsigned_abs()) / Decimal::from(p.unsigned_abs()))
            })
            .max();
        let Some(need) = need else {
            if !remaining.values().all(|r| *r == 0) {
                skipped.push(skip("serves no remaining need".into()));
            }
            continue;
        };
        let factor = need.min(Decimal::ONE).round_dp_with_strategy(2, RoundingStrategy::AwayFromZero).max(option.min_activation_factor.value());
        let Ok(factor) = ActivationFactor::new(factor) else {
            skipped.push(skip(format!("{factor} is not an activation factor")));
            continue;
        };
        for (isp, p) in isps() {
            if let Some(r) = remaining.get_mut(&isp) {
                let delivered = (Decimal::from(p) * factor.value()).round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
                let left = Decimal::from(*r) - delivered;
                *r = if left.is_sign_negative() == r.is_negative() { left.try_into().unwrap_or(0) } else { 0 };
            }
        }
        orders.push(order(request, offer, option, factor, at));
    }
    let shortfall = remaining.into_iter().filter(|(_, w)| *w != 0).map(|(isp, watts)| Need { isp, watts }).collect();
    Selection { orders, shortfall, skipped }
}

fn order(request: &FlexRequest, offer: &FlexOffer, option: &OfferOption, factor: ActivationFactor, at: Timestamp) -> FlexOrder {
    let offer_id = offer.header.meta.message_id.to_string();
    let id = derived_id(&["flex-order", &offer_id, &option.option_reference, &factor.to_string()]);
    let rh = &request.header;
    let meta = Metadata::new(rh.meta.sender_domain.clone(), offer.header.meta.sender_domain.clone(), at, id).in_conversation(offer.header.meta.conversation_id);
    let header = FlexHeader::new(meta, rh.time_zone.clone(), rh.period, rh.congestion_point.clone()).with_isp_duration(rh.isp_duration);
    FlexOrder {
        header,
        isps: option.isps.clone(),
        unsolicited: Some(false),
        flex_offer_message_id: Some(offer.header.meta.message_id),
        service_type: None,
        contract_id: offer.contract_id.clone(),
        d_prognosis_message_id: offer.d_prognosis_message_id,
        baseline_reference: offer.baseline_reference.clone(),
        price: option.price,
        currency: offer.currency,
        order_reference: format!("fms-{id}"),
        option_reference: Some(option.option_reference.clone()),
        activation_factor: factor,
    }
}
