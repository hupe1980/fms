# WPuQ excerpt

`households.csv`: 33 single-family houses with heat pumps, 10–23 February 2020, 15 minutes, for
`fms bench households`. Columns `station_l1…l3` are the transformer's phase-to-neutral voltages in
volts; `SFH<n>_l1…l3` are a house's household meter plus heat pump per phase in watts.

Source: WPuQ, Schlemminger et al., *Scientific Data* 9, 56 (2022),
[Zenodo record 5642902](https://zenodo.org/records/5642902),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes: the two meters of a house are
added; a heat pump recorded only as a total is spread evenly over the phases; a house with a missing
value in the window is left out. The dataset does not describe the cables, so the bench puts these
houses on a synthetic feeder.

Cut with `scripts/wpuq-excerpt.py`, whose first lines give the command.
