# FeederBW excerpt

One winter week (13–19 January 2025, Berlin time) of 1-minute feeder-head active power for three
test-split feeders (F168, F184, F190), and their rows of `feeder_metadata.csv`.

Source: FeederBW, Treutlein et al., *Scientific Data* 13, 1283 (2026),
[Zenodo record 19550073](https://zenodo.org/records/19550073), measured by Netze BW.
Licence: [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes: only
`timestamp_UTC` and `active_power_kW` kept, rounded to watts, rows without a value dropped.

Cut with `uv run --with pyarrow python -I scripts/feederbw-excerpt.py crates/fms/tests/data/feederbw`.
FeederBW has no topology, so `fms bench feeder` runs this load on a synthetic feeder.

`F<n>-15min.csv`: nine winter weeks (18 November 2024 – 19 January 2025) of 15-minute means of the
same feeders, for `fms bench forecast`; a quarter hour with a missing minute is left out. Cut with
`… scripts/feederbw-excerpt.py --quarter-hours crates/fms/tests/data/feederbw`.

`F<n>-chronos2.csv`: Chronos-2's day-ahead deciles for the 28 scored days, issued 10:00 Berlin the day
before, written by `scripts/chronos-baseline.py` on 2026-12-15 (`amazon/chronos-2` at revision
`29ec3766d36d6f73f0696f85560a422f50e8498c`, chronos-forecasting 3.0.0, Apache-2.0; no weather input). Kept so the comparison reproduces without torch.

`F<n>-weather.csv`: FeederBW's hourly DWD ICON weather for each feeder over the same nine weeks,
`timestamp_utc,temperature_c,radiation_w_m2` (direct plus diffuse), from the record's
`weather_data.parquet`. Cut with `… scripts/feederbw-excerpt.py --weather crates/fms/tests/data/feederbw`.
The dataset's weather is a 1–3 h forecast (Kaas et al., arXiv 2607.01966, Sec. 4.1): for a
day-ahead model it is an upper bound on what a real forecast gives.

`F<n>-chronos2-weather.csv`: as `F<n>-chronos2.csv`, with `--weather F<n>-weather.csv`: Chronos-2
reads temperature and radiation as past and future covariates, interpolated to the quarter hour.
