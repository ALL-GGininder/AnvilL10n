//! 什麼時候該自動備份。時間由參數傳入，日光節約時間、月底和調整時鐘才測得到。

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx};

use crate::folder::{BackupPlan, Every};

/// 當地的日期和時間，只到分鐘。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Local {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// 1970-01-01 起的第幾天。
fn days(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, month) = (year.div_euclid(400), i64::from(month));
    let of_era = year.rem_euclid(400);
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// 第幾天換回年月日。
fn date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

fn month_days(year: i64, month: u32) -> u32 {
    let next = if month == 12 { days(year + 1, 1, 1) } else { days(year, month + 1, 1) };
    (next - days(year, month, 1)) as u32
}

impl Local {
    /// 1970-01-01 起的第幾天。
    pub fn days(&self) -> i64 {
        days(self.year, self.month, self.day)
    }

    /// 第幾天換回年月日。
    pub fn date(day: i64) -> (i64, u32, u32) {
        date(day)
    }

    /// 1970 年起的秒數換成當地時間，照那一天的日光節約時間。
    pub fn at(seconds: u64) -> Option<Self> {
        let ticks = seconds.checked_add(11_644_473_600)?.checked_mul(10_000_000)?;
        let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        // SAFETY: 全部是 0 的結構是有效的初值，只寫入區域變數；時區是空的代表目前的。
        let local = unsafe {
            let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = std::mem::zeroed();
            if FileTimeToSystemTime(&file, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) == 0
            {
                return None;
            }
            local
        };
        Some(Self {
            year: local.wYear.into(),
            month: local.wMonth.into(),
            day: local.wDay.into(),
            hour: local.wHour.into(),
            minute: local.wMinute.into(),
        })
    }

    /// 用在檔名，例如 `20261225-040000`（秒固定是 0，同一分鐘有兩份時呼叫的一方會加編號）。
    pub fn stamp(&self) -> String {
        format!("{:04}{:02}{:02}-{:02}{:02}", self.year, self.month, self.day, self.hour, self.minute)
    }
}

fn clock(at: &str) -> (u32, u32) {
    let parsed = at.split_once(':').and_then(|(hour, minute)| Some((hour.parse().ok()?, minute.parse().ok()?)));
    parsed.filter(|(hour, minute)| *hour < 24 && *minute < 60).unwrap_or((4, 0))
}

/// 在 `now` 之前（含）最近的一次排定時間。每 N 小時的不看時鐘，所以沒有。
fn latest(plan: &BackupPlan, now: Local) -> Option<Local> {
    let (hour, minute) = clock(&plan.at);
    let on = |day: i64| {
        let (year, month, day) = date(day);
        Local { year, month, day, hour, minute }
    };
    let today = days(now.year, now.month, now.day);
    match plan.every {
        Every::Off | Every::Hours => None,
        Every::Day => [today, today - 1].map(on).into_iter().find(|at| *at <= now),
        // 1970-01-01 是星期四。
        Every::Week => (today - 7..=today)
            .rev()
            .filter(|day| (day + 4).rem_euclid(7) == i64::from(plan.number % 7))
            .map(on)
            .find(|at| *at <= now),
        Every::Month => {
            let before = if now.month == 1 { (now.year - 1, 12) } else { (now.year, now.month - 1) };
            [(now.year, now.month), before]
                .map(|(year, month)| {
                    // 沒有 31 日的月份，改在最後一天。
                    let day = plan.number.clamp(1, 31).min(month_days(year, month));
                    Local { year, month, day, hour, minute }
                })
                .into_iter()
                .find(|at| *at <= now)
        }
    }
}

/// 上次備份是 `last` 時，現在該不該備份。
pub fn due(plan: &BackupPlan, last: u64, now: u64) -> bool {
    match plan.every {
        Every::Off => false,
        // 時鐘往回調時，`now` 比 `last` 小，等時間重新走到。
        Every::Hours => now.saturating_sub(last) >= u64::from(plan.number.max(1)) * 3_600,
        _ => match (Local::at(last), Local::at(now)) {
            (Some(last), Some(now)) => due_local(plan, last, now),
            _ => false,
        },
    }
}

fn due_local(plan: &BackupPlan, last: Local, now: Local) -> bool {
    latest(plan, now).is_some_and(|at| last < at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Local {
        let n: Vec<i64> = text.split(['-', ' ', ':']).map(|part| part.parse().unwrap()).collect();
        Local { year: n[0], month: n[1] as u32, day: n[2] as u32, hour: n[3] as u32, minute: n[4] as u32 }
    }

    fn plan(every: Every, number: u32, at: &str) -> BackupPlan {
        BackupPlan { every, number, at: at.into(), ..BackupPlan::default() }
    }

    #[test]
    fn dates_go_both_ways() {
        assert_eq!((days(1970, 1, 1), days(2026, 12, 25)), (0, 20_812));
        for day in -200_000..200_000 {
            let (year, month, of_month) = date(day);
            assert_eq!(days(year, month, of_month), day);
        }
        assert_eq!((month_days(2028, 2), month_days(2026, 2), month_days(2026, 12)), (29, 28, 31));
    }

    /// 一分鐘一分鐘往前走，數出做了幾次。`skip`：某個時刻跳到另一個時刻（日光節約時間、睡眠、調整時鐘）。
    fn walk(plan: &BackupPlan, from: &str, to: &str, skip: &[(&str, &str)]) -> Vec<Local> {
        let next = |now: Local| {
            let minutes = days(now.year, now.month, now.day) * 1_440 + i64::from(now.hour * 60 + now.minute) + 1;
            let (year, month, day) = date(minutes.div_euclid(1_440));
            let rest = minutes.rem_euclid(1_440) as u32;
            Local { year, month, day, hour: rest / 60, minute: rest % 60 }
        };
        let (mut now, end, mut last, mut done) = (at(from), at(to), at(from), vec![]);
        let mut skip = skip.to_vec();
        while now < end {
            if due_local(plan, last, now) {
                done.push(now);
                last = now;
            }
            now = next(now);
            if let Some(index) = skip.iter().position(|(from, _)| at(from) == now) {
                now = at(skip.remove(index).1);
            }
        }
        done
    }

    /// P6-U3 第 7 條。
    #[test]
    fn nothing_is_missed_or_repeated() {
        let daily = plan(Every::Day, 1, "04:00");
        assert_eq!(walk(&daily, "2026-12-30 12:00", "2027-01-03 12:00", &[]).len(), 4);
        // 日光節約時間開始：2:30 不存在，改在 3:00 補做一次。
        let half = plan(Every::Day, 1, "02:30");
        let done = walk(&half, "2026-03-07 12:00", "2026-03-10 00:00", &[("2026-03-08 02:00", "2026-03-08 03:00")]);
        assert_eq!(done, [at("2026-03-08 03:00"), at("2026-03-09 02:30")]);
        // 結束：1:30 出現兩次，只做一次。
        let early = plan(Every::Day, 1, "01:30");
        let done = walk(&early, "2026-10-31 12:00", "2026-11-02 12:00", &[("2026-11-01 02:00", "2026-11-01 01:00")]);
        assert_eq!(done, [at("2026-11-01 01:30"), at("2026-11-02 01:30")]);
        // 睡了三天才醒來：馬上補一次，不是三次。
        let done = walk(&daily, "2026-06-01 12:00", "2026-06-06 00:00", &[("2026-06-01 13:00", "2026-06-04 13:00")]);
        assert_eq!(done, [at("2026-06-04 13:00"), at("2026-06-05 04:00")]);
        // 時鐘往回調一天：那一天不重做，之後照常。
        let done = walk(&daily, "2026-06-01 12:00", "2026-06-05 00:00", &[("2026-06-03 05:00", "2026-06-02 05:00")]);
        assert_eq!(done, [at("2026-06-02 04:00"), at("2026-06-03 04:00"), at("2026-06-04 04:00")]);
    }

    #[test]
    fn weekly_and_monthly() {
        // 2026-12-25 是星期五。
        let friday = plan(Every::Week, 5, "04:00");
        assert_eq!(walk(&friday, "2026-12-20 00:00", "2027-01-09 00:00", &[]), [at("2026-12-25 04:00"), at("2027-01-01 04:00"), at("2027-01-08 04:00")]);
        let last_day = plan(Every::Month, 31, "04:00");
        assert_eq!(walk(&last_day, "2026-01-01 00:00", "2026-05-01 00:00", &[]), [at("2026-01-31 04:00"), at("2026-02-28 04:00"), at("2026-03-31 04:00"), at("2026-04-30 04:00")]);
        assert!(walk(&plan(Every::Off, 1, "04:00"), "2026-01-01 00:00", "2026-01-03 00:00", &[]).is_empty());
    }

    #[test]
    fn hours_and_strange_clocks() {
        let hours = plan(Every::Hours, 6, "");
        assert!(!due(&hours, 1_000, 1_000 + 6 * 3_600 - 1) && due(&hours, 1_000, 1_000 + 6 * 3_600));
        assert!(!due(&hours, 10_000, 5_000), "時鐘往回調");
        assert_eq!([clock("23:59"), clock("24:00"), clock("x"), clock("")], [(23, 59), (4, 0), (4, 0), (4, 0)]);
        let local = Local::at(1_798_000_000).unwrap();
        assert_eq!((local.year, local.month), (2026, 12));
        assert!(Local::at(u64::MAX).is_none());
    }
}
