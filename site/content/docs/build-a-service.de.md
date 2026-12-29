+++
title = "Einen eigenen Dienst bauen"
description = "Eigene Dienste auf den Rust-Crates von fms bauen: typisierte CloudEvents, signierte Webhooks, Probes und Metriken, Geheimnisse, sauberes Beenden."
weight = 42

[extra]
seo_title = "Energiedienst in Rust mit CloudEvents und Webhooks bauen"
group = "reference"
+++

`fmsd` ist eine Möglichkeit, fms zu betreiben. Ein Dienst an der Ortsnetzstation, ein Gateway zu einem anderen Leitsystem oder ein Abnehmer der Vorfälle von fms lässt sich aus denselben veröffentlichten Crates bauen:

| Crate | Was es bereitstellt |
|---|---|
| `fms-core` | Die Entscheidungslogik: `Engine::step(input, now)`, Mindestleistungen, Begrenzungen, das Nachweisprotokoll. [Bibliothek](@/docs/library.de.md) |
| `fms-adapters` | CGMES-Import, IEC-104-Telemetrie über IEC 62351-3, Control Measures, OpenADR |
| `fms-events` | Die Ereignistypen von fms mit `dataschema`, Klassifizierung und JSON Schema; CloudEvents-Umschläge |
| `fms-service` | Geheimnisse, Standard Webhooks, Probes und OpenMetrics, ein Posteingang, eine Zugangsprüfung, eine Uhr, Problem-Dokumente nach RFC 9457 |

## Den Heartbeat starten {#run-the-heartbeat}

Das Beispiel `heartbeat` ist ein vollständiger Dienst in einer Datei: Einmal pro Minute sendet er ein signiertes CloudEvent an einen Empfänger. Starten Sie einen Empfänger, dann den Dienst:

```sh
python3 -m http.server 8788 &   # beliebiger HTTP-Empfänger; dieser antwortet auf POST mit 501, was der Dienst protokolliert
HEARTBEAT_SECRET=whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw \
HEARTBEAT_URL=http://127.0.0.1:8788/ \
cargo run -p fms-service --example heartbeat
curl -s http://127.0.0.1:9464/readyz       # ready
curl -s http://127.0.0.1:9464/metrics      # heartbeat_build_info, heartbeat_deliveries_total
```

`heartbeat_deliveries_total` zählt die Zustellungen, die der Empfänger mit 2xx angenommen hat. `HEARTBEAT_OPS` verlegt den Probe-Endpunkt weg von `127.0.0.1:9464`. Der Dienst beendet sich sauber bei Strg-C oder SIGTERM, und `/readyz` antwortet vorher mit 503.

## Was die einzelnen Teile tun {#what-each-part-does}

**Ereignisse deklarieren.** Ein Ereignistyp ist eine Konstante: sein Name, die URI seines Schemas (absolut, ohne Fragment), die niedrigste Klassifizierung, die er tragen darf, und ob er eine Person betrifft. `Envelope::new(&TYPE, id, source, subject, time, data, actor).build()` baut das Ereignis; das Subject ist zugleich der Partitionsschlüssel, eine Klassifizierung unterhalb der des Typs wird zurückgewiesen, und eine Person, die das Ereignis verursacht hat, steht in `authid`.

```rust,ignore
const HEARTBEAT: EventType = EventType {
    name: "com.example.station.heartbeat",
    dataschema: "https://example.com/schemas/events/v1/com.example.station.heartbeat.json",
    classification: Classification::Internal,
    personal: None,
};
```

**Ereignisse von fms lesen.** `fms_events::envelope::open_as(&fms_events::INCIDENT_OPENED, body)` liest ein strukturiertes CloudEvent innerhalb der Grenzen von cloudevents-kit und weist einen anderen Typ zurück, ebenso eine fehlende Zeit, ein fehlendes Subject oder einen fehlenden Partitionsschlüssel sowie eine unbekannte oder zu niedrige Klassifizierung. `fms_events::schema(&t)` liefert das JSON Schema, gegen das die Daten zu prüfen sind.

**Geheimnisse aus Protokollen heraushalten.** `fms_service::secret("NAME")` liest `NAME` oder die Datei, auf die `NAME_FILE` zeigt (ein eingebundenes Secret), und lehnt ab, wenn beide gesetzt sind. Ein `Secret` wird als `***` ausgegeben.

**Signieren und prüfen.** `webhook::Keys::parse(var, value)` nimmt ein bis vier `whsec_`-Geheimnisse, durch Leerzeichen getrennt. `sign` schreibt je Geheimnis eine Signatur in den Header, sodass ein Empfänger auch während eines Schlüsselwechsels weiterarbeitet; `webhook::check` und `Keys::verify` weisen eine Zustellung zurück, die mehr als 300 s abweicht oder mit keinem der Geheimnisse signiert ist, bevor Sie ihren Inhalt parsen.

**Probes und Metriken.** `Ops::new(Build { prefix, version, command }, register)` und `ops::listen(addr, &ops)` stellen `/livez`, `/readyz` und `/metrics` auf einem eigenen Endpunkt bereit. Fügen Sie Ihrem Router die Middleware `ops::track` hinzu, um Anfragen nach Routenvorlage zu zählen, nie nach Pfad.

**Ein Posteingang.** `inbox::Inbox::open(path)` hält eine JSON-Lines-Datei, an die nur angehängt wird, für einen Prozess. `offer(sender, event, received)` antwortet mit `Accepted`, `Duplicate` oder `Conflict`, geschlüsselt nach Absender, `source` und `id`, und hat vor der Antwort auf Platte geschrieben.

**Eine verstellbare Uhr.** Fragen Sie `Clock` einmal je Schritt nach der Zeit und geben Sie sie an die Entscheidungslogik weiter. `Clock::simulated(at)` steht still, bis Sie sie mit `set` oder `advance` verstellen; so lässt sich eine Abendspitze mittags proben.

**MCP und TLS** (Features `mcp` und `tls`). `mcp::service(factory)` stellt einen rmcp-Handler über Streamable HTTP ohne Sitzungen bereit. Geben Sie `mcp::supported_revisions()` aus `supported_protocol_versions` des Handlers zurück, damit nur Protokollrevisionen gesprochen werden, die Sie gewählt haben, und nicht alle, die ein neueres rmcp kennt. Betreiben Sie ihn hinter der Zugangsprüfung. `tls::server(dir)` liest `cert.pem`, `key.pem` und `ca.pem` in eine TLS-1.3-Konfiguration auf aws-lc-rs, die den Post-Quanten-Schlüsselaustausch X25519MLKEM768 bevorzugt.
