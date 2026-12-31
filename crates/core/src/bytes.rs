//! Bounds-checked integer reads from untrusted on-disk structures.

pub fn array_at<const N: usize>(buffer: &[u8], at: usize) -> Option<[u8; N]> {
    buffer.get(at..at.checked_add(N)?)?.try_into().ok()
}

pub fn u16_le(buffer: &[u8], at: usize) -> Option<u16> {
    array_at(buffer, at).map(u16::from_le_bytes)
}

pub fn u32_le(buffer: &[u8], at: usize) -> Option<u32> {
    array_at(buffer, at).map(u32::from_le_bytes)
}

pub fn u64_le(buffer: &[u8], at: usize) -> Option<u64> {
    array_at(buffer, at).map(u64::from_le_bytes)
}

/// Saturates on 32-bit targets, where the following bounds check then fails.
pub fn index(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

pub fn utf16_le(buffer: &[u8]) -> String {
    let units: Vec<u16> =
        buffer.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    String::from_utf16_lossy(&units)
}

/// Milliseconds since 1970 for a FAT/exFAT date and time.
/// shortcut: read as UTC, so FAT32 dates are off by the time zone; convert when exact times matter.
pub fn dos_time_ms(date: u16, time: u16) -> Option<i64> {
    let (day, month, year) =
        (i64::from(date & 0x1F), i64::from(date >> 5 & 0x0F), i64::from(date >> 9) + 1980);
    if !(1..=31).contains(&day) || !(1..=12).contains(&month) {
        return None;
    }
    // Days from civil date, counting years from March so leap days come last.
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let shifted_month = (month + 9) % 12;
    let days = shifted_year * 365 + shifted_year / 4 - shifted_year / 100
        + shifted_year / 400
        + (shifted_month * 153 + 2) / 5
        + day
        - 1
        - 719_468;
    let seconds = i64::from(time >> 11) * 3600
        + i64::from(time >> 5 & 0x3F) * 60
        + i64::from(time & 0x1F) * 2;
    Some((days * 86_400 + seconds) * 1000)
}

/// `2024-05-12 14:30:05` for milliseconds since 1970.
pub fn date_text(milliseconds: i64) -> String {
    let seconds = milliseconds.div_euclid(1000);
    let (days, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Reverse of the count above: 400-year eras starting in March.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    let (hours, minutes) = (time / 3600, time / 60 % 60);
    format!("{year:04}-{month:02}-{day:02} {hours:02}:{minutes:02}:{:02}", time % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_reads_past_the_end_return_none() {
        assert_eq!(u32_le(&[1, 0, 0, 0], 0), Some(1));
        assert_eq!(u32_le(&[1, 0, 0, 0], 1), None);
        assert_eq!(u16_le(&[], usize::MAX), None);
    }

    #[test]
    fn date_text_converts_known_dates() {
        assert_eq!(date_text(0), "1970-01-01 00:00:00");
        assert_eq!(date_text(1_709_208_005_999), "2024-02-29 12:00:05");
        assert_eq!(date_text(1_735_689_599_000), "2024-12-31 23:59:59");
    }

    #[test]
    fn dos_time_converts_known_dates() {
        let encode = |year: u16, month: u16, day: u16| (year - 1980) << 9 | month << 5 | day;
        assert_eq!(dos_time_ms(encode(1980, 1, 1), 0), Some(315_532_800_000));
        assert_eq!(dos_time_ms(encode(2024, 2, 29), 12 << 11), Some(1_709_208_000_000));
        assert_eq!(dos_time_ms(0, 0), None);
    }
}
