+++
title = "Mindestleistungsrechner"
description = "Was einem Netzanschluss nach § 14a zusteht: die Mindestleistung nach BK6-22-300 Ziff. 4.5, für ein EMS oder für Direktansteuerung."
template = "floor.html"

[extra]
seo_title = "Mindestleistung nach § 14a EnWG berechnen (BK6-22-300)"
+++

## So wird gerechnet {#how-it-is-computed}

- **Wer zählt.** Nur ein Gerät über 4,2 kW ist eine SteuVE: ein nicht öffentlicher Ladepunkt, eine
  Wärmepumpe einschließlich ihres Heizstabs, eine Raumkühlung oder ein Speicher, wenn er lädt.
  Mehrere Wärmepumpen hinter einem Anschluss bilden eine SteuVE, wenn ihre Summe über 4,2 kW liegt,
  ebenso mehrere Kühlgeräte (Ziff. 2.4.2).
- **Direktansteuerung** (Ziff. 4.5.1). Jeder SteuVE stehen 4,2 kW zu. Einer Wärmepumpe oder Kühlung
  über 11 kW stehen stattdessen 0,4 × ihre Leistung zu.
- **Ein EMS** (Ziff. 4.5.2). Dem Anschluss stehen 4,2 kW + (n − 1) · GZF · 4,2 kW zu. Der
  Gleichzeitigkeitsfaktor läuft 0,8, 0,75, 0,7 … bis 0,45 ab neun SteuVE. Sind Wärmepumpen oder
  Kühlungen über 11 kW im EMS, ist der erste Term 0,4 × ihre summierte Leistung.

fms sendet nie eine Begrenzung unter diesen Wert. Braucht das Netz mehr, als die Mindestleistungen
hergeben, nennt es die fehlenden Kilowatt; tiefer schneidet es nicht. Dieselbe Rechnung läuft auf
der Kommandozeile:

```console
$ fms floor heat-pump:9 wallbox:11
$ fms floor --mode direct heat-pump:15
```
