// Every number, date and time the desk shows, in the language on screen. Values are formatted
// here, never computed; a time is always Europe/Berlin and names its zone.
import { lang, t } from "./words";

const locale = () => (lang === "de" ? "de-DE" : "en-GB");
/** A narrow no-break space keeps a unit beside its value. */
const thin = "\u202f";
const made = new Map<string, Intl.NumberFormat | Intl.DateTimeFormat>();

function numbers(options: Intl.NumberFormatOptions) {
  const key = locale() + JSON.stringify(options);
  const known = made.get(key) as Intl.NumberFormat | undefined;
  const format = known ?? new Intl.NumberFormat(locale(), options);
  made.set(key, format);
  return format;
}

/** At most `digits` decimals: the default keeps every milliwatt and drops binary noise. A true minus sign. */
export const number = (value: number, digits = 6) =>
  numbers({ maximumFractionDigits: digits }).format(value).replace("-", "\u2212");
/** An estimate: always three decimals, so its spread lines up. */
export const estimate = (value: number) =>
  numbers({ minimumFractionDigits: 3, maximumFractionDigits: 3 }).format(value).replace("-", "\u2212");
export const quantity = (value: number, unit: string, digits?: number) =>
  `${number(value, digits)}${thin}${unit}`;
export const kw = (value: number) => quantity(value, "kW");
/** A voltage as a share of nominal, to the third decimal. */
export const perUnit = (value: number) => `${estimate(value)}${thin}p.u.`;
/** A power in kW or a busbar voltage in V, in the unit the service names. */
export const reading = (value: number, unit: "kW" | "V") =>
  quantity(value, unit, unit === "V" ? 1 : undefined);
export const seconds = (value: number, digits = 9) => quantity(value, "s", digits);

/** A share of one as a percentage. An evidence record is untyped, so anything else shows as a dash. */
export const percent = (share: unknown, digits = 1) =>
  typeof share === "number"
    ? numbers({ style: "percent", maximumFractionDigits: digits }).format(share)
    : "–";

function dates(kind: "instant" | "clock" | "day") {
  const key = locale() + kind;
  const day = { day: "2-digit", month: lang === "de" ? "2-digit" : "short", year: "numeric" } as const;
  const clock = { hour: "2-digit", minute: "2-digit", second: "2-digit" } as const;
  const options = {
    instant: { ...day, ...clock, timeZoneName: "short" } as const,
    clock,
    day,
  }[kind];
  const known = made.get(key) as Intl.DateTimeFormat | undefined;
  const format = known ?? new Intl.DateTimeFormat(locale(), { timeZone: "Europe/Berlin", ...options });
  made.set(key, format);
  return format;
}

export const instant = (at: string | number) => dates("instant").format(new Date(at));
export const clock = (at: string | number) => dates("clock").format(new Date(at));
/** A calendar day without a time, as `2026-01-15`. */
export const day = (iso: string) => dates("day").format(new Date(`${iso}T12:00:00Z`));

/** How long ago, for less than a day; nothing beyond that. A time in the future is named. */
export function relative(at: string, now = Date.now()): string | undefined {
  const minutes = Math.floor((now - Date.parse(at)) / 60_000);
  if (minutes < -1) return t.time.ahead;
  if (minutes < 1) return t.time.now;
  if (minutes < 60) return t.time.ago(number(minutes), "min");
  return minutes < 1440 ? t.time.ago(number(Math.floor(minutes / 60)), "h") : undefined;
}

/** The time between a sample and the snapshot that shows it. */
export function sampleAge(measured: string | null, snapshotAt: string): string {
  const age = measured ? Math.floor((Date.parse(snapshotAt) - Date.parse(measured)) / 1000) : Number.NaN;
  if (!Number.isFinite(age)) return "–";
  if (age < 0) return t.time.aheadOfSnapshot;
  return age < 60 ? seconds(age) : `${quantity(Math.floor(age / 60), "min")} ${seconds(age % 60)}`;
}

/** A map distance on its scale bar. */
export const distance = (metres: number) =>
  metres >= 1000 ? quantity(metres / 1000, "km") : quantity(metres, "m");
