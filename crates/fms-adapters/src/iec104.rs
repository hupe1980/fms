//! Receive commissioned IEC 60870-5-104 active power and busbar voltage for a shadow feeder, in
//! plaintext from a protected local forward or over IEC 62351-3 mutual TLS. Receive only: this
//! module never sends a command to a station.
use fms_core::{
    phases::Phase,
    prelude::{Kw, Reading},
    state::Measurement,
};
use iec60870::{
    Backoff, Client, SessionEvent,
    prelude::{Cause, Event, Point, Value},
    station::Timestamp as WireTime,
    tls::{TlsClientConfig, TlsError},
};

pub use iec60870::{time::TimeZone, tls::SecurityEvent};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, net::SocketAddr};
use tokio::sync::mpsc;

/// Exact association of one RTU address table with a versioned feeder model.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointMap {
    /// Feeder identifier in the model.
    pub feeder: String,
    /// Topology revision commissioned for this map.
    pub topology_revision: String,
    /// Stable RTU identity retained on engine measurements.
    pub source: String,
    /// The clock the RTU writes into CP56Time2a: `utc` (the default), `cet-cest` (CEST when
    /// the tag sets SU) or a fixed offset such as `+01:00`. A tag whose SU flag the zone would
    /// not write at that instant is refused.
    #[serde(default)]
    pub time_zone: TimeZone,
    /// Explicitly commissioned point addresses.
    pub points: Vec<PointBinding>,
}

/// Commissioning metadata for one measurement.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointBinding {
    /// ASDU common address.
    pub ca: u16,
    /// Information object address.
    pub ioa: u32,
    /// Addressed model entity.
    pub target: Target,
    /// Engineering unit reported by the RTU.
    pub unit: Unit,
    /// Sign convention reported by the RTU: required for a power, refused for a voltage, which
    /// has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
}

/// What the point measures: net active power, or for `busbar` a voltage.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    /// Transformer or line ID.
    Asset(String),
    /// Electrical premises ID.
    Connection(String),
    /// Phase-to-neutral voltage of this phase at the station's low-voltage busbar.
    Busbar(Phase),
}

/// Unit agreed at commissioning: a power, or volts for a busbar point.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Unit {
    /// Watts.
    W,
    /// Kilowatts.
    #[serde(rename = "kW")]
    Kw,
    /// Megawatts.
    #[serde(rename = "MW")]
    Mw,
    /// Volts, phase to neutral.
    V,
}

/// Positive direction on the wire.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    /// Positive towards consumption.
    ImportPositive,
    /// Positive towards export to the grid.
    ExportPositive,
}

impl PointMap {
    /// Check address ranges and the one-to-one mapping before opening the session.
    /// The caller must also resolve each target against the named feeder revision.
    pub fn validate(&self) -> Result<(), String> {
        let valid_name = |name: &str| !name.is_empty() && name.len() <= 128 && name.trim() == name && !name.chars().any(char::is_control);
        if ![&self.feeder, &self.topology_revision, &self.source].into_iter().all(|s| valid_name(s)) || !(1..=512).contains(&self.points.len()) {
            return Err("expected a named feeder, revision, source and 1–512 commissioned points".into());
        }
        let mut addresses = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for p in &self.points {
            let named = match &p.target {
                Target::Asset(name) | Target::Connection(name) => valid_name(name),
                Target::Busbar(_) => true,
            };
            if p.ca == 0 || p.ca == u16::MAX || p.ioa > 0xff_ffff || !named {
                return Err(format!("invalid commissioned point CA {} IOA {}", p.ca, p.ioa));
            }
            let voltage = matches!(p.target, Target::Busbar(_));
            if voltage != (p.unit == Unit::V) || voltage == p.direction.is_some() {
                return Err(format!("CA {} IOA {}: a busbar point has unit V and no direction, a power point has W, kW or MW and a direction", p.ca, p.ioa));
            }
            if !addresses.insert((p.ca, p.ioa)) || !targets.insert(&p.target) {
                return Err(format!("duplicate address or target at CA {} IOA {}", p.ca, p.ioa));
            }
        }
        Ok(())
    }

    fn observe(&self, point: Point, arrived_at: Timestamp) -> Observation {
        let ca = point.common_address.0;
        let ioa = point.ioa.0;
        let binding = self.points.iter().find(|p| (p.ca, p.ioa) == (ca, ioa));
        let time = match point.time {
            Some(WireTime::Cp56(time)) => Some(time),
            _ => None,
        };
        let at = time
            .and_then(|t| t.to_unix_millis_strict_in(self.time_zone))
            .and_then(|ms| i64::try_from(ms).ok())
            .and_then(|ms| Timestamp::from_millisecond(ms).ok());
        let measured = match point.value {
            Value::Float(m) => Some(m),
            _ => None,
        };
        let value = binding.zip(measured.as_ref()).and_then(|(p, m)| {
            let factor = match p.unit {
                Unit::W => 0.001,
                Unit::Kw | Unit::V => 1.0,
                Unit::Mw => 1000.0,
            };
            let v = f64::from(m.value) * factor;
            v.is_finite().then_some(match p.direction {
                Some(Direction::ExportPositive) => -v,
                Some(Direction::ImportPositive) | None => v,
            })
        });
        let quality = if binding.is_none() {
            "unmapped"
        } else if point.cause.test || point.cause.negative || !matches!(point.cause.cause, Cause::SPONTANEOUS | Cause::PERIODIC) {
            "unsupported-cause"
        } else if measured.is_none() {
            "unsupported-value"
        } else if time.is_none() {
            "missing-cp56-time"
        } else if at.is_none() || time.is_some_and(|t| t.is_substituted()) {
            "invalid-time"
        } else if at.is_some_and(|t| t > arrived_at) {
            "future-time"
        } else if value.is_none() {
            "nonfinite-value"
        } else {
            "good"
        };
        let mut quality = quality.to_owned();
        if quality == "good"
            && let Some(bad) = measured.filter(|m| m.quality.bits() != 0)
        {
            quality = format!("bad-quality 0x{:02X} ({})", bad.quality.bits(), bad.quality);
        }
        Observation { ca, ioa, at, arrived_at, value, admitted: quality == "good", quality, target: binding.map(|p| p.target.clone()) }
    }
}

/// One decoded monitoring point with quality and arrival evidence.
#[derive(Clone, Debug, Serialize)]
pub struct Observation {
    /// ASDU common address.
    pub ca: u16,
    /// Information object address.
    pub ioa: u32,
    /// Source sample time when a calendar time was available.
    pub at: Option<Timestamp>,
    /// Local time when the receiver read the event.
    pub arrived_at: Timestamp,
    /// Net import in kW, or volts for a busbar point, when the value could be mapped and converted.
    pub value: Option<f64>,
    /// Wire quality or diagnostic explaining exclusion.
    pub quality: String,
    /// Commissioned destination for this address.
    pub target: Option<Target>,
    /// True for a finite, time-tagged, good mapped sample.
    pub admitted: bool,
}

impl Observation {
    /// Return a sample suitable for the engine's independent plausibility and freshness checks.
    pub fn measurement(&self, source: &str) -> Option<Measurement> {
        if !self.admitted {
            return None;
        }
        let value = self.value?;
        let reading = match self.target.as_ref()? {
            Target::Asset(id) => Reading::Asset { asset: id.clone(), total: Kw(value) },
            Target::Connection(id) => Reading::Connection { connection: id.as_str().into(), total: Kw(value), steuve: None },
            Target::Busbar(phase) => Reading::Busbar { phase: *phase, volts: value },
        };
        Some(Measurement { source: source.into(), at: self.at?, reading })
    }
}

/// How the master reaches the station.
#[derive(Clone)]
pub enum Transport {
    /// Plain IEC 104, for a station on loopback behind a protected local forward.
    Plain,
    /// IEC 62351-3: mutual TLS, the station's certificate verified against `server_name`.
    Tls {
        /// The trust anchors and the master's own identity.
        config: TlsClientConfig,
        /// The name (or IP address) the station's certificate must carry.
        server_name: String,
    },
}

impl Transport {
    /// IEC 62351-3 from PEM files: the trust anchors, the master's certificate chain and its
    /// key. Each handshake's outcome (version, suite, key exchange and peer, or the named
    /// refusal) goes to `on_event`. The configuration uses the process's installed rustls
    /// `CryptoProvider`: this crate links none, so the application installs one at startup
    /// (fmsd installs aws-lc-rs, which offers X25519MLKEM768 first).
    ///
    /// # Errors
    /// No installed provider, or a file that cannot be read or holds no usable certificate or key.
    pub fn tls(
        ca: &std::path::Path,
        cert: &std::path::Path,
        key: &std::path::Path,
        server_name: String,
        on_event: impl Fn(&SecurityEvent) + Send + Sync + 'static,
    ) -> Result<Self, TlsError> {
        Ok(Self::Tls { config: TlsClientConfig::from_pem_files(ca, cert, key)?.on_event(on_event), server_name })
    }
}

/// RTU session state or monitoring input.
pub enum Update {
    /// Whether IEC 104 data transfer has started.
    Link(bool),
    /// One decoded monitoring point.
    Sample(Observation),
}

/// Reconnect delays: 1 s doubling to 60 s, jitter 0.5. Pinned here, not left to the library's
/// default, because it decides how a whole station area comes back after a network outage.
pub const RECONNECT: Backoff = Backoff::new(std::time::Duration::from_secs(1), std::time::Duration::from_secs(60)).with_jitter(0.5);

/// Connect to the explicitly configured RTU, receive monitoring points and reconnect after link
/// loss, waiting 1 s and doubling to 60 s, half of each wait random ([`RECONNECT`]) so a station
/// area's links do not return in step after a shared outage. The session never interrogates: a reply without a
/// time tag would withdraw a good reading. The bounded sender applies backpressure. Dropping
/// its receiver stops connection attempts and I/O. The caller validates the point map and
/// commissions every target before starting this task.
pub async fn run(endpoint: SocketAddr, transport: Transport, map: PointMap, tx: mpsc::Sender<Update>) {
    let builder = match transport {
        Transport::Plain => Client::builder(),
        Transport::Tls { config, server_name } => Client::builder().tls(&server_name, config),
    };
    // `listen` hands out no session handle, so nothing here can send a request to the station.
    let mut events = builder.session(endpoint).backoff(RECONNECT).listen();
    let receive = async {
        let mut up = None;
        while let Some(event) = events.next().await {
            let update = match event {
                SessionEvent::Connected { .. } if up != Some(true) => Update::Link(true),
                SessionEvent::Disconnected { .. } if up != Some(false) => Update::Link(false),
                SessionEvent::Station(Event::Point(point)) => Update::Sample(map.observe(point, Timestamp::now())),
                _ => continue,
            };
            if let Update::Link(state) = update {
                up = Some(state);
            }
            if tx.send(update).await.is_err() {
                return;
            }
        }
    };
    // Dropping the events, which `receive` owns, ends the session.
    tokio::select! { () = tx.closed() => {}, () = receive => {} }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iec60870::prelude::{CommonAddress, Cot, Cp56Time2a, Ioa, MeasuredFloat, Quality};
    use std::error::Error;

    type Result<T> = std::result::Result<T, Box<dyn Error>>;

    fn map() -> PointMap {
        PointMap {
            feeder: "North".into(),
            topology_revision: "v1".into(),
            source: "rtu-T1".into(),
            time_zone: TimeZone::Utc,
            points: vec![PointBinding { ca: 1, ioa: 100, target: Target::Asset("T1".into()), unit: Unit::W, direction: Some(Direction::ExportPositive) }],
        }
    }

    fn point(at: Timestamp) -> Result<Point> {
        Ok(Point {
            common_address: CommonAddress(1),
            ioa: Ioa(100),
            cause: Cot::SPONTANEOUS,
            value: Value::Float(MeasuredFloat::new(-7500.)),
            time: Some(WireTime::Cp56(Cp56Time2a::from_unix_millis(at.as_millisecond().try_into()?).ok_or("invalid fixture date")?)),
        })
    }

    #[test]
    fn validates_address_and_target_partition() -> Result<()> {
        let mut map = map();
        assert!(map.validate().is_ok());
        let mut same = map.points.first().cloned().ok_or("missing fixture point")?;
        map.points.push(same.clone());
        assert!(map.validate().is_err());
        same.ioa = 101;
        map.points = vec![same.clone(), PointBinding { ioa: 102, ..same.clone() }];
        assert!(map.validate().is_err());
        same.ioa = 0x100_0000;
        map.points = vec![same];
        assert!(map.validate().is_err());
        Ok(())
    }

    #[test]
    fn canonical_net_power_preserves_time_and_sign() -> Result<()> {
        let map = map();
        let at = "2026-05-01T12:00:04.567Z".parse()?;
        let received = at + jiff::SignedDuration::from_secs(2);
        let sample = map.observe(point(at)?, received);
        assert_eq!(sample.quality, "good");
        assert_eq!(sample.arrived_at, received);
        let m = sample.measurement(&map.source).ok_or("admission missing")?;
        assert_eq!(m.source, "rtu-T1");
        assert_eq!(m.at, at);
        assert_eq!(m.reading, Reading::Asset { asset: "T1".into(), total: Kw(7.5) });
        Ok(())
    }

    #[test]
    fn a_busbar_point_is_a_voltage_without_a_direction() -> Result<()> {
        let read = |unit: &str, direction: &str| -> Result<PointMap> {
            let point = format!(r#"{{"ca":1,"ioa":100,"target":{{"busbar":"L2"}},"unit":"{unit}"{direction}}}"#);
            Ok(serde_json::from_str(&format!(r#"{{"feeder":"West","topology_revision":"v1","source":"rtu","points":[{point}]}}"#))?)
        };
        let map = read("V", "")?;
        map.validate()?;
        let at = "2026-01-15T17:00:00Z".parse()?;
        let m = map.observe(point(at)?, at).measurement("rtu").ok_or("not admitted")?;
        assert_eq!(m.reading, Reading::Busbar { phase: Phase::L2, volts: -7500.0 }, "the engine judges the value");
        assert!(read("kW", "")?.validate().is_err(), "a voltage in kW");
        assert!(read("V", r#","direction":"import-positive""#)?.validate().is_err(), "a voltage has no direction");
        let mut power = self::map();
        for p in &mut power.points {
            p.direction = None;
        }
        assert!(power.validate().is_err(), "a power without its sign convention");
        Ok(())
    }

    #[test]
    fn reads_central_european_station_time() -> Result<()> {
        let cet = PointMap { time_zone: TimeZone::CentralEurope, ..map() };
        for (at, local) in [("2026-07-01T10:00:00Z", "2026-07-01 12:00:00.000 SU"), ("2026-01-15T10:00:00Z", "2026-01-15 11:00:00.000")] {
            let at: Timestamp = at.parse()?;
            let tag = Cp56Time2a::from_unix_millis_in(at.as_millisecond().try_into()?, TimeZone::CentralEurope).ok_or("invalid fixture date")?;
            assert_eq!(tag.to_string(), local);
            let sample = cet.observe(Point { time: Some(WireTime::Cp56(tag)), ..point(at)? }, at);
            assert_eq!((sample.quality.as_str(), sample.at), ("good", Some(at)));
        }
        // The same summer tag at a UTC station names no instant the map agreed.
        let at: Timestamp = "2026-07-01T10:00:00Z".parse()?;
        let summer = Cp56Time2a::from_unix_millis_in(at.as_millisecond().try_into()?, TimeZone::CentralEurope).ok_or("invalid fixture date")?;
        assert_eq!(map().observe(Point { time: Some(WireTime::Cp56(summer)), ..point(at)? }, at).quality, "invalid-time");
        // A mismatched zone fails visibly, never as a newer reading: a CET tag at a UTC map lies
        // in the future, a UTC tag at a CET/CEST map reads an hour old.
        let at: Timestamp = "2026-01-15T10:00:00Z".parse()?;
        let winter = Cp56Time2a::from_unix_millis_in(at.as_millisecond().try_into()?, TimeZone::CentralEurope).ok_or("invalid fixture date")?;
        assert_eq!(map().observe(Point { time: Some(WireTime::Cp56(winter)), ..point(at)? }, at).quality, "future-time");
        assert_eq!(cet.observe(point(at)?, at).at, Some(at - jiff::SignedDuration::from_hours(1)));
        // A summer tag with SU cleared, or a local time the spring change skips, is refused.
        let summer: Timestamp = "2026-07-01T10:00:00Z".parse()?;
        let tag = Cp56Time2a::from_unix_millis_in(summer.as_millisecond().try_into()?, TimeZone::CentralEurope).ok_or("invalid fixture date")?;
        assert_eq!(
            cet.observe(Point { time: Some(WireTime::Cp56(tag.with_summer_time(false))), ..point(summer)? }, summer + jiff::SignedDuration::from_hours(2))
                .quality,
            "invalid-time"
        );
        let skipped = Cp56Time2a::from_octets([0, 0, 30, 2, 29, 3, 26]); // 2026-03-29 02:30, which CET never shows
        assert_eq!(cet.observe(Point { time: Some(WireTime::Cp56(skipped)), ..point(summer)? }, summer).quality, "invalid-time");
        Ok(())
    }

    #[test]
    fn the_session_only_listens() {
        // Receive only (constitution VI, IX): `listen` returns events and no handle that could
        // send a command or an interrogation. Adding one is a decision for people.
        let source = include_str!("iec104.rs").split("#[cfg(test)]").next().unwrap_or_default();
        assert!(source.contains(".listen();"));
        for sender in [".spawn()", "Session::", "Client::connect", ".connect_async("] {
            assert!(!source.contains(sender), "iec104.rs opens a sending handle via {sender}");
        }
    }

    #[test]
    fn station_clock_reads_as_commissioned() -> Result<()> {
        let read = |text: &str| serde_json::from_value::<TimeZone>(serde_json::Value::from(text));
        assert_eq!(read("cet-cest")?, TimeZone::CentralEurope);
        assert_eq!(read("+01:00")?, TimeZone::Fixed(60));
        assert!(read("Europe/Berlin").is_err());
        let fixed = PointMap { time_zone: TimeZone::Fixed(60), ..map() };
        let at: Timestamp = "2026-07-01T10:00:00Z".parse()?;
        let tag = Cp56Time2a::from_unix_millis_in(at.as_millisecond().try_into()?, TimeZone::Fixed(60)).ok_or("invalid fixture date")?;
        assert_eq!(fixed.observe(Point { time: Some(WireTime::Cp56(tag)), ..point(at)? }, at).at, Some(at));
        // A fixed offset never writes SU.
        assert_eq!(fixed.observe(Point { time: Some(WireTime::Cp56(tag.with_summer_time(true))), ..point(at)? }, at).quality, "invalid-time");
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_or_bad_wire_measurements() -> Result<()> {
        let at = "2026-05-01T12:00:04Z".parse()?;
        let good = point(at)?;
        let map = map();
        let Some(WireTime::Cp56(time)) = good.time else { return Err("missing time".into()) };
        let [l, h, min, hour, day, month, year] = time.octets();
        let bad = [
            Point { common_address: CommonAddress(2), ..good },
            Point { ioa: Ioa(101), ..good },
            Point { time: None, ..good },
            Point { time: Some(WireTime::Cp56(Cp56Time2a::from_octets([l, h, min | 0x80, hour, day, month, year]))), ..good },
            Point { time: Some(WireTime::Cp56(Cp56Time2a::from_octets([l, h, min | 0x40, hour, day, month, year]))), ..good },
            Point { time: Some(WireTime::Cp56(Cp56Time2a::from_octets([l, h, min, hour | 0x80, day, month, year]))), ..good },
            Point { time: Some(WireTime::Cp56(Cp56Time2a::from_octets([l, h, min, hour, day, 0, year]))), ..good },
            Point { value: Value::Float(MeasuredFloat::new(f32::INFINITY)), ..good },
            Point { value: true.into(), ..good },
            Point { cause: Cot::SPONTANEOUS.test(), ..good },
            Point { cause: Cot::SPONTANEOUS.negative(), ..good },
            Point { cause: Cot::REQUEST, ..good },
        ];
        for bad_point in bad {
            let observation = map.observe(bad_point, at);
            assert!(!observation.admitted);
            assert!(observation.measurement(&map.source).is_none());
        }
        for flag in [1, 2, 16, 32, 64, 128] {
            let bad_point = Point { value: Value::Float(MeasuredFloat::new(1.).with_quality(Quality::from_bits(flag))), ..good };
            let sample = map.observe(bad_point, at);
            assert!(sample.quality.contains(&format!("0x{flag:02X}")));
            assert!(sample.measurement(&map.source).is_none());
        }
        assert!(!map.observe(good, at - jiff::SignedDuration::from_millis(1)).admitted);
        Ok(())
    }
}
