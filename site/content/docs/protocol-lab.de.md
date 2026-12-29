+++
title = "Einen Protokollaustausch proben"
description = "Begrenzungen und Freigaben über Control Measures gegen einen lokalen MSB proben, mit dessen Mitschnitt abgleichen und eine OpenADR-Standortgrenze prüfen."
weight = 22

[extra]
seo_title = "Control Measures und OpenADR gegen einen lokalen MSB testen"
group = "rehearse"
+++

`fms-lab` betreibt synthetische Gegenstellen auf Loopback, sodass Sie einen Protokollaustausch vollständig proben und seine Nachweise anschließend in `fmsd` prüfen können. Die mitgelieferte aufgezeichnete Untersuchung (`fmsd serve --demo partial-delivery`) braucht nur `fmsd`.

## Eine Steuerung und einen Entwicklungs-MSB betreiben {#run-a-controller-and-a-development-msb}

Installieren Sie das Labor aus dem Wurzelverzeichnis des Repositorys.

```sh
cargo install --locked --path tools/fms-lab
```

Erzeugen Sie in einem Verzeichnis, in das Sie neue Dateien schreiben dürfen, je Rolle eine 24 Stunden gültige TLS-Identität und starten Sie den synthetischen Messstellenbetreiber.

```sh
fms-lab msb-identities --out .fms-msb-lab
fms-lab msb-peer --tls-dir .fms-msb-lab/msb &
peer=$!
```

Sobald die Gegenstelle ihre Adresse ausgibt, starten Sie die Steuerung in derselben Shell.

```sh
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --evidence exchange.jsonl
kill "$peer"
```

Das Beispiel fordert 5 kW an `ems-1` an. Dessen zwei Wallboxen haben zusammen eine geschützte Mindestleistung von 7,56 kW, daher sendet die Steuerung 7,56 kW an die Ressource `C1137355923`. Nach einer erfolgreichen abschließenden Antwort sendet sie eine eigene Freigabe. Befehls- und Rückrufempfänger lauschen standardmäßig auf `127.0.0.1:8791` und `127.0.0.1:8792`; zum Ändern übergeben Sie beiden Befehlen dieselben Werte für `--msb-port` und `--callback-port`.

Jedes Rollenverzeichnis enthält einen privaten Schlüssel, ein Zertifikat, die Entwicklungs-CA und das Zertifikat der anderen Rolle. Halten Sie das übergeordnete Verzeichnis privat für Ihr Benutzerkonto. `msb-identities` verlangt ein neues Verzeichnis und verwirft den Signierschlüssel der CA; nach einer Unterbrechung oder zum Wechseln erzeugen Sie daher ein neues Paar in einem neuen Verzeichnis und starten beide Prozesse damit neu. Alle Empfänger bleiben auf IPv4-Loopback.

Ohne `--tls-dir` auf beiden Seiten läuft der Austausch über einfaches HTTP, mit demselben `FMS_MSB_DEMO_TOKEN` in beiden Umgebungen.

| Option der Gegenstelle | Erwarteter Nachweis | Exit-Code der Steuerung |
|---|---|---|
| `--outcome success` (Standard) | Abschließender Erfolg für die Begrenzung und ein eigener abschließender Erfolg für die Freigabe | 0 |
| `--outcome refuse` | Abschließende Ablehnung der Begrenzung mit Begründungscode | 1 |
| `--outcome refuse-release` | Begrenzung erfolgreich, Freigabe abgelehnt | 1 |
| `--outcome preliminary-only` | HTTP 202 und vorläufige Annahme, dann bei Fristende ungeklärt | 1 |
| `--outcome refuse-first-target` | Begrenzungen für `ems-1` abgelehnt, Aufträge für `ems-2` angenommen ([zwei Ziele](@/docs/protocol-lab.de.md#rehearse-partial-delivery-to-two-ems-targets)) | 1 |

Starten Sie die Gegenstelle mit der gewählten Option neu und verwenden Sie für jeden Lauf eine neue Nachweisdatei. Übergeben Sie der Steuerung `--timeout-seconds 3` (Standard 10) für eine kurze Zeitüberschreitung. Die Steuerung sichert jede Beobachtung sofort und gibt bei jedem Lauf den abschließenden Kopf des Nachweisprotokolls aus.

```sh
printf 'Evidence SHA-256: '
read -r HEAD_FROM_CONTROLLER
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
fmsd serve --log exchange.jsonl --expect-head "$HEAD_FROM_CONTROLLER"
```

Fügen Sie den SHA-256 der Steuerung an der Eingabeaufforderung ein. Öffnen Sie die ausgegebene Adresse des Leitstand-Desks, wählen Sie **Power limit** für **ems-1** und folgen Sie den Verweisen **Begrenzung** und **Freigabe** zu den ursprünglichen Belegen. HTTP 202 bedeutet, dass der Empfänger die Anfrage angenommen hat; der abschließende Rückruf trägt das fachliche Ergebnis der Gegenstelle. Die Leistung der Anlage braucht eine eigene Messung. Ein Protokoll mit Entwicklungsbelegen ist für die Berichterstattung im Feld nicht verwendbar.

In einer TLS-Untersuchung vergleicht **Mutual TLS · konfiguriertes MSB-Zertifikat** den erwarteten SHA-256 mit dem Endzertifikat des MSB, auch bei einer zurückgehaltenen Begrenzung oder einer gescheiterten Verbindung. Bei einer ungeklärten Begrenzung oder Freigabe zeigt der Desk, ob der Empfänger HTTP 202 zurückgegeben hat. Ohne Annahme prüfen Sie Empfänger, Rollenzertifikate, Pins und Ablaufdaten; nach der Annahme den Rückrufweg und die Auftragsreferenz.

### Ein verspätetes Netzergebnis proben {#rehearse-a-delayed-grid-result}

Führen Sie bei lauschendem Entwicklungs-MSB beide Fälle in derselben Shell aus. Die Steuerung spielt zwei Messungen eines gemischten Strangs und Entscheidungstakte auf einer verschobenen Uhr ab; beide Messungen sind drei Sekunden alt, wenn die EMS-Entscheidung vorliegt.

```sh
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --grid-result-age 30 --evidence fresh.jsonl
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --grid-result-age 301 --evidence withheld.jsonl
```

Der erste Lauf gibt die netzbedingte Begrenzung und die Freigabe aus. Der zweite endet mit Status 1, hält **Limit withheld** fest und sendet keinen Auftrag. Öffnen Sie sein Protokoll mit dem ausgegebenen Kopf im Desk: **Netzergebnis lag vor**, **Prüfung vor dem ersten Versand** und **Alter der Entscheidung bei der Prüfung** erklären das Ergebnis, der ursprüngliche Beleg enthält den genauen Prüfzeitpunkt. Eine weitere Reduzierung braucht eine neue Netzzustandsermittlung.

Die fünf Minuten laufen vom Netzergebnis bis zur Ausgabe der Reduzierung durch den Netzbetreiber an den MSB. Die Steuerung prüft die ungerundete Uhr unmittelbar vor dem Senden, einschließlich der Zeit für das Schreiben des Nachweises; genau 300 Sekunden sind noch zulässig. Aktualität der Messung, Ablauf des Befehls und asynchrone Antwort der Gegenstelle laufen auf getrennten Uhren. Für Begrenzungen durch das Betriebspersonal gilt dieselbe Altersgrenze. Eine Freigabe kann den Normalbetrieb immer wiederherstellen. [VDE FNN Hinweis, Empfehlung 2g](https://www.vde.com/resource/blob/2384604/7bdc1bf1263e07c040d53aa0d01381b4/vde-fnn-hinweis-gueltigkeitsdauer-netzzustandsermittlung-data.pdf)

### Eine automatische Begrenzung bis zur Wiederherstellung verfolgen {#follow-an-automatic-limit-through-recovery}

Führen Sie bei laufendem Entwicklungs-MSB in einem anderen Terminal eines dieser Szenarien aus. Jedes schreibt eine neue Nachweisdatei und gibt ihren Kopf aus.

```sh
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --closed-loop restored --evidence restored.jsonl
fms-lab dispatch-demo --tls-dir .fms-msb-lab/controller --closed-loop missing --evidence missing.jsonl
```

Setzen Sie ein privates `FMS_REVIEW_TOKEN` und öffnen Sie die Datei mit `fmsd serve --log restored.jsonl --expect-head HASH`, mit dem Kopf dieses Laufs. Suchen Sie unter **Vorfälle** nach **ems-1**, öffnen Sie eine Leistungsbegrenzung und lesen Sie **Reaktion des Strangs**. Wählen Sie einen Zeitstempel, um den Zählertakt zu prüfen, oder ein Ergebnis der Gegenstelle, um ihren Leitungsbeleg zu öffnen. REST `GET /api/v1/incidents/{id}` und MCP `get_incident` liefern dieselbe Abfolge in `feeder_response`.

| Was das Betriebspersonal sieht | Was geschehen ist |
|---|---|
| **25 kW**, **Über der Bemessung** | Transformator T1 hat einen Bemessungswert von 18 kW. Die Entscheidungslogik sendet eine Obergrenze von 7,56 kW an das in Betrieb genommene EMS, die Gegenstelle bestätigt sie, doch der nächste Transformatorwert zeigt weiter 25 kW. |
| **4 kW**, **Innerhalb der Bemessung** | Frische Messwerte lassen Raum zur Wiederherstellung. Die Entscheidungslogik hebt die Obergrenze auf 10,78, 12,39 und 13,195 kW an und gibt dann eine eigene Freigabe aus. Jeder Auftrag hat eine eigene Transaktion und ein eigenes Ergebnis der Gegenstelle. |
| **Wirkung unbekannt** im Szenario `missing` | Der Folgemesswert fehlt. Die Entscheidungslogik hält veraltete Daten fest, behält die bestehende Begrenzung innerhalb ihrer ursprünglichen Gültigkeit und sendet keine Freigabe. |

![Strangreaktion mit anhaltender Transformatorüberlastung von 25 kW, gefolgt von Messwerten von 4 kW, schrittweise höheren EMS-Obergrenzen und einer automatischen Freigabe.](../../../images/feeder-response.png)

Anschlüsse und Transformatorzähler sind synthetisch. Wiederherstellungsintervall und Aktualitätsfenster der Zähler betragen je eine Sekunde, sodass die Übung auf der echten Leitungsuhr in Sekunden endet. Die Transformatorlast umfasst auch andere Verbraucher; der Anteil eines einzelnen Geräts braucht eine Messung an diesem Gerät. [Leitungsvertrag Control Measures](https://github.com/EDI-Energy/api-electricity/blob/1.0.0/api/controlMeasures/controlMeasuresV1.yaml)

## Aufträge beim empfangenden MSB abgleichen {#match-orders-at-the-receiving-msb}

Beginnen Sie mit dem [Laboraufbau](@/docs/protocol-lab.de.md#run-a-controller-and-a-development-msb).

Wer eine Integration prüft, kann feststellen, welche Begrenzungen und Freigaben den Empfänger erreicht haben. Zeichnen Sie **einen** Lauf der Steuerung in einem neuen Verzeichnis auf, das privat für den Betreiber des Empfängers ist. Im Terminal der Gegenstelle:

```sh
fms-lab msb-identities --out roles
fms-lab msb-peer --tls-dir roles/msb --transcript ingress.jsonl
```

Sobald die Gegenstelle lauscht, starten Sie die Steuerung aus einem anderen Terminal im selben Verzeichnis.

```sh
fms-lab dispatch-demo --closed-loop restored --tls-dir roles/controller --evidence controller.jsonl
```

Bewahren Sie den ausgegebenen Kettenkopf der Steuerung auf. Beenden Sie die Gegenstelle; ihr Betreiber bewahrt den SHA-256 des abgeschlossenen Mitschnitts auf. Vergleichen Sie das Paar lokal, oder übergeben Sie für eine Übergabe beide unabhängig aufbewahrten Werte.

```sh
fmsd reconcile-ingress controller.jsonl ingress.jsonl
fmsd reconcile-ingress controller.jsonl ingress.jsonl --expect-head "$CONTROLLER_HEAD" --expect-sha256 "$TRANSCRIPT_SHA256" --json
```

Die **Auftrags-ID** unter der Begrenzung oder Freigabe eines Vorfalls im Desk ist dieselbe UUID wie im Bericht. Prüfen Sie die in Betrieb genommene SR-ID und die Begrenzung in Watt gegen die Beobachtung des Empfängers. Eine zurückgehaltene Begrenzung darf im Mitschnitt nicht vorkommen. Eine fachliche Ablehnung kann auf eine erfolgreiche Übereinstimmung beim Eingang folgen. Eine unerwartete UUID bedeutet meist, dass der Mitschnitt einen weiteren Lauf der Steuerung umfasst; eine fehlende Zeile weist auf das Aufzeichnungsintervall des Empfängers oder die Übermittlungsstufe der Steuerung hin.

Ein unabhängiger Empfänger kann dasselbe JSON-Lines-Format der Version 1 exportieren: eine mit Zeilenumbruch abgeschlossene Zeile je angenommenem Auftrag, ganze Watt für eine Begrenzung, `{"kind":"release"}` für eine Freigabe. Der Leser akzeptiert bis zu 32.768 Zeilen, 4.096 Byte je Zeile und 8 MiB insgesamt; das Protokoll der Steuerung darf bis zu 128 MiB groß sein.

```json
{"version":1,"order_reference":"f62898e6-940f-4e5d-a32e-803282dd9fae","resource":"C1137355923","operation":{"kind":"limit","watts":7560},"received_at":"2026-11-24T08:01:02.123Z"}
```

Die beiden Zeitstempel stammen von verschiedenen Uhren. Die Steuerung liest ihre Uhr unmittelbar vor der Ausgabeprüfung; der MSB liest seine, wenn seine authentisierte Anwendung den Befehl annimmt, vor der Rückgabe von HTTP 202. Liegt der Empfänger mehr als `--clock-tolerance-ms` (Standard 1000) hinter der Steuerung, gilt der Auftrag als `clock-reversed`; innerhalb der Toleranz stimmt er überein, und der Bericht behält die gemessene Differenz. Verwenden Sie `0` nur, wenn beide dieselbe Uhr lesen. Eine zeitliche Qualifizierung braucht die Unsicherheit jeder Uhr und vereinbarte Messpunkte für die Zeitstempel; die Reaktion der Anlage braucht eine nachgelagerte Messung. [RFC 7679 §3.7](https://www.rfc-editor.org/rfc/rfc7679.html#section-3.7)

## Teilzustellung an zwei EMS-Ziele proben {#rehearse-partial-delivery-to-two-ems-targets}

Beginnen Sie mit dem [Laboraufbau](@/docs/protocol-lab.de.md#run-a-controller-and-a-development-msb).

Zwei synthetische Anschlüsse beziehen 35 kW über Transformator T1 mit einem Bemessungswert von 26 kW. Die Steuerung berechnet für jede in Betrieb genommene Ressource eine eigene Obergrenze. Das Laborprofil lässt beide Ziele im selben Takt ändern, sodass der MSB den ersten Auftrag ablehnen kann, während der zweite noch aussteht.

Starten Sie in einem neuen Verzeichnis den Empfänger.

```sh
fms-lab msb-identities --out roles
fms-lab msb-peer --tls-dir roles/msb --outcome refuse-first-target --transcript ingress.jsonl
```

Starten Sie in einem zweiten Terminal im selben Verzeichnis die Steuerung.

```sh
fms-lab dispatch-demo --closed-loop two-target --tls-dir roles/controller --evidence feeder.jsonl
```

| Ziel | In Betrieb genommene SR-ID | Geschützte Mindestleistung und erste Obergrenze | Antwort des MSB |
|---|---|---:|---|
| ems-1 · zwei Wallboxen | C1137355923 | 7,56 kW | Abgelehnt |
| ems-2 · eine Wallbox | C1137355949 | 4,20 kW | Erfolgreich |

Die simulierte Last übernimmt eine Obergrenze erst nach einer positiven abschließenden Antwort. Im zweiten Takt zeigt T1 **30,2 kW**; die Entscheidungslogik behält ems-2 bei und fragt ems-1 noch nicht wieder: Ein Ziel, das abgelehnt hat, erhält erst fünf Minuten nach der abgelehnten Entscheidung einen neuen Auftrag. Die Steuerung endet mit Status 1, weil ein fachlicher Auftrag abgelehnt wurde; ein Transport- oder Schreibfehler beim Nachweis bricht die Übermittlung stattdessen ab. Zum Vergleich starten Sie eine neue Gegenstelle mit `--outcome success` und neuen Dateinamen: Beide Begrenzungen gelingen, T1 zeigt **23,76 kW**, und die Steuerung endet mit 0.

Beenden Sie den MSB und führen Sie `fmsd reconcile-ingress feeder.jsonl ingress.jsonl` aus. Beide Annahmen des gemischten Laufs stimmen überein, auch die später abgelehnte. Öffnen Sie `feeder.jsonl` im authentisierten Desk: In beiden Vorfällen zur Leistungsbegrenzung zeigt **Reaktion des Strangs** einen Transformatorwert je Takt. Folgen Sie einem Zielnamen zu seinem Eingriff oder einer Antwort der Gegenstelle zu ihrem ursprünglichen Nachweis.

## Eine OpenADR-Standortgrenze prüfen {#review-an-openadr-site-cap}

```sh
cargo run --locked -p fms-lab -- openadr-site-cap > applied.json
cargo run --locked -p fms-lab -- openadr-site-cap --missed > missed.json
cargo run --locked -p fmsd -- serve --demo --port 0
```

Öffnen Sie die ausgegebene Desk-URL, wählen Sie **OpenADR-Probe** und dann `applied.json`. Suchen Sie die Kennungen von Ereignis und Empfangsbestätigung und lesen Sie die beiden Standortzähler vor der Grenze, zu ihrem Beginn und bei ihrem Ablauf. Während des einstündigen Fensters bezieht der eigene Ladestandort 7,56 kW und kehrt bei Ablauf auf 14 kW zurück; der Vergleichsstandort bezieht durchgehend 9 kW. In `missed.json` bestätigt der adressierte Standort den Empfang, sein Zähler bleibt unter der Grenze jedoch bei 14 kW. Der Desk liest die Datei in Ihrem Browser; Zeitstempel und Zähler sind synthetisch.

Das optionale Feature `openadr` von `fms-adapters` bildet eine aktuell gültige EMS-Begrenzung bei erster Zustellung auf genau ein adressiertes Intervall `IMPORT_CAPACITY_LIMIT` in `KW` nach OpenADR 3 (1.1.0) ab. Dieses Profil setzt voraus, dass die flexible Last des Standorts den gesamten Bezug hinter seinem Zähler ausmacht; nehmen Sie diese Zuordnung ausdrücklich in Betrieb. Ein Haushaltszähler, der auch andere Verbraucher versorgt, braucht ein anderes Profil. Das VTN prüft die Zielfreigaben jedes VEN. Das VEN bestätigt mit einem Bericht `EVENT_STATUS`, der `EVENT_RECEIVED` trägt. Die Grenze wird auf ganze Watt festgelegt und von `openadr::event` aus [`flexibility`](https://github.com/hupe1980/flexibility) exakt in kW geschrieben, sodass `openadr::limits` bei der Gegenstelle dieselben Watt zurückliest. [OpenADR-Implementierung und Testsuite](https://github.com/hupe1980/openadr)

Das Ereignis trägt nur den Namen der Entscheidung, `fms-<message id>`, nie den des Anschlusses oder Standorts. Auch das Ziel bleibt undurchsichtig: Ein VEN kann die Ziele anderer VEN abfragen, daher weist `SiteCapBinding` ein Ziel zurück, das eine Marktlokations-ID, Messlokations-ID, SR-ID oder TR-ID ist oder als ganzes Wort enthält. Gibt die Steuerung vor dem Ende der Grenze frei, löscht `SiteCapBinding::lift` das Ereignis (OpenADR 3.1.0 User Guide §7.9). Ein VEN, das `DELETE` auf Ereignissen abonniert hat, erfährt davon sofort, jedes andere beim nächsten Lesen; nehmen Sie das Abonnement des VEN daher mit `DELETE` in Betrieb. Die Probe hebt die Grenze nach dem Lauf auf und prüft, dass das adressierte VEN sie nicht mehr sieht.

Die Gegenstelle verwendet nicht die Arithmetik von FMS. Sie dekodiert das Ereignis mit [`flexibility`](https://github.com/hupe1980/flexibility), das die Grenze als exakte Watt liest und eine fehlende Einheit `KW`, eine wiederholte Nutzlast oder Bruchteile eines Watt zurückweist. Die Aufzeichnung nennt diesen Decoder in `peer_decoder`, neben dem OpenADR-Release jeder Seite. Der Integrationstest für CLS.EEDI bildet einen empfangenen Control-Measures-Auftrag auf dieselbe Weise auf eine Begrenzung an der Steuerbox ab.
