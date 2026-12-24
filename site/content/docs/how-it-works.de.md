+++
title = "Funktionsweise"
description = "Wie FMS aus Messwerten einen Netzzustand ermittelt, steuerbare Verbrauchseinrichtungen nach § 14a begrenzt, jeden Befehl verfolgt und nachweist."
weight = 2

[extra]
seo_title = "Wie netzorientierte Steuerung nach § 14a funktioniert"
group = "start"
+++

```text
measurements ─▶ grid state ──posterior──▶ decision ──commands──▶ dispatch ─▶ MSB ─▶ Steuerbox
profiles     ─▶ (estimator)  mean + σ     (controllers) + reasons (tracker)  ◀─ acknowledgements
                                             │ every output
                                             ▼
                                          evidence ─▶ documentation · VNBdigital
```

## Eine Engine ohne Ein- und Ausgabe {#one-engine-no-i-o}

`Engine::step(input, now)` nimmt eine Eingabe und die Uhrzeit entgegen und gibt zurück, was sie bewirkt hat. Die Engine besitzt weder Socket noch Thread, Datenbank oder Uhr. Messwerte, Profile, Quittungen, ein verlorener Kommunikationskanal und eine Anweisung aus dem Netzbetrieb sind sämtlich Eingaben; ein `Tick` löst einen Regelzyklus aus. Wer die ursprünglichen, mit Zeitstempel versehenen Eingaben erneut einspielt, erhält jede Entscheidung wieder. Simulator und Edge-Dienst verwenden dieselbe Engine.

## Der Zyklus {#the-cycle}

1. **Buchführung.** Nicht quittierte Befehle werden wiederholt; nach dem letzten Versuch gilt die Ressource als *unbekannt*. Abgelaufene Begrenzungen enden.
2. **Netzzustand.** Der Schätzer macht aus aktuellen Messwerten und Profilen eine A-posteriori-Verteilung über jeden Netzanschluss. Daraus folgen Lastflüsse und Spannungen, jeweils mit Standardabweichung. Siehe [Netzzustandsermittlung](@/docs/grid-state.de.md).
3. **Entscheidung.** Jedes Kabel, der Transformator und die niedrigste Spannung haben einen Regler. Ein Regler greift ein, wenn seine Schätzung *bestimmt* ist und die Schwelle überschreitet. Er hält eine Tiefe zwischen 0 und 1, die für jede steuerbare Verbrauchseinrichtung (SteuVE) gilt, auf die er zugreift. Siehe [Entscheidung](@/docs/decision.de.md).
4. **Änderungen.** Tiefere Reduzierungen gehen zuerst hinaus, dann schrittweise Rücknahmen, dann Freigaben. Das Regelwerk begrenzt, wie viele Ressourcen in einem Zyklus ihren Zustand wechseln (standardmäßig die Hälfte des Strangs). Verlängerungen halten die Endzeitpunkte in der Zukunft.
5. **Nachweis.** Jede Ausgabe geht in das hashverkettete Nachweisprotokoll. Siehe [Nachweis](@/docs/evidence.de.md).

## Was das FMS für wirksam hält {#what-the-fms-believes-is-in-effect}

| Zustand | Bedeutung | Die Planung nimmt an |
|---|---|---|
| Idle | keine Reduzierung | nichts |
| Commanded | gesendet, noch nicht quittiert | die angewiesene Begrenzung |
| Confirmed | von der Steuerbox quittiert | die angewiesene Begrenzung |
| Failsafe | Kommunikation verloren; das EMS hält seinen Failsafe-Wert für 2–24 h | den Failsafe-Wert, danach nichts |
| Unknown | nie quittiert | nichts: die für das Netz vorsichtige Annahme |
