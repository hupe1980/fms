+++
title = "Problemmeldungen"
description = "Alle RFC-9457-Problemdokumente, die fmsd market an Aggregatoren und Marktpartner zurückgibt: was sie bedeuten und wie Sie die Zustellung korrigieren."
weight = 43

[extra]
seo_title = "RFC-9457-Problemmeldungen von fmsd market"
group = "reference"
+++

`fmsd market` beantwortet einen Fehler mit einem Problemdokument nach [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457), `application/problem+json`. Sein `type` verweist auf einen der Abschnitte unten; sein `detail` nennt das fehlerhafte Feld oder den fehlerhaften Header, nie ein Geheimnis.

```json
{"type": "https://hupe1980.github.io/fms/docs/problems/#unauthenticated", "title": "Not authenticated", "status": 401,
 "detail": "webhook-timestamp is 412 s from the receiver's clock; at most 300 s are accepted"}
```

## unauthenticated

**401.** Der Zustellung fehlt `webhook-id`, `webhook-timestamp` oder `webhook-signature`, ihr Zeitstempel weicht um mehr als 300 s von der Uhr von fms ab, oder kein Geheimnis eines Anbieters bestätigt die Signatur über `id.timestamp.body`. Prüfen Sie, dass der Sender genau die Bytes signiert, die er sendet, dass seine Uhr synchronisiert ist und dass der Netzbetreiber das Ihnen übergebene Geheimnis hinterlegt hat. Es wurde nichts gespeichert; stellen Sie nach der Korrektur erneut zu.

## invalid-event

**422.** Die Signatur ist gültig, aber fms übernimmt das Ereignis nicht: Es ist kein einzelnes JSON-Objekt oder kein CloudEvent 1.0, ihm fehlt `source`, `time` oder `dataclassification`, seine Einstufung ist unbekannt, sein `data` lässt sich nicht als `flex-offer@1` oder `flex-prognosis@1` lesen oder verletzt die Regeln von UFTP, oder sein `data.market.sender` ist nicht die UFTP-Domäne, die Ihnen das Register zuweist. `detail` nennt das Feld. Korrigieren Sie das Ereignis; dieselben Bytes erhalten dieselbe Antwort.

## conflict

**409.** Sie haben früher ein anderes Ereignis mit derselben `source` und `id` zugestellt. fms behält das erste, damit sich ein Angebot, auf das sich die Planung bereits stützen kann, nicht nachträglich ändert. Senden Sie ein geändertes Angebot als neues Ereignis mit neuer `id`. Dasselbe Ereignis noch einmal zuzustellen ist kein Konflikt: Die Antwort ist 200.

## too-large

**413.** Der Inhalt ist größer als 1 MiB. Ein Angebot oder eine Prognose für einen Engpasspunkt und einen Tag umfasst wenige Kilobyte.

## unsupported-media-type

**415.** Senden Sie ein einzelnes strukturiertes CloudEvent als `application/cloudevents+json` (oder `application/json`). CloudEvents im Batch- oder Binärmodus werden nicht angenommen.

## inbox-unavailable

**503.** fms konnte das Ereignis nicht in seinen Posteingang schreiben, meist weil der Datenträger voll ist. Es wurde nichts gespeichert; stellen Sie erneut zu. Der Netzbetreiber sieht `fms_market_deliveries_total{outcome="unavailable"}` und die Ursache auf stderr.

## certificate-required

**401.** `GET /api/v1/flex/register` wurde ohne Client-Zertifikat aufgerufen. Legen Sie das Zertifikat vor, das Ihnen der Netzbetreiber ausgestellt hat.

## certificate-not-pinned

**403.** Das Zertifikat ist vom Aussteller des Netzbetreibers signiert, aber keinem Teilnehmer zugeordnet, oder das Register führt diesen Teilnehmer nicht mehr. Bitten Sie den Netzbetreiber, den SHA-256-Fingerabdruck zu hinterlegen.
