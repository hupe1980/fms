+++
title = "Ein Strangmodell importieren"
description = "Einen radialen CGMES-3.0-Strangauszug mit den freigegebenen Bemessungswerten des Netzbetreibers importieren, optional mit GIS-Lage, und im Desk verfolgen."
weight = 11

[extra]
seo_title = "CGMES-3.0-Netzmodell eines Niederspannungsstrangs importieren"
group = "operate"
+++

FMS entscheidet auf einem Strangmodell: Transformator, Leitungsabschnitte und ihre
Bemessungswerte. Ein Netzplaner kann einen radialen Strang aus dem Netzmodell des Netzbetreibers
als CGMES-3.0-Betriebsmittelauszug in FMS übernehmen, zusammen mit den freigegebenen
Bemessungswerten des Netzbetreibers. Das entstehende Bundle öffnet sich direkt im Leitstand-Desk.
Telemetrie, Kundenanmeldungen und die Erlaubnis, Betriebsmittel zu steuern, kommen aus eigenen
Inbetriebnahmeschritten.

## Den Strang Elm ausprobieren {#try-the-elm-feeder}

Führen Sie diese Befehle mit dem installierten Dienst in einem leeren Verzeichnis aus. Das
Beispiel hat zwei abgehende Kabel an einer 0,4-kV-Sammelschiene.

```sh
fmsd example cim-feeder --out elm.xml
fmsd example cim-bindings --out bindings.json
fmsd import-cim --model elm.xml --bindings bindings.json
```

Ohne `--out` ist der Import ein Probelauf: Er gibt die Prüfung auf stdout aus und schreibt nichts.
Prüfen Sie, dass die Wurzel **Elm LV bus** ist, der Transformator einen Betriebs-Bemessungswert
von **250 kW** hat und die beiden Kabel **90 kW** und **120 kW**. Der Bericht identifiziert XML
und Bindings exakt über SHA-256.

```sh
fmsd import-cim --model elm.xml --bindings bindings.json --out elm.json
fmsd commission elm.json --on 2026-11-26
export FMS_REVIEW_TOKEN="$(openssl rand -hex 24)"
fmsd serve --bundle elm.json --port 0
```

Öffnen Sie die ausgegebene Adresse und melden Sie sich als `operator` mit dem Wert von
`FMS_REVIEW_TOKEN` an. Geben Sie unter **Netzübersicht** im Feld **Leitung oder Knoten finden**
**Orchard cable** ein und drücken Sie Enter. **Orchard junction** zeigt die ankommende
90-kW-Leitung, die ursprünglichen Kennungen von Leitung und Knoten und den Versorgungspfad zum
Transformator. Die Suche akzeptiert auch eine ursprüngliche mRID; passt ein Name auf mehrere
Zweige, prüfen Sie die Kennungen und wählen Sie den gemeinten. **Stammdaten** zeigt null
Anschlussobjekte. **Konfiguration** nennt die importierte Revision.

![Orchard junction im importierten Strang Elm ausgewählt. Der geöffnete Versorgungspfad verbindet den Transformator mit Orchard cable, mit dem Bemessungswert von 90 kW und beiden ursprünglichen Betriebsmittelkennungen in den Details.](../../../images/cim-feeder.png)

## Die Lage der Betriebsmittel ergänzen {#add-where-the-equipment-lies}

Das GIS des Netzbetreibers exportiert die Lage der Betriebsmittel als CGMES 3.0
GeographicalLocation-EU. Übergeben Sie dieses Dokument mit `--locations`, und der Desk zeichnet
den Strang neben dem Schema als Karte, genordet und mit Maßstab:

```sh
fmsd example cim-locations --out elm-gl.xml
fmsd import-cim --model elm.xml --locations elm-gl.xml --bindings bindings.json --out elm-map.json
```

Der Bericht ergänzt `"placed": 3` und den `locations_sha256` des Dokuments. Der Desk öffnet die
Netzübersicht auf **Karte**, neben dem Feld **Ausgewählter Knoten**; **Schema** schaltet zurück. Der Versorgungspfad des
gewählten Knotens ist in beiden Ansichten hervorgehoben.

| Regel | Warum |
|---|---|
| Eine `Location` je Betriebsmittel, die in `Location.PowerSystemResources` den Transformator oder einen Leitungsabschnitt nennt | Nur die Betriebsmittel dieses Strangs werden gezeichnet |
| `CoordinateSystem.crsUrn` ist `urn:ogc:def:crs:EPSG::4326`; `xPosition` ist die Länge, `yPosition` die Breite | WGS 84 ist die Konvention von CGMES GL. Exportieren Sie ein projiziertes Bezugssystem (UTM, Gauß-Krüger) neu als WGS 84 |
| Ein Punkt für den Transformator, 2–256 für eine Leitung, geordnet nach `sequenceNumber` | Der Verlauf einer Leitung darf in beide Richtungen angegeben sein; der Import dreht ihn so, dass er am speisenden Ende beginnt |
| Jedes Betriebsmittel verortet, oder kein `--locations` | Eine unvollständige Karte würde Betriebsmittel verbergen |

Das Lagedokument darf nur `Location`, `PositionPoint` und `CoordinateSystem` enthalten und muss
`Model.DependentOn` auf das Betriebsmittelmodell setzen. Seine Befunde tragen die Codes
`locations-profile`, `location-crs`, `location-coordinate`, `location-equipment`,
`location-missing`, `location-points` und `location-sequence`. Ein von Hand geschriebenes
Strangmodell kann dasselbe Objekt `locations` enthalten (Betriebsmittelkennung auf Punkte
`[longitude, latitude]`); `fmsd commission` prüft es auf dieselbe Weise.

Die Karte wird allein aus dem Modell gezeichnet. Der Desk lädt keine Kartenkacheln und stellt
keine Anfrage außerhalb von fmsd, sodass kein Kachelanbieter erfährt, wo der Strang liegt.
Anschlussobjekte werden nie verortet: Die Karte zeigt Betriebsmittel, Haushalte bleiben Anzahlen
je Knoten.

## Einen eigenen Auszug vorbereiten {#prepare-your-own-extract}

Das Importprofil ist `cgmes3-eq-radial-v1`. Liefern Sie einen in sich geschlossenen
UTF-8-CIM/XML-Auszug, der das Profil CGMES 3.0 Core Equipment deklariert. Er enthält einen
Transformator mit zwei Terminals, Verbindungsknoten und 1–256 AC-Leitungsabschnitte mit je zwei
Terminals, die auf der gewählten Seite einen zusammenhängenden Baum bilden. Geben Sie jedem Objekt
eine dauerhafte UUID: Die explizite NS-Wurzel und die Terminalverbindungen bestimmen, in welche
Richtung jeder Zweig gezeichnet wird, und Namen dürfen sich ändern, während die Kennungen stabil
bleiben.

| Eingabe | Was der Netzplaner liefert |
|---|---|
| Betriebsmittel-XML | Transformator, Verbindungsknoten, Terminals und AC-Leitungsabschnitte. Jede Leitung braucht ihren gesamten Längswiderstand in Ohm. |
| Strang und Revision | `feeder` identifiziert den Strang gegenüber FMS. `topology_revision` hält die geprüfte Modellrevision des Netzbetreibers fest. |
| Elektrische Grenze | Setzen Sie in `grid` die Felder `transformer_mrid`, `root_node_mrid` und `nominal_kv` (verkettet, größer als null und höchstens 1 kV). Der andere Transformatoranschluss ist die vorgelagerte Grenze. |
| Wirksame Bemessungswerte | Geben Sie in `grid.ratings_kw` dem Transformator und jeder Leitung einen positiven Wert `kw`, mit `equipment_mrid` als Schlüssel. Das sind Betriebs-Bemessungswerte aus dem technischen Prozess des Netzbetreibers; die Umrechnung eines Bemessungswerts in A oder MVA ist eine ausdrückliche technische Entscheidung. |

Verwenden Sie reguläre lokale Dateien: bis 8 MiB XML und 128 KiB JSON-Bindings. Neben
Leitungswiderstand und Terminalverknüpfungen darf ein Objekt Name, mRID, Beschreibung,
Terminal-Sequenznummer und symmetrische Phasen ABC oder ABCN tragen; jede andere Eigenschaft ist
ein Befund. Das Profil erwartet ein bereits ausgeschnittenes Strahlennetz: Ein Schalter, eine
Masche oder ein nicht aufgelöstes Terminal bedeutet, dass der Netzplaner die Topologie der Quelle
prüft, denn das Weglassen von Betriebsmitteln, die die Verbindungen ändern, würde die Bedeutung
des Modells ändern. Unsymmetrische Netze und weitere Verteilnetzbetriebsmittel decken die
IEC-Verteilnetzprofile ab, nicht dieser Import.
[ENTSO-E CGMES library](https://www.entsoe.eu/data/cim/cim-for-grid-models-exchange/) ·
[IEC 61968-13](https://webstore.iec.ch/en/publication/34213)

## Einen Befund beheben {#resolve-a-finding}

Ein zurückgewiesener Import gibt `"status": "needs-review"` aus, endet mit Exit-Code 1 und liefert
eine `diagnostic`: einen stabilen `code`, die Korrektur in `message`, das Quellobjekt `object`,
falls eines betroffen ist, und bei einem Befund im XML dessen `position` (ab 1 gezählt). Öffnen
Sie das Modell an dieser Zeile und Spalte.

```json
{
  "code": "unsupported-class",
  "message": "Breaker falls outside the four-class radial extract; review its connectivity before preparing the extract",
  "object": "f3e5e407-da87-429a-b673-000000000006",
  "position": { "line": 23, "column": 3 }
}
```

`truncated` bedeutet, dass die Datei vor dem Ende des Dokuments abbricht, typischerweise eine
unterbrochene Kopie: Übertragen oder exportieren Sie sie neu, statt sie zu bearbeiten. Befunde zu
den Bindings wie `missing-rating` nennen die `equipment_mrid` und tragen keine Position.

Bewahren Sie für eine Schichtübergabe den Bericht des Probelaufs bei den Quelldateien auf. Übergeben
Sie beim Öffnen des geprüften Exports dessen `export_sha256` an
`fmsd serve --bundle elm.json --expect-sha256 DIGEST`; ein verändertes Bundle scheitert an dieser
Prüfung, bevor sich der Desk öffnet.

Um eine Korrektur zu üben, entfernen Sie in einer Kopie der Bindings den Eintrag für Orchard mit
90 kW und starten den Import erneut. Er endet mit Exit-Code 1 und `missing-rating` für diese mRID.
Stellen Sie den freigegebenen Bemessungswert wieder her und wiederholen Sie den Probelauf.
Schreiben Sie in einen neuen Ausgabepfad, damit die vorige Prüfung erhalten bleibt. Als Nächstes
verbinden Sie Strang und Revision mit einer unabhängig freigegebenen Datenpunktliste.
[Live-Telemetrie Schritt für Schritt](@/docs/telemetry.de.md)
