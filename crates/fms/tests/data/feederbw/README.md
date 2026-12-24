# FeederBW excerpt, Chronos-3's forecasts and the weather

Three test-split feeders of FeederBW (F168, F184, F190), active power at the feeder head.

| File | What it holds | Written by |
|---|---|---|
| `F<n>.csv`, `metadata.csv` | One winter week (13–19 January 2025, Berlin time), 1 minute, for `fms bench feeder`; the feeders' master data | `scripts/feederbw-excerpt.py` |
| `F<n>-15min.csv` | 20 January to 23 March 2025, 15-minute means, for `fms bench forecast`; a quarter hour with a missing minute is left out | `scripts/feederbw-excerpt.py --quarter-hours` |
| `weather-day-ahead.csv` | Hourly temperature and radiation as forecast about a day before, with `available_at`; the mean over five places in Baden-Württemberg | `scripts/day-ahead-weather.py` |
| `F<n>-chronos3.csv` | Chronos-3's day-ahead deciles for the 28 scored days, issued 10:00 Berlin the day before | `scripts/chronos-baseline.py` |
| `F<n>-chronos3-weather.csv` | The same, with `weather-day-ahead.csv` as covariates | `scripts/chronos-baseline.py --weather` |

Each script's first lines give its command and pin what it reads. The forecasts are kept so the
comparison reproduces without torch.

**Sources**

- FeederBW: Treutlein et al., *Scientific Data* 13, 1283 (2026),
  [Zenodo record 19550073](https://zenodo.org/records/19550073), measured by Netze BW,
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes: only the timestamp and the
  active power kept, rounded to watts, rows without a value dropped. It has no topology, so
  `fms bench feeder` runs this load on a synthetic feeder.
- Weather: DWD ICON-EU, through [Open-Meteo](https://open-meteo.com/)'s previous-runs archive, CC BY 4.0.
- Chronos-3: Amazon, Apache-2.0. Its training data ends on 15 January 2025, before the excerpt begins.
