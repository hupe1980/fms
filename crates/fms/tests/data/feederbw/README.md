# FeederBW excerpt

One winter week (13–19 January 2025, Berlin time) of 1-minute feeder-head active power for three
test-split feeders (F168, F184, F190), and their rows of `feeder_metadata.csv`.

Source: FeederBW, Treutlein et al., *Scientific Data* 13, 1283 (2026),
[Zenodo record 19550073](https://zenodo.org/records/19550073), measured by Netze BW.
Licence: [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes: only
`timestamp_UTC` and `active_power_kW` kept, rounded to watts, rows without a value dropped.

Cut with `uv run --with pyarrow python -I scripts/feederbw-excerpt.py crates/fms/tests/data/feederbw`.
FeederBW has no topology, so `fms bench feeder` runs this load on a synthetic feeder.
