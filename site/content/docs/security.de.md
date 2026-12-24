+++
title = "Sicherheit"
description = "Sicherheitsmaßnahmen des FMS: Schutz vor falschen Massenreduzierungen, hashverkettetes Nachweisprotokoll, signierte Webhooks, TLS 1.3 und MSB-Laborzugänge."
weight = 33

[extra]
seo_title = "Sicherheit eines § 14a-Steuerungssystems"
group = "engine"
+++

| Bedrohung | Maßnahme |
|---|---|
| Falsche Massenreduzierung | Prüfung der Mindestleistung, Qualitätsprüfung der Schätzung und eine Obergrenze für gleichzeitige Änderungen |
| Ein Sensor meldet unplausible oder widersprüchliche Last | 5-σ-Innovationstest auf Werte der Ortsnetzstation, Sicherungsplausibilität für Zähler, der Alarm `Inconsistent` |
| Eine rechtswidrige Konfiguration | `RuleSet::validate` gegen BK6-22-300 und die FNN-Hinweise |
| Eine synchrone Freigabe | Schrittweise Rücknahme in 15-Minuten-Slots, mit Hysterese |
| Eine veraltete Bestätigung | Zuordnung zur aktuellen Nachricht der Ressource. Ein Feldeinsatz braucht zusätzlich authentifizierte Rückmeldungen der Partner. |
| Ein umgeschriebenes Protokoll | SHA-256-Kette mit unabhängig aufbewahrtem Kopfwert |
| Ein Kunde sieht Daten eines anderen | Anschlussbezogene Dokumentation und aggregierte Veröffentlichungsdaten |
| Manipulierte Eingabedateien | Eingabespezifische Größengrenzen und Schemavalidierung |
| Ein gefälschtes oder wiedereingespieltes Angebot | Standard-Webhooks-Signatur mit dem Secret des Anbieters innerhalb von 300 s, Absender des Dokuments an den signierenden Anbieter gebunden, Deduplizierung über (sender, source, id) |
| Ein nach Zustellung umgeschriebenes Angebot | Ein Eingang, an den nur angehängt wird: Ein weiteres Ereignis unter bekanntem Schlüssel wird abgewiesen, das erste bleibt |
| Eine Handlung, für die niemand einsteht | Jede Anforderung, jeder Auftrag, jede Abrechnung und jede Löschbestätigung nennt die Person (`authid`); hinter einem Proxy protokolliert der Desk, wer was geöffnet hat |

Der Code verbietet `unsafe` und untersagt `unwrap`, `expect`, `panic` und Indexzugriffe. Wie Sie
eine Schwachstelle melden, steht in der
[Sicherheitsrichtlinie](https://github.com/hupe1980/fms/blob/main/SECURITY.md).

## Marktpartner und Bedienpersonal {#market-partners-and-operators}

`fmsd market` spricht ausschließlich TLS 1.3 und bevorzugt für den Schlüsselaustausch das
Post-Quanten-Hybridverfahren X25519MLKEM768; der Webhook-Client von fmsd ebenso. Ein Anbieter
authentifiziert eine Zustellung mit seiner Standard-Webhooks-Signatur, einen Registerabruf mit
einem Client-Zertifikat, das auf genau eine Partei festgelegt ist; keiner der beiden Zugänge
öffnet den jeweils anderen Weg. Secrets liegen in Umgebungsvariablen, die die Parteiendatei
benennt, und keine Antwort, keine Logzeile und kein Metrik-Label enthält ein Secret, eine Signatur
oder eine Anbieter-ID. Ein authentifizierter Anbieter kann den Eingang dennoch mit verschiedenen
Ereignissen füllen: Anbieter sind vertraglich gebunden und registriert,
`fms_market_deliveries_total` zählt jedes Ergebnis, und wer aus der Parteiendatei entfernt wird,
ist ab dem nächsten Neustart ausgeschlossen.

Die Strangkarte wird allein aus dem Strangmodell gezeichnet. Der Desk lädt keine Kartenkacheln,
und seine Content Security Policy (`default-src 'none'`, `connect-src 'self'`) lässt ihn nichts von
anderswo laden, sodass kein Kartenanbieter erfährt, wo das Netz liegt oder was sich ein
Netzbetreiber ansieht. Platziert werden nur Betriebsmittel: Eine Liegenschaft hat in fms nirgends
eine Koordinate, und die Karte zeigt, wie viele Liegenschaften ein Knoten versorgt, nie wo sie
liegen.

Im Desk vertraut `--identity-header` dem Header des Proxys nur zusammen mit dem Token an einem
Loopback-Listener. Ein Name ist ein einzelner druckbarer Wert von höchstens 128 Byte, sodass ein
Header keine Zugriffszeile fälschen kann.
[Bedienperson benennen](@/docs/operator.de.md#name-the-operator)

## Zugang und Nachweise des Entwicklungs-MSB {#development-msb-credential-and-evidence}

Der Entwicklungs-MSB läuft mit `fms-lab msb-peer` auf Loopback; das Labor erzeugt die Zugänge und
betreibt die synthetische Steuerung. Sein lokales TLS-Profil verwendet getrennte
Endzertifikate für Steuerung und MSB. Beide Empfänger verlangen TLS-1.3-Client-Authentifizierung
und legen das erwartete Endzertifikat fest. Jeder Sender prüft zusätzlich Servernamen,
CA-Kette und das genaue Endzertifikat und baut für jede Anfrage einen neuen Handshake auf. Erzeugte
private Schlüssel bleiben im Verzeichnis der jeweiligen Rolle; wählen Sie ein übergeordnetes
Verzeichnis, das nur Ihrem Betriebssystemkonto gehört, besonders unter Windows, wo der Dateizugriff
der ACL des Verzeichnisses folgt. Das reine HTTP-Profil verwendet einen Bearer-Zugang in
`FMS_MSB_DEMO_TOKEN`. Beide Rollen binden an IPv4-Loopback, verbinden sich mit einem festen
Loopback-Port und schalten Weiterleitungen und HTTP-Proxys ab. Der Prüfzugang hat ein eigenes
`FMS_REVIEW_TOKEN`. Bewahren Sie den ausgegebenen letzten Kopfwert unabhängig auf, um den genauen
Austausch später zu prüfen.

Dieses Profil dient der lokalen Übung. Für eine Feldanbindung vereinbaren Sie
Gegenstellen-Authentifizierung und Bedeutung der Rückmeldungen mit Netzbetreiber und MSB, verwalten
Ihr eigenes Vertrauensprofil und Ihre Zugänge und beschaffen unabhängige Nachweise der Ausführung.
[Lokaler Austausch](@/docs/protocol-lab.de.md#run-a-controller-and-a-development-msb)

Das Control-Measures-Schema verweist Implementierer auf die separaten BDEW-Leitfäden zu API,
Transport und Verzeichnisdienst für die ab 6. Juni 2025 geltenden Regeln. Halten Sie die jeweils
anzuwendenden Ausgaben fest, wenn Sie eine Partneranbindung qualifizieren.
[Control Measures v1](https://github.com/EDI-Energy/api-electricity/blob/1.0.0/api/controlMeasures/controlMeasuresV1.yaml) · [BDEW-Dokumentenverzeichnis](https://www.bdew-mako.de/documents)
