+++
title = "Arbeitsplatz für den Netzbetrieb"
description = "Der Leitstand-Desk von fmsd: Strangtopologie, Messverläufe, Vorfälle mit Nachweis, Stationsverzeichnis, Webhooks, Löschanfragen und Probes."
weight = 10

[extra]
seo_title = "Leitstand-Desk für Engpässe im Niederspannungsnetz"
group = "operate"
+++

Der Leitstand-Desk (`fmsd serve`) ist ein schreibgeschützter Arbeitsplatz auf Loopback. Er zeigt die Topologie und die Betriebsmittel eines Strangs, seine Messwerte und jeden Vorfall mit dem zugehörigen Nachweisdatensatz. Beginnen Sie mit einer mitgelieferten Aufzeichnung oder öffnen Sie Ihren eigenen Strang. [Strang importieren](@/docs/feeder-import.de.md) · [In Betrieb nehmen und wiedergeben](@/docs/feeder-replay.de.md) · [Eine Ortsnetzstation live beobachten](@/docs/telemetry.de.md) · [Einen Protokollaustausch proben](@/docs/protocol-lab.de.md)

## Zurechtfinden {#find-your-way}

| Taste | Wirkung |
|---|---|
| <kbd>⌘ K</kbd> oder <kbd>Strg K</kbd> | Vorfälle, Netzanschlüsse, Stationen und Anlagen suchen oder in einen Bereich springen |
| <kbd>g</kbd>, dann ein Buchstabe | In einen Bereich wechseln; <kbd>?</kbd> nennt die Buchstaben |
| <kbd>/</kbd> | In dieser Ansicht suchen |
| <kbd>?</kbd> | Die Tasten dieser Ansicht zeigen |
| <kbd>Esc</kbd> | Schließen oder einen Schritt zurück |

Der Desk spricht Deutsch, und Englisch, wenn der Browser es verlangt. `?lang=de` oder `?lang=en` in der
Adresse legt es fest. Er folgt den Systemeinstellungen für hell, dunkel und hohen Kontrast. Was der
Dienst aufgezeichnet hat, etwa Gründe und Diagnosen, steht dort, wie es geschrieben wurde.

![Der Vorfall am Anschluss H304c im dunklen Design: seine geschützte Mindestleistung von 7,56 kW und der verknüpfte Bestätigungsdatensatz.](../../../images/operator-desk-dark.png)

## Messverlauf prüfen {#inspect-a-measurement-trend}

```sh
fmsd serve --demo feeder-trends --port 0
```

Öffnen Sie in der Netzübersicht **Messverlauf ansehen**. Wählen Sie unter **Messkanal** den Kanal **H1 · Premises · premises-meter**. Der Desk zeigt Berliner Zeit. Um 13:06 hat der Zähler null gemessen. Um 13:14 hat er 11 kW eingespeist, angezeigt als **−11 kW**. Die Beobachtung wurde um 13:18 zurückgezogen, der nächste Messwert von H1 kam um 13:26. Wählen Sie **T1 · Grid asset · station-meter**, um zu sehen, was der Transformator im selben Zeitraum gemeldet hat.

![Riverside H1 um 13:14. Die ausgewählte Beobachtung beträgt −11 kW. Eine gestrichelte Rückzugsmarke und eine Lücke erscheinen, bevor der Zähler wieder positive Leistung meldet.](../../../images/measurement-trend.png)

Wählen Sie einen Punkt im Diagramm aus oder nutzen Sie die Pfeiltasten auf **Ereignis untersuchen**. **Genaue Messwerte** zeigt die vorzeichenbehafteten kW, den Ereigniszeitpunkt, den Zeitpunkt der Annahme und den Quelldatensatz. Der Desk hält die letzten 120 Ereignisse je Kanal vor und zeigt deren Anzahl an. Eine Qualitätslücke hat keinen Zahlenwert. Leistungsbegrenzungen und Quittungen erscheinen im Nachweis des Vorfalls.

`fmsd example feeder-trends --out riverside.json` schreibt dieselben Messwerte als portable Eingabe. Ein Protokoll, das nur Befehle enthält, kann Entscheidungen erklären, hat aber keine Messwerte zum Darstellen.

## Steuerbarkeit einer Anlage prüfen {#review-a-plant-s-controllability}

Wählen Sie **Anlagenprüfungen** in einem mitgelieferten Strang-Desk oder starten Sie direkt mit dem Solartest: `fmsd serve --demo plant-response --port 0`. Im Anlagenverzeichnis finden Sie den Solarpark Linden unter `PV-17` und den Batteriespeicher Hafen unter `BESS-04`. Jede Prüfung zeigt die angeforderte Einspeisung, den Zähler an der Anlagengrenze und die Istwertabfrage. Wählen Sie **Fehlende Messwerte** unter **Demofälle vergleichen**, um zu sehen, was sich allein aus einer Quittung und einem Messwert nach der Wiederherstellung belegen lässt. [Prüfung einer einzelnen Anlage](@/docs/steuerbarkeitscheck.de.md)

## Aufgezeichnete Teilzustellung untersuchen {#inspect-a-recorded-partial-delivery}

```sh
fmsd serve --demo partial-delivery --port 0
```

In einem Checkout ohne installierten Dienst führen Sie `cargo run --locked --release -p fmsd -- serve --demo partial-delivery --port 0` aus. Öffnen Sie die ausgegebene Untersuchungs-URL oder wählen Sie in der Netzübersicht **Teillieferung untersuchen**. Öffnen Sie unter **Reaktion des Strangs** die Originalantwort jedes Ziels. Der Entwicklungs-MSB hat die Begrenzung auf 7,56 kW für **ems-1** mit `unable` beantwortet und für **ems-2** die Begrenzung auf 4,2 kW als erfolgreich gemeldet. Der nächste synthetische Messwert von T1 beträgt 30,2 kW: weniger als 35 kW, aber weiterhin über dem Bemessungswert von 26 kW. Das anfängliche HTTP 202 belegt nur die technische Annahme; jeder spätere Callback meldet das Ergebnis eines Auftrags. [Control Measures v1 – Schnittstellenvertrag](https://github.com/EDI-Energy/api-electricity/blob/1.0.0/api/controlMeasures/controlMeasuresV1.yaml)

![Feeder response in der mitgelieferten Wiedergabe. Datensatz 9 enthält die Ablehnung, Datensatz 15 die erfolgreiche Antwort. Datensatz 17 ist der nächste Messwert von T1.](../../../images/partial-delivery.png)

Öffnen Sie den zweiten EMS-Vorfall und wählen Sie unter **Nachweis der Begrenzung** den Eintrag **Netzanschluss H2 ansehen**. Der registrierte Netzanschluss öffnet sich mit seiner EMS-Zuordnung und der SR-ID **C1137355949**. **Konfiguration** zeigt das Regelwerk und die Grenze für gleichzeitige Schaltungen dieses Laufs. Der Dienst prüft den mitgelieferten Nachweis und das Strangmodell, bevor er die Aufzeichnung öffnet. Um neue Protokollnachrichten zu senden, führen Sie die Übung mit zwei Prozessen aus. [Steuerung und MSB ausführen](@/docs/protocol-lab.de.md#rehearse-partial-delivery-to-two-ems-targets)

## Kommunikationsausfall nachvollziehen {#explore-the-channel-outage}

```sh
fmsd serve --demo
```

Ist `fmsd` nicht installiert, [bauen Sie es aus dem Quellcode](@/docs/getting-started.de.md#build-from-source). Der Arbeitsplatz öffnet sich mit der **Netzübersicht**. Jeder Abgang zeigt die Anzahl der Leitungsabschnitte und der registrierten Netzanschlüsse in seinem Zweig; das kleine Schaltbild hebt den Versorgungsweg zum gewählten Knoten hervor. **Leitung oder Knoten finden** springt zu einer ID, **Supply path** wechselt zu einem beliebigen vorgelagerten Knoten und **Netzanschlüsse an diesem Knoten ansehen** öffnet das lokale Register. Die Bemessungswerte der Leitungen stammen aus dem Modell. Das Vorfalldiagramm zählt die aufgezeichneten Eröffnungen über den gesamten Datenstand.

| Ansicht | Was Sie tun können |
|---|---|
| **Stammdaten** | Nach einem Netzanschluss, Knoten, Gerät, Steuerziel oder einer SR-ID suchen. Einen Netzanschluss aufklappen, um seinen Bemessungswert, die installierten Geräte und die direkte oder EMS-Zuordnung zu sehen. |
| **Konfiguration** | Die Topologie- und Zuordnungsstände, das Regelwerk, die Auslastungsschwelle und die Zeiteinstellungen dieser Wiedergabe einsehen. Um eine Änderung zu prüfen, bearbeiten Sie eine Kopie des Exports, führen `fmsd commission` aus und öffnen das überarbeitete Paket. |
| **Vorfälle** | Einen aufgezeichneten Zustand oder eine Leistungsbegrenzung bis zu Entscheidung, Ergebnis und Nachweis verfolgen. |

Das Netzmodell stammt aus der Demo oder einem geprüften Strangpaket. Mit einem Nachweisprotokoll allein zeigt der Desk die aufgezeichneten Vorfälle und erklärt, wie das Modell geladen wird.

Für einen spannungsbegrenzten Strang öffnen Sie das Beispiel West: Die aufgezeichnete Entscheidung nennt den Knoten, dessen geschätzte Spannung die Schwelle überschritten hat, und die Ressource, deren Wirkleistung FMS begrenzen wollte. [Die Spannungsentscheidung nachvollziehen](@/docs/telemetry.de.md#locate-a-voltage-drop)

![Netzübersicht mit dem Transformator und vier Abgängen. Jeder Abgang verweist auf seinen nachgelagerten Knoten.](../../../images/feeder-overview.png)

Öffnen Sie **Vorfälle**. Die Wiedergabe endet während eines Kommunikationsausfalls; ihre Zeitstempel gehören zur Wiedergabe. Suchen Sie nach **H304c** und wählen Sie die bestätigte Leistungsbegrenzung aus. Die angeforderte Begrenzung und die geschützte Mindestleistung betragen beide 7,56 kW. Öffnen Sie den Nachweisdatensatz **#80**, um die Quittung zu sehen. **Link kopieren** öffnet diesen Datensatz direkt für eine andere berechtigte Person. Auf einem schmalen Bildschirm führt **Vorfallregister** zur gefilterten Liste zurück. Für eine Übergabe drucken Sie aus dem Browser.

![Der Leitstand-Desk mit dem Netzanschluss H304c, seiner geschützten Mindestleistung von 7,56 kW und dem verknüpften Bestätigungsdatensatz](../../../images/operator-desk.png)

## Ortsnetzstation und Strang wählen {#choose-a-station-and-feeder}

Ein mit `--stations FILE` gestarteter Desk stellt unter `/stations` ein Verzeichnis bereit. Suchen Sie nach Ortsnetzstation, Strangname oder ID; jeder Treffer zeigt die Station, die Strang-ID und das Ziel. Wählen Sie einen Strang, um seine Netzübersicht zu öffnen. Das Ziel prüft die gewählte ID gegen seine geladene Wiedergabe, bevor es Nachweise zeigt. Die Zurück-Taste des Browsers stellt Suche, Seite und ausgewählte Zeile wieder her.

![Zwei Ortsnetzstationen namens North und South haben jeweils einen Abgang Outgoing 1. Jede Zeile zeigt ihre eigene Strang-ID und ihr Ziel.](../../../images/station-directory.png)

Um zwei Stationen auszuprobieren, führen Sie Folgendes in einem leeren Verzeichnis aus. Die Probe verwendet für jeden Desk eine andere Zugangsberechtigung.

```sh
fmsd example stations --out stations.json
FMS_REVIEW_TOKEN=north-demo fmsd serve --demo --feeder N-01 --stations stations.json --port 8787
```

Starten Sie den zweiten Desk in einem weiteren Terminal:

```sh
FMS_REVIEW_TOKEN=south-demo fmsd serve --demo --feeder S-01 --port 8788
```

Öffnen Sie `http://127.0.0.1:8787/stations` und melden Sie sich als `operator` mit dem Passwort `north-demo` an. Beide Stationen haben einen Abgang **Outgoing 1**. Suchen Sie nach **South**, öffnen Sie **S-01** und melden Sie sich am Ziel mit `south-demo` an; die Überschrift lautet **S-01**. Um eine geänderte Zuordnung zu proben, starten Sie den zweiten Desk mit `--feeder S-02` neu und öffnen **S-01** erneut aus dem Verzeichnis.

Ersetzen Sie im Betrieb die Beispielbezeichnungen, Origins und Zugangsdaten durch Ihre eigenen. Geben Sie jedem Strang eine im Verzeichnis eindeutige ID, die dem Feld `feeder` des Pakets entspricht (bei einem Nachweisprotokoll dem Wert von `--feeder`). Verwenden Sie `/` für den bereitstellenden Desk und für jeden entfernten Desk einen eigenen HTTPS-Origin; einfaches HTTP wird nur auf numerischem Loopback akzeptiert. Starten Sie den bereitstellenden Desk nach einer Änderung des Manifests neu. Wer dessen Wiedergabe lesen darf, kann das gesamte Verzeichnis lesen.

Ein Manifest der Version 1 umfasst bis zu 256 Ortsnetzstationen und 1.024 Stränge in höchstens 512 KiB. Die Suche zeigt 25 Stränge je Seite in Manifestreihenfolge; **Ergebnisseite des Stationsverzeichnisses** springt zu einem Bereich. Das Verzeichnis sagt, wo ein Strang bereitgestellt wird, nicht ob er erreichbar ist oder wie sein Netzzustand ist. REST-Clients lesen `GET /api/v1/stations`, MCP-Clients rufen `list_stations` auf demselben authentifizierten Host auf.

## Größere Topologie erkunden {#explore-a-larger-topology}

Die eingebaute Demo hat vier Abgänge mit 8, 8, 7 und 9 Leitungsabschnitten. Suchen Sie nach `B4N09` und drücken Sie die Eingabetaste, um zum Ende des längsten zu springen. Ein Strangpaket umfasst einen Transformator, bis zu 256 radiale Leitungsabschnitte und 128 registrierte Netzanschlüsse. Ein Netz mit parallelen Versorgungswegen, Schaltzuständen oder mehreren Ortsnetzstationen braucht ein umfassenderes elektrisches Modell.

Aus einem Checkout erzeugen Sie für eine andere Netzform das städtische Niederspannungsnetz aus SimBench:

```sh
just venv
just simbench-example urban.json
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
cargo run --release -p fmsd -- serve --bundle urban.json
```

Das Skript liest das öffentliche Netz `1-LV-urban6--0-no_sw` lokal ein: 7 Abgänge und 57 Abschnitte, mit je einem beispielhaften Anschluss an jedem der 53 belegten Lastknoten. Topologie und Leitungsparameter stammen aus SimBench; die Bemessungswerte der Anschlüsse sind Beispiele, Messwerte gibt es keine. [SimBench-Datensatz und Dokumentation](https://github.com/e2nIEE/simbench) · [Methodik des Benchmarks](https://doi.org/10.3390/en13123290)

![Städtisches Benchmarknetz mit dem Versorgungsweg zu Knoten 24 über fünf Leitungsabschnitte und der Anzahl weiter nachgelagerter Netzanschlüsse.](../../../images/simbench-topology.png)

## Begründung einer Begrenzung lesen {#read-why-a-limit-was-set}

Öffnen Sie einen Vorfall mit Leistungsbegrenzung und klappen Sie unterhalb des Befehlsnachweises **Warum diese Begrenzung?** auf. Die Erklärung liest den eröffnenden Nachweisdatensatz des Vorfalls und nennt der Reihe nach:

- die Begrenzung, ihr Ziel, die Steuerungsart, den Entscheidungszeitpunkt und das Ablaufdatum;
- den Auslöser: die Schätzung für das überlastete Betriebsmittel (± eine Standardabweichung, mit ihrer Qualität) gegenüber der Entscheidungsschwelle und die nötige Entlastung;
- wie viele Messwerte aus wie vielen Quellen in die Schätzung eingingen und wann sie gemessen wurden;
- die geschützte Mindestleistung mit ihrer Berechnung und der Ziffer aus Anlage 1 (Ziff. 4.5.1 oder 4.5.2), sofern der Datensatz sie enthält;
- das Regelwerk und die Sequenznummer im Nachweisprotokoll.

Jede Zahl wird aus dem Datensatz übernommen, nichts wird neu berechnet. Wurde ein Vorfall nicht mit einer Begrenzung eröffnet, sagt die Erklärung das.

### Wenn eine Begrenzung nicht eingehalten wird {#limit-not-kept}

**Begrenzung nicht eingehalten** öffnet sich, wenn der eigene Zähler eines Anschlusses nach fünf Minuten noch mehr als die Begrenzung zeigt. Der Vorfall nennt Begrenzung und Messwert und bleibt offen, bis ein Messwert die Begrenzung einhält. FMS verlangt das Fehlende von den anderen Haushalten. Prüfen Sie der Reihe nach: Hat der MSB den Auftrag bestätigt, gehört der Zähler zu diesem Ziel, und steuert der Energiemanager das Gerät, das gerade bezieht? [Wie FMS Entlastung zählt](@/docs/decision.de.md#delivered)

REST-Clients lesen dieselbe Erklärung unter `GET /api/v1/incidents/{id}/explanation`; MCP-Clients rufen `explain_limit` mit `{"incident": "<id>"}` auf (Stufe `read`). Das JSON enthält die strukturierten Felder und den Text als deutsche (`de`) und englische (`en`) Sätze. Es liegt hinter derselben Zugangsprüfung wie die Vorfalldetails; ein unbekannter Vorfall ergibt 404.

## Leitstelle oder KI-Client anbinden {#integrate-a-control-room-or-ai-client}

| Lesen | REST | MCP |
|---|---|---|
| Topologie, Stände und Regelwerk | `GET /api/v1/feeder` | `get_feeder` |
| Bestand der Netzanschlüsse | `GET /api/v1/premises` | `list_premises` |
| Vorfälle | `GET /api/v1/incidents` | `list_incidents` |
| Ein Vorfall | `GET /api/v1/incidents/{id}` | `get_incident` |
| Begründung einer Begrenzung | `GET /api/v1/incidents/{id}/explanation` | `explain_limit` |
| Stationsverzeichnis | `GET /api/v1/stations` | `list_stations` |

Netzanschlüsse akzeptieren `q` für die Textsuche, `node` zum Filtern nach Netzknoten und `premises` für eine exakte ID unter Beachtung der Groß- und Kleinschreibung. Vorfälle akzeptieren `q` (etwa `q=H304c`), um vor der Seitenaufteilung Netzanschlüsse, Zustände und Ergebnisse zu durchsuchen. Listen liefern bis zu 25 Einträge je Seite; folgen Sie `next_offset` mit `?offset=N`. Der MCP-Endpunkt ist Streamable HTTP unter `/mcp` und nimmt dieselben Argumente; jedes Werkzeug liest nur. Der Vertrag liegt unter `/openapi.json`.

Beide authentifizieren sich mit `Authorization: Bearer $FMS_REVIEW_TOKEN`. Alle Leser einer Instanz teilen sich denselben Strang. Um Links nach außen zu teilen, terminieren Sie TLS an Ihrem Reverse-Proxy, setzen `--public-origin https://fms.example.org` und reichen diesen Host-Header unverändert durch.

Der Hash des eröffnenden Datensatzes identifiziert einen Vorfall über eine Wiedergabe und ihre Fortsetzungen hinweg. Eine Freigabe, ein Übergang in den Ruhezustand oder ein ersetzender Befehl beendet ein Begrenzungsintervall. Wiederhergestellte Kommunikation, wiederhergestellte Daten und eine behobene Unterdeckung schließen ihren jeweiligen Zustand. Eine abgelehnte Beobachtung oder Meldung ist ein Zeitpunkt. Eine Zustellquittung bedeutet, dass der Transport gelungen ist. Ein bestätigter Übergang belegt eine Quittung; was sie über die Ausführung beweist, hängt vom vereinbarten MSB-Profil und von unabhängigen Nachweisen aus dem Feld ab.

## Signierte Übergabe ausprobieren {#try-the-signed-handoff}

Führen Sie in einem Checkout Folgendes in einer Shell aus. Der Referenzempfänger speichert angenommene Ereignis-IDs in `leitstelle.sqlite` in seinem Arbeitsverzeichnis.

```sh
export FMS_WEBHOOK_SECRET="whsec_$(openssl rand -base64 32)"
python3 services/fmsd/examples/leitstelle.py &
fmsd serve --demo --webhook http://127.0.0.1:8788/events --cursor ./review.cursor
```

Öffnen Sie den Empfänger unter `http://127.0.0.1:8788/` und verfolgen Sie eine Meldung bis zu ihrem Nachweis. Jede Eröffnung und jeder Abschluss eines Vorfalls erzeugt ein CloudEvent mit stabiler ID und dem Typ `de.fms.incident.opened` oder `de.fms.incident.resolved`. Sein `dataschema` nennt das geschlossene JSON-Schema des Ereignisses ([opened](https://hupe1980.github.io/fms/schemas/events/v1/de.fms.incident.opened.json), [resolved](https://hupe1980.github.io/fms/schemas/events/v1/de.fms.incident.resolved.json)). Es ist als `internal` eingestuft: Ein Vorfall nennt einen Strang, nie eine Person. Der Empfänger prüft den signierten Inhalt und den Zeitstempel und entfernt dann Duplikate anhand von Quelle und ID.

Die Signatur folgt [Standard Webhooks](https://www.standardwebhooks.com/); jeder Schlüssel ist 24 bis 64 Byte lang. Für einen Schlüsselwechsel ohne Unterbrechung setzen Sie `FMS_WEBHOOK_SECRET` auf das neue und das alte Geheimnis, getrennt durch ein Leerzeichen: Jede Zustellung trägt dann eine Signatur je Geheimnis, bis Sie das alte entfernen. Der Sender wiederholt in Reihenfolge, bis er eine 2xx-Antwort erhält. Bewahren Sie Protokoll und Cursor zusammen auf, um nach einem Neustart fortzusetzen; ein neuer Cursor beginnt von vorn. Die API meldet den Zustellfortschritt unter `source.webhook`.

## Löschanfrage beantworten {#answer-an-erasure}

Löscht der Messstellenbetreiber oder ein Aggregator eine Person, sendet er ein `erasure@1`-Ereignis, das sie über Referenzen nennt, die fms erhalten hat, etwa ein EMS-Ziel, eine Marktressource oder einen Gerätebetreiber. Beantworten Sie es dort, wo die Exporte und Nachweise liegen:

```sh
fmsd erasure erasure.json --export feeder.json --evidence evidence.jsonl --actor dpo.weber > confirmation.json
```

fms hält Netzanschlüsse, keine Personen. Es gleicht die Referenzen per ID mit jedem Netzanschluss in den Exporten ab (seiner ID, den Steuerzielen, Marktressourcen, Geräten und Gerätebetreibern) und mit jedem Datensatz in den geprüften Protokollen. Es liest zuerst das Ereignis: Ein Ereignis mit einem anderen `dataschema` oder einer unbekannten Einstufung wird abgelehnt. Felder, die das Profil nicht kennt, werden übersprungen und nie gespeichert. Exporte und Protokolle werden nie verändert. `--actor` (oder `FMS_ACTOR`) nennt Sie im Feld `authid` der Bestätigung; wiederholen Sie `--export` und `--evidence` für jede Datei.

| Was fms hält | Exit-Code | Antwort |
|---|---|---|
| einen Netzanschluss in einem Export | 3 | `pending`, die endgültige Antwort `expected_by` einen Monat später (änderbar mit `--expected-by`); stderr nennt den Export und den zu entfernenden Netzanschluss |
| eine Begrenzung des Netzanschlusses, die in den letzten zwei Jahren endete | 0 | `retained` bis zwei Jahre nach der letzten, nach Art. 17 Abs. 3 lit. b DSGVO in Verbindung mit BK6-22-300 Anlage 1 Ziffer 7.1 b und 7.3 |
| nur ältere Datensätze | 0 | `anonymised` |
| nichts | 0 | `none-held` |

Das Nachweisprotokoll ist hashverkettet und bleibt unverändert. Die Löschung entfernt die Zuordnung, nicht den Datensatz: Sobald kein Export eine Anschluss-ID mehr mit ihrem Netzanschluss, Gebiet und ihrer Postleitzahl verbindet, nennt das Protokoll einen Anschluss, den fms niemandem mehr zuordnen kann. Ob das im Sinne der DSGVO anonym ist, hängt davon ab, wer die Zuordnung sonst noch hat, in der Regel der Messstellenbetreiber. Ob `anonymised` das richtige Wort zum Weiterleiten ist, entscheiden die Datenschutzverantwortlichen Ihres Hauses. Leiten Sie `confirmation.json`, ein CloudEvent `de.fms.erasure.confirmed` mit der Einstufung `confidential` / `GDPR` / `standard`, an das `confirm_to` der Löschanfrage weiter. Leiten Sie eine `pending`-Antwort sofort weiter, entfernen Sie den Netzanschluss aus dem Export und führen Sie den Befehl für die endgültige Antwort erneut aus.

## fmsd aus dem Image betreiben {#run-fmsd-from-the-image}

Jedes Release veröffentlicht `ghcr.io/hupe1980/fmsd` für linux/amd64 und linux/arm64 mit SBOM und SLSA-Provenienz und hängt `openapi.json` an. Das Image läuft als Benutzer ohne Root-Rechte in `/work`:

```sh
docker run --rm -v "$PWD:/work" -e FMS_ACTOR=dpo.weber ghcr.io/hupe1980/fmsd:<version> erasure erasure.json --export feeder.json --evidence evidence.jsonl
```

`fmsd serve` lauscht nur auf Loopback, auch im Container (`--bind-all` ist für die Demo gedacht). Betreiben Sie einen TLS-terminierenden Reverse-Proxy im selben Netzwerk-Namespace, etwa als Sidecar im selben Pod, und übergeben Sie `--public-origin`. Machen Sie den Port des Desks nicht direkt erreichbar: `FMS_REVIEW_TOKEN` authentifiziert Personen, keine anderen Systeme. `FMS_REVIEW_TOKEN_FILE` und `FMS_WEBHOOK_SECRET_FILE` lesen ein Geheimnis stattdessen aus einer eingebundenen Datei.

### Bedienperson benennen {#name-the-operator}

Hinter einem authentifizierenden Proxy (oauth2-proxy, Keycloak Gatekeeper oder Ihr SSO-Gateway) benennt der Proxy die Person und fms zeichnet sie auf. Der Proxy meldet die Person an, fügt das Token hinzu und schreibt ihren Namen in einen Header seiner Wahl:

```sh
fmsd serve --bundle feeder.json --public-origin https://desk.dso.example --identity-header X-Forwarded-User
```

Jede Anfrage muss dann neben dem Token diesen Header tragen: Fehlt er, lautet die Antwort 401; ein leerer Wert, ein Steuerzeichen oder mehr als 128 Byte ergeben 400. Die obere Leiste des Desks zeigt, wer angemeldet ist, und jede API- oder MCP-Anfrage schreibt eine Zugriffszeile nach stderr:

```text
access operator="Jana Schulz" method=GET route=/api/v1/incidents/{id} status=200
```

Die Route ist die Vorlage, die Zeile sagt also, welche Art von Datensatz geöffnet wurde, nicht welcher. Leiten Sie stderr an den Log-Speicher weiter, der Ihr Prüfprotokoll führt. Dem Header wird vertraut, weil nur der Proxy den Desk auf Loopback erreicht und nur er das Token hat; entfernen Sie den Header am Proxy aus eingehenden Anfragen. `fmsd monitor` hat dieselbe Option für seinen Telemetrie-Desk.

### Probes und Metriken {#probes-and-metrics}

`--ops-listen ADDR` bei `serve`, `monitor` und `market` öffnet einen zweiten Listener mit einfachem HTTP, drei Routen und ohne Token: `/livez`, `/readyz` und `/metrics` (OpenMetrics-Text). Er liefert nur Zählwerte, nie einen Netzanschluss, Messwert oder Zertifikatsinhaber. Ein Ausfall der Ortsnetzstation lässt den Monitor bereit, denn der Desk zeigt ihn an; eine fehlgeschlagene Aufzeichnung oder eine Gruppe ohne Mehrheit macht ihn nicht bereit. `fmsd probe [ADDR]` (Standard `127.0.0.1:9464`) endet mit 0, wenn `/readyz` mit 200 antwortet, als Healthcheck in einem Image ohne Shell.

```yaml
ports: [{name: ops, containerPort: 9464}]
args: [serve, --bundle, feeder.json, --ops-listen, "0.0.0.0:9464"]
livenessProbe: {httpGet: {path: /livez, port: ops}}
readinessProbe: {httpGet: {path: /readyz, port: ops}}
```

| Metrik | Dienst |
|---|---|
| `fms_build_info{version,command}`, `fms_http_requests_total{route,status}`, `fms_http_request_duration_seconds{route}` | alle; `route` ist die Routenvorlage |
| `fms_incidents`, `fms_evidence_records`, `fms_webhook_backlog`, `fms_webhook_attempts_total{outcome}` | `serve` |
| `fms_telemetry_link_up`, `fms_telemetry_points{freshness}`, `fms_decision_ticks_total`, `fms_proposals_total`, `fms_open_alarms`, `fms_capture_failed` | `monitor` |
| `fms_dispatch_issue_seconds`, `fms_dispatch_answer_seconds`, `fms_dispatch_unresolved_total`, `fms_dispatch_release_failed_total` | `monitor --msb` |
| `fms_cluster_leading`, `fms_cluster_spare_nodes` | `monitor --cluster` ([Ausfallsicherheit](@/docs/failover.de.md#watch-it)) |
| `fms_market_connections_total{outcome}`, `fms_market_deliveries_total{outcome}`, `fms_market_inbox_events` | `market` |

Bei SIGTERM nehmen `serve` und `market` keine neuen Verbindungen mehr an und beenden offene Anfragen; `monitor` hält fest, was aus seinen offenen Aufträgen wurde, und schließt seine Aufzeichnung.
