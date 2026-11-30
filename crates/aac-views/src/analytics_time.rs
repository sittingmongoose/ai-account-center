//! The Analytics page's display-zone calendar: `analytics-usage.mjs`'s day, week and bucket arithmetic
//! (`dayStart`, `addDays`, `bucketStart`, `nextBucket`, `weekIndex`, `weekMonday`, `civilDayStart`, `isoDay`) over
//! the proven zone facts (`aac_num::intl::Zone`), in whole milliseconds.
//!
//! The page reads its zone from `Intl.DateTimeFormat`; the side that composes a view is handed the same facts (a
//! window of UTC offsets and the style its formatter proves), so every instant here has exactly one display-zone
//! date. An instant outside the proven window has no date at all, and every function says so with `None` rather
//! than inventing an offset — the caller then lets the page answer, as the rest of the layer does.
//!
//! Two midnights exist in this file on purpose, and they are not the same one:
//!
//! - [`day_start`] is `zonedDayStart`: midnight *arithmetic* on the offsets (the date's UTC midnight less the
//!   offset at two instants, then 15-minute steps). It is what every chart's bucket boundary is cut from.
//! - [`civil_day_start`] is `resolveCivilDayStart`: the earliest instant whose local date is `y-m-d`, found by
//!   probing and bisecting. A local day need not begin at midnight (Madeira's 1920-03-01 began at 01:00 local) and
//!   a date can be skipped entirely (Apia's 2011-12-30 does not exist); weeks are resolved through this one, so a
//!   clock change at a Monday's midnight cannot move a bucket off its week.

use aac_num::civil;
use aac_num::intl::Zone;

/// Milliseconds in an hour.
pub const H: i64 = 3_600_000;
/// Milliseconds in a day.
pub const D: i64 = 86_400_000;
/// Milliseconds in a week: the shortest multi-day bucket.
pub const WEEK: i64 = 7 * D;

/// A display-zone wall clock, truncated to the second as `Intl.DateTimeFormat` writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    /// The display-zone year.
    pub year: i64,
    /// The display-zone month, 1-12.
    pub month: i64,
    /// The display-zone day of the month.
    pub day: i64,
    /// The hour, 0-23 (`Intl` writes midnight as 24 in some locales; `zonedParts` folds it to 0).
    pub hour: i64,
    /// The minute, 0-59.
    pub minute: i64,
    /// The second, 0-59.
    pub second: i64,
}

impl Parts {
    /// `Date.UTC(year, month - 1, day)`: the UTC midnight of this wall-clock date, in ms.
    fn civil_ms(self) -> i64 {
        civil::days_from_civil(self.year, self.month, self.day) * D
    }
}

/// `Date.UTC(year, month - 1, day)` for a civil date, in ms.
fn civil_ms(year: i64, month: i64, day: i64) -> i64 {
    civil::days_from_civil(year, month, day) * D
}

/// The instant `ms` as the engine writes it, truncated to the second: the wall clock is `ms` plus the offset.
fn wall_second(zone: &Zone, ms: i64) -> Option<i64> {
    Some((ms + zone.offset_minutes(ms)? * 60_000).div_euclid(1000) * 1000)
}

/// `zonedParts`: the display-zone wall clock of an instant, second resolution.
pub fn parts(zone: &Zone, ms: i64) -> Option<Parts> {
    let (year, month, day) = zone.local_date(ms)?;
    let offset = zone.offset_minutes(ms)?;
    let local = (ms + offset * 60_000).div_euclid(1000) * 1000;
    let of_day = local.rem_euclid(D);
    Some(Parts {
        year,
        month,
        day,
        hour: of_day / H,
        minute: of_day / 60_000 % 60,
        second: of_day / 1000 % 60,
    })
}

/// `zonedHour`: the display-zone hour holding an instant, 0-23.
pub fn hour(zone: &Zone, ms: i64) -> Option<i64> {
    Some(parts(zone, ms)?.hour)
}

/// `zonedWeekday`: the display-zone weekday, Monday first (0-6).
pub fn weekday(zone: &Zone, ms: i64) -> Option<i64> {
    let part = parts(zone, ms)?;
    let days = civil::days_from_civil(part.year, part.month, part.day);
    Some((civil::weekday(days) as i64 + 6) % 7)
}

/// `zonedParts().weekdaySun0`: the display-zone weekday, Sunday first (0-6), the index the engine's short names
/// are written from.
pub fn weekday_sun0(zone: &Zone, ms: i64) -> Option<usize> {
    let part = parts(zone, ms)?;
    Some(civil::weekday(civil::days_from_civil(
        part.year, part.month, part.day,
    )))
}

/// `zonedDayStart`: midnight starting the display-zone day holding `ms`, by midnight arithmetic on the offsets.
/// This is the boundary every bucket is cut from, and it is what `dayStart` means.
pub fn day_start(zone: &Zone, ms: i64) -> Option<i64> {
    let want = parts(zone, ms)?.civil_ms();
    // the script's `offset(t)`: the wall clock of `t` less `t`, in whole milliseconds
    let offset = |at: i64| -> Option<i64> { Some(wall_second(zone, at)? - at) };
    let mut start = want - offset(want)?;
    start = want - offset(start)?;
    let step = 15 * 60_000;
    for _ in 0..8 {
        if parts(zone, start - step)?.civil_ms() != want {
            break;
        }
        start -= step;
    }
    for _ in 0..8 {
        if parts(zone, start)?.civil_ms() >= want {
            break;
        }
        start += step;
    }
    Some(start)
}

/// `zonedAddDays`: [`day_start`] shifted by whole display-zone days. Each step lands inside the next day (+25 h
/// forward clears a 25-hour Sunday, an hour back lands inside the day before) and re-truncates.
pub fn add_days(zone: &Zone, ms: i64, days: i64) -> Option<i64> {
    let mut start = day_start(zone, ms)?;
    for _ in 0..days.max(0) {
        start = day_start(zone, start + 90_000_000)?;
    }
    for _ in 0..(-days).max(0) {
        start = day_start(zone, start - H)?;
    }
    Some(start)
}

/// `zonedMonthStart`: midnight starting the display-zone month holding `ms`.
pub fn month_start(zone: &Zone, ms: i64) -> Option<i64> {
    let day = parts(zone, ms)?.day;
    add_days(zone, day_start(zone, ms)?, 1 - day)
}

/// `sameDay`: two instants in one display-zone day.
pub fn same_day(zone: &Zone, a: i64, b: i64) -> Option<bool> {
    Some(day_start(zone, a)? == day_start(zone, b)?)
}

/// `isoDay`: the display-zone date of an instant as `YYYY-MM-DD` (the custom-range action carries whole local
/// days).
pub fn iso_day(zone: &Zone, ms: i64) -> Option<String> {
    let part = parts(zone, ms)?;
    Some(format!("{}-{:02}-{:02}", part.year, part.month, part.day))
}

/// `WEEK_EPOCH`: the Monday multi-week buckets stay aligned to (`Date.UTC(2001, 0, 1)`).
fn week_epoch() -> i64 {
    civil_ms(2001, 1, 1)
}

/// `weekIndex`: `ms`'s local Monday as a whole number of weeks after [`week_epoch`], counted on the civil calendar
/// (a clock change shifts elapsed hours, never this).
pub fn week_index(zone: &Zone, ms: i64) -> Option<i64> {
    let part = parts(zone, ms)?;
    Some((part.civil_ms() - week_epoch()).div_euclid(WEEK))
}

/// `bucketWeek`: the first week index of the `weeks`-week bucket holding `ms`: whole weeks on the civil calendar
/// from the epoch, so the buckets tile the calendar and not the elapsed time.
pub fn bucket_week(zone: &Zone, ms: i64, weeks: i64) -> Option<i64> {
    let weeks = weeks.max(1);
    let week = week_index(zone, ms)?;
    Some(week - week.rem_euclid(weeks))
}

/// `resolveCivilDayStart`: the earliest instant whose display-zone date is `year-month-day`.
///
/// A skipped date has no instant at all (Apia's 2011-12-30); it falls back to the UTC midnight's own day start,
/// exactly as the script does.
pub fn civil_day_start(zone: &Zone, year: i64, month: i64, day: i64) -> Option<i64> {
    let date = civil_ms(year, month, day);
    let date_of = |at: i64| -> Option<i64> { Some(parts(zone, at)?.civil_ms()) };
    // the common case: noon UTC is inside the local day and its midnight is the date's first instant
    let quick = day_start(zone, date + 12 * H)?;
    if date_of(quick)? == date && date_of(quick - 1)? != date {
        return Some(quick);
    }
    // a probe inside the local day: the offset range (−12..+14 h) puts UTC noon on the date for nearly every zone
    let mut inside = None;
    for hours in [12, 0, 6, 18, 24, -6] {
        let at = date + hours * H;
        if date_of(at)? == date {
            inside = Some(at);
            break;
        }
    }
    let Some(inside) = inside else {
        return day_start(zone, date);
    };
    // step back an hour at a time to the last hour before the date begins, then bisect that hour to the millisecond
    let mut after = inside;
    let mut before = inside - H;
    for _ in 0..20_000 {
        if date_of(before)? < date {
            break;
        }
        after = before;
        before -= H;
    }
    while after - before > 1 {
        let mid = before + (after - before) / 2;
        if date_of(mid)? >= date {
            after = mid;
        } else {
            before = mid;
        }
    }
    Some(after)
}

/// `weekMonday`: the Monday `weeks` weeks after [`week_epoch`], as the earliest instant of that display-zone date.
pub fn week_monday(zone: &Zone, weeks: i64) -> Option<i64> {
    let (year, month, day) = civil::civil_from_days((week_epoch() + weeks * WEEK).div_euclid(D));
    civil_day_start(zone, year, month, day)
}

/// `Math.round(step / unit)`, the step sizes the page uses being whole hours: `(step + unit/2) / unit`.
fn round_step(step: i64, unit: i64) -> i64 {
    (step + unit / 2).div_euclid(unit)
}

/// `bucketStart`: the first instant of the bucket of size `step` that holds `ms`. Weeks are resolved through the
/// civil week index, days through midnight, hours from the day's start.
pub fn bucket_start(zone: &Zone, ms: i64, step: i64) -> Option<i64> {
    if step >= WEEK {
        return week_monday(zone, bucket_week(zone, ms, round_step(step, WEEK).max(1))?);
    }
    if step >= D {
        return day_start(zone, ms);
    }
    let hours = step / H;
    let start = day_start(zone, ms)?;
    Some(start + (ms - start).div_euclid(hours * H) * (hours * H))
}

/// `nextBucket`: the first instant of the bucket after the one holding `ms`, never past the next local day for an
/// hourly step.
pub fn next_bucket(zone: &Zone, ms: i64, step: i64) -> Option<i64> {
    if step >= WEEK {
        let weeks = round_step(step, WEEK).max(1);
        return week_monday(zone, bucket_week(zone, ms, weeks)? + weeks);
    }
    if step >= D {
        return add_days(zone, ms, 1);
    }
    Some((bucket_start(zone, ms, step)? + (step / H) * H).min(add_days(zone, ms, 1)?))
}

/// `weekBucketCount`: how many `weeks`-week Monday buckets `[from, to)` is cut into, counted on the local calendar
/// the buckets enumerate (a daylight-saving change shifts elapsed hours, never this count).
pub fn week_bucket_count(zone: &Zone, from: i64, to: i64, weeks: i64) -> Option<usize> {
    if !(to > from) {
        return Some(0);
    }
    let weeks = weeks.max(1);
    let first = bucket_week(zone, from, weeks)?;
    // an end exactly on a bucket's Monday midnight would start a bucket the enumeration's `t < e` excludes
    let last = week_index(zone, to - 1)?;
    Some(((last - first).div_euclid(weeks) + 1).max(0) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The proven zone facts of America/New_York from 2025-10-01 through 2027, as the page's own `Intl` reports them
    /// (`Intl.DateTimeFormat({timeZoneName: 'longOffset'})` in Node 26 on Nas1 printed exactly these four rows).
    fn new_york() -> Zone {
        Zone::proven(
            civil_ms(2025, 10, 1),
            civil_ms(2027, 1, 1),
            &[
                [civil_ms(2025, 10, 1), -240],
                [1_762_063_200_000, -300],
                [1_772_953_200_000, -240],
                [1_793_512_800_000, -300],
            ],
        )
        .expect("New York from October 2025 through 2027")
    }

    fn apia_2011() -> Zone {
        Zone::proven(
            1_322_697_600_000,
            1_325_620_800_000,
            &[[1_322_697_600_000, -600], [1_325_239_200_000, 840]],
        )
        .expect("Apia at the end of 2011")
    }

    /// Every expected instant below is the script's own answer for the same input (`node`, `analytics-usage.mjs`
    /// with the display zone set; the six instants cover the fall-back, the skipped spring hour and a plain
    /// November afternoon).
    #[test]
    fn days_and_buckets_are_the_scripts_own() {
        let zone = new_york();
        // 2025-11-05T10:50Z: "4 AM" local, after the fall back
        assert_eq!(
            parts(&zone, 1_762_335_000_000).map(|p| (p.hour, p.minute)),
            Some((4, 30))
        );
        assert_eq!(day_start(&zone, 1_762_335_000_000), Some(1_762_318_800_000));
        assert_eq!(
            add_days(&zone, 1_762_335_000_000, 1),
            Some(1_762_405_200_000)
        );
        assert_eq!(
            add_days(&zone, 1_762_335_000_000, -1),
            Some(1_762_232_400_000)
        );
        assert_eq!(
            bucket_start(&zone, 1_762_335_000_000, 4 * H),
            Some(1_762_333_200_000)
        );
        assert_eq!(
            next_bucket(&zone, 1_762_335_000_000, 4 * H),
            Some(1_762_347_600_000)
        );
        assert_eq!(
            bucket_start(&zone, 1_762_335_000_000, H),
            Some(1_762_333_200_000)
        );
        assert_eq!(
            next_bucket(&zone, 1_762_335_000_000, H),
            Some(1_762_336_800_000)
        );
        assert_eq!(
            bucket_start(&zone, 1_762_335_000_000, D),
            Some(1_762_318_800_000)
        );
        assert_eq!(
            bucket_start(&zone, 1_762_335_000_000, WEEK),
            Some(1_762_146_000_000)
        );
        assert_eq!(
            next_bucket(&zone, 1_762_335_000_000, WEEK),
            Some(1_762_750_800_000)
        );
        assert_eq!(
            bucket_start(&zone, 1_762_335_000_000, 2 * WEEK),
            Some(1_762_146_000_000)
        );
        assert_eq!(
            next_bucket(&zone, 1_762_335_000_000, 2 * WEEK),
            Some(1_763_355_600_000)
        );
        // 2026-11-02T00:00Z: local midnight of a November Sunday, the plain case
        assert_eq!(day_start(&zone, 1_793_572_800_000), Some(1_793_505_600_000));
        assert_eq!(
            add_days(&zone, 1_793_572_800_000, 1),
            Some(1_793_595_600_000)
        );
        assert_eq!(
            add_days(&zone, 1_793_572_800_000, -1),
            Some(1_793_419_200_000)
        );
        // 2026-03-08T08:30Z: the hour after the spring forward (a 23-hour local day)
        assert_eq!(day_start(&zone, 1_772_958_600_000), Some(1_772_946_000_000));
        assert_eq!(
            add_days(&zone, 1_772_958_600_000, 1),
            Some(1_773_028_800_000)
        );
        assert_eq!(hour(&zone, 1_772_958_600_000), Some(4));
        assert_eq!(hour(&zone, 1_772_955_000_000), Some(3));
        // `zonedMonthStart` is midnight arithmetic on the day start, seven days at a time: node writes
        // 1772341200000 (2026-03-01T05:00Z, March's first instant) for the March reading
        assert_eq!(
            month_start(&zone, 1_772_958_600_000),
            Some(1_772_341_200_000)
        );
        assert_eq!(
            month_start(&zone, 1_793_572_800_000),
            Some(1_793_505_600_000)
        );
        assert_eq!(
            month_start(&zone, 1_762_335_000_000),
            Some(1_761_969_600_000)
        );
    }

    /// `weekIndex` and the Monday resolution: a Monday bucket is a civil date first, an instant second, so a zone
    /// whose local day starts at 01:00 still puts the bucket on its own Monday.
    #[test]
    fn weeks_land_on_their_civil_monday() {
        let zone = new_york();
        // 2025-11-05 is a Wednesday in week 1296 after 2001-01-01
        assert_eq!(week_index(&zone, 1_762_335_000_000), Some(1296));
        assert_eq!(week_monday(&zone, 1296), Some(1_762_146_000_000));
        // 2025-11-01 (a Saturday) through 2025-11-10: two Mondays, so two one-week buckets
        assert_eq!(
            week_bucket_count(&zone, 1_761_969_600_000, 1_762_750_800_000, 1),
            Some(2)
        );
        assert_eq!(
            week_bucket_count(&zone, 1_762_335_000_000, 1_762_405_200_000, 1),
            Some(1)
        );
        assert_eq!(
            week_bucket_count(&zone, 1_762_335_000_000, 1_762_335_000_000, 1),
            Some(0)
        );
    }

    /// A date the display zone skipped has no first instant: `addDays` steps over it, exactly once, and the
    /// calendar says the day after the day before.
    #[test]
    fn a_skipped_date_is_stepped_over() {
        let zone = apia_2011();
        // 2011-12-29T12:00Z is 2011-12-29 02:00 local, ten hours behind UTC until the switch to +14
        assert_eq!(
            iso_day(&zone, 1_325_160_000_000).as_deref(),
            Some("2011-12-29")
        );
        assert_eq!(day_start(&zone, 1_325_160_000_000), Some(1_325_152_800_000));
        // the next day is the 31st: the 30th never existed
        assert_eq!(
            add_days(&zone, 1_325_160_000_000, 1),
            Some(1_325_239_200_000)
        );
        assert_eq!(
            iso_day(&zone, add_days(&zone, 1_325_160_000_000, 1).expect("a day")).as_deref(),
            Some("2011-12-31")
        );
        assert_eq!(
            same_day(&zone, 1_325_160_000_000, 1_325_152_800_000),
            Some(true)
        );
        assert_eq!(
            same_day(&zone, 1_325_160_000_000, 1_325_239_200_000),
            Some(false)
        );
    }

    /// An instant outside the proven window has no date: the layer declines instead of guessing an offset.
    #[test]
    fn outside_the_window_there_is_no_date() {
        let zone = new_york();
        assert_eq!(parts(&zone, 0), None);
        assert_eq!(day_start(&zone, 0), None);
        assert_eq!(bucket_start(&zone, 0, WEEK), None);
        assert_eq!(iso_day(&zone, 0), None);
    }
}
