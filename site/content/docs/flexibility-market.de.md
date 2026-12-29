+++
title = "Den Flexibilitätsmarkt anfragen"
description = "Aus einer Day-Ahead-Engpassprognose eine UFTP-Flexibilitätsanfrage machen, die günstigsten Aggregator-Angebote beauftragen und die Lieferung abrechnen."
weight = 17

[extra]
seo_title = "Engpassanfragen an Aggregatoren über UFTP"
group = "operate"
+++

Die Steuerung nach § 14a begrenzt Geräte, wenn das Netz bereits überlastet ist. Am Vortag kann der Netzbetreiber zuerst Aggregatoren um Flexibilität bitten: die Viertelstunden (ISPs) nennen, in denen ein Betriebsmittel überlastet sein wird, Angebote vom günstigsten an beauftragen, bis der Bedarf gedeckt ist, und abrechnen, was geliefert wurde. FMS berechnet jeden Schritt deterministisch: Dieselbe Prognose und dieselben Angebote ergeben dieselbe Anfrage und dieselben Aufträge, und kein Agent entscheidet. FMS schreibt die Dokumente `flex-request@1`, `flex-order@1` und `flex-settlement@1` des Open Utility Stack als CloudEvents, jeweils mit der Person, die den Befehl ausgeführt hat. Ihr UFTP-Gateway signiert und versendet sie; FMS selbst sendet nichts. Eine solche Beschaffung fällt unter § 14c EnWG, dessen Pflicht ausgesetzt ist, bis die Bundesnetzagentur erstmals Spezifikationen genehmigt oder festlegt (§ 118 Abs. 28). Aggregatoren liefern ihre Angebote und Prognosen an [`fmsd market`](#run-the-market-service), das sie in einem Posteingang ablegt, aus dem der Planer beauftragt.

```text
planner ── flex request ──▶ your UFTP gateway ──▶ aggregators
                                                     │ signed flex-offer@1, flex-prognosis@1
planner ◀── flex order --inbox ◀── inbox.jsonl ◀── fmsd market
```

## Den Transformator Elm durchspielen {#try-the-elm-transformer}

Führen Sie diese Befehle mit dem installierten Dienst in einem leeren Verzeichnis aus. Der 18-kW-Transformator des Beispielstrangs versorgt den Anschluss H1, für den am 1. Dezember von 17:00 bis 19:00 Uhr 16 ± 2 kW prognostiziert sind. Jeder Befehl, der ein Ereignis schreibt, hält im `authid` der Ereignisse fest, wer ihn ausgeführt hat (`--actor` oder `FMS_ACTOR`):

```sh
export FMS_ACTOR=jana.schulz
fmsd example baseline --out feeder.json
fmsd example flex-forecast --out forecast.json
fmsd flex request feeder.json --forecast forecast.json --expiration 2026-11-30T12:00:00Z --at 2026-11-30T08:00:00Z
```

Die Liste `congested` im Bericht nennt den Engpasszeitraum und seinen Grund:

```json
{"start": 69, "duration": 8, "expected_kw": 16.0, "sigma_kw": 2.0, "limit_kw": 16.2, "excess_kw": 3.09}
```

FMS plant mit dem einseitigen 95-%-Band, erwarteter Leistungsfluss + 1,645 σ: 16 + 1,645 × 2 = 19,29 kW überschreiten die Grenze von 16,2 kW um 3,09 kW. Die Grenze liegt dort, wo die Steuerung nach § 14a eingreifen würde: bei 90 % des Bemessungswerts von 18 kW nach dem aktuellen Regelwerk. Das Feld `request` des Berichts enthält das Ereignis `de.fms.flex.request.sent`. Dessen Anfrage kennzeichnet die ISPs 69–76 als `requested` mit dem Band −16,2 kW bis −3,09 kW (mindestens 3,09 kW weniger Verbrauch) und den Rest des Tages als `available` innerhalb von ±16,2 kW.

Der Aggregator antwortet mit zwei Optionen: Wärmepumpen, −1 kW für 3,00 EUR, und Wallboxen, −2,2 kW für 10,00 EUR. Beauftragen Sie daraus:

```sh
fmsd example flex-offer --out offer.json
fmsd flex order feeder.json --forecast forecast.json --expiration 2026-11-30T12:00:00Z --at 2026-11-30T11:00:00Z --offer offer.json > orders.json
```

Im Betrieb kommen die Angebote stattdessen aus dem [Posteingang](#run-the-market-service): `--inbox inbox.jsonl` berücksichtigt jedes Angebot darin, und die Ausgabe ist byteweise dieselbe. Die Wärmepumpen sind je Watt-ISP günstiger und werden vollständig beauftragt. Die Wallboxen decken die verbleibenden 2.090 W mit dem Aktivierungsfaktor 0,95, also 2.090 W. `orders.json` enthält für jede Option ein Ereignis `de.fms.flex.order.sent`, verursacht durch das Angebot, mit `shortfall: []`. Jeder Auftrag trägt Leistung und Preis der Option unskaliert, wie im UFTP-Protokoll; der Faktor wird einmal angewendet, bei der Abrechnung.

Rechnen Sie nach dem Liefertag den Wärmepumpen-Auftrag gegen die gemessene Leistung und die D-Prognose des Aggregators ab, ein Ereignis `flex-prognosis@1`. Übergeben Sie jede empfangene:

```sh
fmsd example flex-prognosis --out prognosis.json
fmsd example flex-actual --out actual.json
jq '.orders[0]' orders.json > order.json
fmsd flex settle --order order.json --prognosis prognosis.json --actual actual.json
```

In ISP 71 wurden 15,1 kW gegenüber einer Prognose von 16 kW gemessen; geliefert wurden also −900 der beauftragten −1000 W, eine Minderlieferung von 100 W. Das Ereignis `de.fms.flex.settlement.sent` enthält die Abrechnung nach UFTP § 2.6 mit ihrem `settlement_digest`. `--penalty` setzt die vertragliche Pönale für eine Minderlieferung (Standard `0.00`).

## Die Prognose {#the-forecast}

Die Prognose stammt aus Ihrem Prognosedienst; FMS prognostiziert nicht. Eine Datei nennt einen Engpasspunkt (Congestion Point) und das Betriebsmittel, für das er steht (den Transformator oder eine Leitung), den Tag und seine Zeitzone, die ISP-Länge und die UFTP-Domänen der Anfrage. Je ISP gibt sie für jeden Anschluss die erwartete Leistung in kW und ihre Standardabweichung an:

```json
{
  "schema_version": 1,
  "congestion_point": "ea1.2026-11.dso.example:cp-elm",
  "asset": "T1",
  "date": "2026-12-01", "zone": "Europe/Berlin", "isp_duration": "PT15M",
  "sender": "dso.example", "recipient": "agr.example",
  "isps": [{"isp": 69, "demand": {"H1": {"kw": 16.0, "sigma": 2.0}}}]
}
```

Der Leistungsfluss über das Betriebsmittel stammt aus demselben Zweigflussmodell, das auch die Netzzustandsermittlung verwendet, einschließlich Verlusten. Seine Streuung ist die Wurzel aus der Quadratsumme der Streuungen der nachgelagerten Anschlüsse. Was alle Haushalte zugleich bewegt, etwa das Wetter, mittelt sich nicht heraus: Nennen Sie diesen Teil als `"shared"` neben `sigma`, dann zählt er voll. Ein negativer Wert ist Einspeisung; ein Einspeiseband unterhalb der negativen Grenze ist ebenfalls ein Engpass, und die Anfrage verlangt dann mehr Verbrauch. FMS weist einen Anschluss oder ein Betriebsmittel zurück, das der Export nicht enthält, ebenso einen ISP außerhalb des Tages, eine negative Streuung und einen nicht endlichen Wert.

## Wie Angebote ausgewählt werden {#how-offers-are-chosen}

| Regel | Warum |
|---|---|
| Nur Angebote zu dieser Anfrage zählen: ihre Message-ID, ihr Engpasspunkt und Tag, vom Aggregator, an den sie ging, in `--currency` (Standard `EUR`), nicht abgelaufen | Ein Angebot zu etwas anderem erscheint mit Grund unter `skipped` |
| Niedrigster Preis je Watt-ISP zuerst; bei Gleichstand nach Angebots-ID, dann Option | Macht Optionen unterschiedlicher Größe vergleichbar; die Reihenfolge ist reproduzierbar |
| Der kleinste Aktivierungsfaktor in Hundertsteln, der den verbleibenden Bedarf deckt, mindestens das Minimum der Option | Aufrunden überschreitet um höchstens 1 % einer Option, statt Bedarf ungedeckt zu lassen |
| Eine Option, die in einem Engpass-ISP die Leistung in die falsche Richtung verschiebt, wird nicht beauftragt | Sie würde verschlimmern, wofür sie bezahlt wird |
| Was keine Option deckt, steht je ISP unter `shortfall` | Die Steuerung nach § 14a deckt es weiterhin ab, und der Planer sieht, dass sie es tun wird |

Geben Sie `--at` an, um byteweise identische Ausgabe zu erhalten; Message-IDs und Auftragsreferenzen sind UUIDv5 über die Eingaben. Ohne `--at` erhalten die Dokumente die aktuelle Zeit als Zeitstempel, die IDs bleiben gleich.

## Welche Prognose einen Auftrag abrechnet {#which-prognosis-settles-an-order}

| Baseline des Auftrags | Verwendete Prognose |
|---|---|
| `d_prognosis` nennt eine | genau diese |
| Methode `dprognosis@1` | die höchste `revision`, deren Ereignis-`time` vor der des Auftrags liegt |
| jede andere Methode | keine: zurückgewiesen, statt gegen die falsche Baseline abzurechnen |

Es zählen nur Prognosen für Engpasspunkt, Tag und ISP-Länge des Auftrags vom Aggregator, an den der Auftrag ging. Zwei unterschiedliche Dokumente für dieselbe Auswahl werden zurückgewiesen. Auf stderr steht, welche Prognose verwendet wurde. `--inbox inbox.jsonl` wertet jede Prognose im Posteingang als empfangen. Für das Labor nimmt `--d-prognosis FILE` stattdessen die ISPs des Auftrags als `{"start", "watts"}`.

## Den Marktdienst betreiben {#run-the-market-service}

`fmsd market` ist der eine Endpunkt für Ihre Marktpartner, ausschließlich TLS 1.3. Aggregatoren liefern ihre signierten Angebote und Prognosen an `POST /api/v1/events`; Anbieter lesen das Register der Anbieter und Einheiten, `flex-register@1`, unter `GET /api/v1/flex/register`.

```sh
export FMS_WHSEC_AGR="whsec_$(openssl rand -base64 32)"   # einmalig mit dem Aggregator teilen
fmsd market --register register.json --parties parties.json --tls-dir tls \
  --listen 0.0.0.0:8443 --inbox inbox.jsonl --ops-listen 0.0.0.0:9464
```

Ohne `--inbox` wird `POST /api/v1/events` nicht angeboten. `--ops-listen` stellt `/livez`, `/readyz` und `/metrics` bereit. `parties.json` legt fest, wer was darf. Eine Anbieter-ID muss im Register stehen; `operator` sind Sie.

```json
{"parties": [
  {"id": "9912345000007", "certificates": ["3b1f…", "c07e…"], "webhook_secret_env": "FMS_WHSEC_AGR"},
  {"id": "operator", "certificates": ["a90c…"]}
]}
```

| Schlüssel | Bedeutung |
|---|---|
| `certificates` | SHA-256 über das DER jedes Client-Zertifikats, das Sie der Partei ausgestellt haben. Während eines Zertifikatswechsels zwei eintragen. |
| `webhook_secret_env` | Die Umgebungsvariable mit den Standard-Webhooks-Geheimnissen des Anbieters: ein bis vier `whsec_`-Schlüssel, durch Leerzeichen getrennt, sodass bei einem Wechsel der neue und der alte eingetragen sind. Die Datei selbst enthält kein Geheimnis. |

`tls/` enthält den Aussteller der Client-Zertifikate (`ca.pem`) sowie Zertifikatskette (`cert.pem`) und Schlüssel (`key.pem`) des Dienstes. Der Schlüsselaustausch bevorzugt das hybride Post-Quanten-Verfahren X25519MLKEM768 und fällt für Gegenstellen ohne dieses auf X25519 zurück. `fmsd market` startet nicht bei einer Partei, die das Register nicht führt, einer doppelt aufgeführten Partei, einem doppelt hinterlegten Fingerabdruck, einer nicht gesetzten oder fehlerhaften Geheimnis-Variable oder einem Anbieter mit Geheimnis, aber ohne `--inbox`. Um eine Partei zu sperren, entfernen Sie sie und starten neu.

### Zustellungen {#deliveries}

Richten Sie den Webhook des Aggregators mit dem geteilten Geheimnis auf `https://<your host>:8443/api/v1/events`. Bei flexpool ist das je ein Eintrag in `flex.markets` und `flex.market_secrets`, mit Ihrer UFTP-Domäne als Schlüssel. Jede Zustellung ist ein strukturiertes CloudEvent von höchstens 1 MiB, signiert innerhalb von 300 s um die Uhrzeit des Dienstes.

| Zustellung | Antwort |
|---|---|
| Ein neues `flex-offer@1` oder `flex-prognosis@1` aus der UFTP-Domäne des signierenden Anbieters | `202 {"outcome": "accepted", "kept": true}`, vor der Antwort auf Platte geschrieben |
| Dasselbe Ereignis erneut | `200 {"outcome": "duplicate", "kept": true}` |
| Ein anderes Ereignis unter derselben `source` und `id` | `409`; das erste bleibt |
| Jedes andere `dataschema`, etwa eine Löschbestätigung | `202 {"outcome": "ignored", "kept": false}`, damit ein Absender, der seine Ereignisse an alle verteilt, nicht weiter wiederholt |
| Unsigniert, falsches Geheimnis oder Zeitstempel mehr als 300 s daneben | `401` |
| Nicht `application/cloudevents+json` (oder `application/json`); mehr als 1 MiB | `415`; `413` |
| Ein Dokument, das sich nicht als sein Profil lesen lässt, gegen UFTP-Regeln verstößt, eine unbekannte Klassifizierung trägt oder die UFTP-Domäne eines anderen Absenders nennt | `422` |
| Der Posteingang kann nicht geschrieben werden | `503`; erneut zustellen |

Fehler sind [Problem-Dokumente](@/docs/problems.de.md), die die Ursache nennen; keines nennt ein Geheimnis. Absender ist der Anbieter, dessen Geheimnis die Signatur bestätigt: Er kann kein Angebot im Namen eines anderen Anbieters zustellen. Ein eingehendes Ereignis löst nie einen Auftrag aus; das Beauftragen bleibt ein Befehl des Planers.

Der Posteingang ist eine einzige JSON-Lines-Datei, an die nur angehängt wird, mit `{"received", "sender", "event"}` je Zeile; der Schlüssel eines Ereignisses ist (Absender, `source`, `id`). Es hält immer nur ein `fmsd market` die Datei. Bricht der Rechner mitten im Schreiben ab, nennt der nächste Start die abgeschnittene Zeile; entfernen Sie sie, und der Absender stellt erneut zu.

### Das Register {#the-register}

Ein Anbieter sieht seinen eigenen Eintrag und seine Einheiten, der Netzbetreiber alles. Ohne Client-Zertifikat lautet die Antwort 401, mit einem von Ihnen ausgestellten, aber nicht hinterlegten Zertifikat 403, und ein Zertifikat eines anderen Ausstellers scheitert schon beim Handshake. Das Register enthält personenbezogene Daten und wird mit `Cache-Control: no-store` ausgeliefert. Ein Register mit doppelten IDs, einer Einheit eines nicht geführten Anbieters oder einer Präqualifikation, die endet, bevor sie beginnt, wird beim Start zurückgewiesen.

## Wie die Dokumente abgebildet werden {#how-the-documents-map}

Anfragen, Aufträge und Abrechnungen sind UFTP-3.1-Nachrichten, abgebildet auf `flex-request@1`, `flex-order@1` und `flex-settlement@1` des Open Utility Stack. Ein Angebot kommt als `flex-offer@1` an und wird zu einem UFTP-FlexOffer, das die UFTP-Regeln bestanden hat; eine D-Prognose kommt als `flex-prognosis@1` an und deckt den Tag ab ISP 1 lückenlos ab. `market.conversation_id` nennt die Konversation, zu der eine Antwort gehört. Profile werden tolerant gelesen: Ein Feld, das eine neuere Minor-Version hinzufügt, wird übersprungen, weder zurückgewiesen noch übernommen. Die Abbildung weist zurück, was ein Profil nicht ausdrücken kann, statt zu raten: einen Anfrage-ISP ohne Disposition, eine doppelt genannte Baseline, eine `BaselineReference`, die keine Methoden-ID wie `mbma@1` ist, eine Leistung jenseits von ±2^53 W, einen ISP außerhalb von 1–1500, einen Preis, dessen `scale` nicht zu seinen Ziffern passt. `power_deficiency` einer Abrechnung ist ein Betrag. Jedes Ereignis nennt die URN seines Profils als `dataschema`; eine Anfrage ist als `internal` klassifiziert, ein Auftrag oder eine Abrechnung als `confidential`, und die Anfrage, ihre Aufträge und deren Abrechnungen teilen sich einen W3C-Trace (`traceparent`).
