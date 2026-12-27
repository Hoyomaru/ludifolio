//! 日付と時刻。ほかの所は、時刻の部品（jiff）をじかに使わず、ここを通す。
//!
//! - 画面やファイルに書く日時は、この PC の時計の「年月日と時分秒」（`DateTime`。時差は持たない）
//! - 起動した時刻や終わった時刻のように、くらべるだけのものは「時点」（`Timestamp`）

use std::time::SystemTime;

use jiff::ZonedDateTime;
use jiff::tz::TimeZone;

pub use jiff::civil::{Date, DateTime};
pub use jiff::{SignedDuration, Timestamp};

/// ファイルや画面とのやり取りに使う形
const TEXT: &str = "%Y-%m-%dT%H:%M:%S";

/// 退避先や一時フォルダの名前に付ける形（ミリ秒まで）
const STAMP: &str = "%Y%m%d-%H%M%S-%3f";

/// 今（この PC の時計）
pub fn now() -> DateTime {
    ZonedDateTime::now().datetime()
}

/// 今を `2026-12-27T10:00:00` の形で
pub fn now_text() -> String {
    text(now())
}

/// 今を `20261227-100000-123` の形で（名前に付ける）
pub fn stamp() -> String {
    now().strftime(STAMP).to_string()
}

/// 日時を `2026-12-27T10:00:00` の形で
pub fn text(d: DateTime) -> String {
    d.strftime(TEXT).to_string()
}

/// 時点を、この PC の時計の日時にする
pub fn civil(t: Timestamp) -> DateTime {
    t.to_zoned_datetime(TimeZone::system()).datetime()
}

/// ファイルの日時などを、この PC の時計の日時にする（1 万年より先など、表せないものは端の時点にする）
pub fn local(t: SystemTime) -> DateTime {
    let at = Timestamp::try_from(t).unwrap_or(if t < SystemTime::UNIX_EPOCH {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    });
    civil(at)
}

/// この PC の時計の日時を時点にする。時計を戻す日の 2 回ある時刻は早いほう。時計を進める日の、ない時刻は None
pub fn instant(d: DateTime) -> Option<Timestamp> {
    let at = TimeZone::system().to_ambiguous_timestamp(d);
    if matches!(at.offset(), jiff::tz::AmbiguousOffset::Gap { .. }) {
        return None;
    }
    at.earlier().ok()
}

/// 決まった形の日時を読む（読めなければ None）
pub fn parse(s: &str, format: &str) -> Option<DateTime> {
    DateTime::strptime(format, s).ok()
}

/// `2026-12-27` の形の日付を読む（読めなければ None）
pub fn parse_date(s: &str) -> Option<Date> {
    Date::strptime("%Y-%m-%d", s).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reads_and_writes_the_same_text() {
        let d = parse("2026-12-01T09:08:07", TEXT).unwrap();
        assert_eq!(text(d), "2026-12-01T09:08:07");
        assert_eq!(parse("2026-02-30T00:00:00", TEXT), None);
        assert_eq!(parse("", TEXT), None);
        assert_eq!(parse_date("2026-12-01").unwrap().to_string(), "2026-12-01");
        // 日時の文字は日付として読まない
        assert_eq!(parse_date("2026-12-01T09:08:07"), None);
    }

    #[test]
    fn stamp_is_fixed_width() {
        let s = stamp();
        assert_eq!(s.len(), 19, "{s}");
        assert!(parse(&s[..15], "%Y%m%d-%H%M%S").is_some(), "{s}");
    }

    #[test]
    fn local_time_goes_back_to_the_same_instant() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000);
        assert_eq!(instant(local(t)), Timestamp::try_from(t).ok());
    }

    #[test]
    fn far_future_does_not_panic() {
        if let Some(t) = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(400_000_000_000)) {
            assert_eq!(local(t).year(), 9999);
        }
    }
}
