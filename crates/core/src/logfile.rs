//! A small log file. It keeps one older file, so it can never grow without limit.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 512 * 1024;

struct LogFile {
    path: PathBuf,
    file: Mutex<File>,
}

fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn rotate_if_large(path: &Path, max: u64) {
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > max) {
        let _ = std::fs::rename(path, path.with_extension("old.log"));
    }
}

/// Starts logging to `path`, and records panics there too.
pub fn start(path: &Path) -> io::Result<()> {
    rotate_if_large(path, MAX_BYTES);
    let logger = LogFile { path: path.to_owned(), file: Mutex::new(open(path)?) };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        std::panic::set_hook(Box::new(|info| log::error!("panic: {info}")));
    }
    Ok(())
}

/// UTC time as `2027-01-01 21:45:00`.
pub fn timestamp(seconds: u64) -> String {
    let (days, rest) = ((seconds / 86_400) as i64, seconds % 86_400);
    // Days to a calendar date, counting years from March so the leap day comes last.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

impl log::Log for LogFile {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let line = format!("{} {:<5} {}\n", timestamp(now), record.level(), record.args());
        let Ok(mut file) = self.file.lock() else { return };
        if file.write_all(line.as_bytes()).is_err()
            && let Ok(fresh) = open(&self.path)
        {
            *file = fresh;
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_right() {
        assert_eq!(timestamp(0), "1970-01-01 00:00:00");
        assert_eq!(timestamp(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(timestamp(1_798_838_977), "2027-01-01 21:29:37");
    }

    #[test]
    fn large_logs_are_moved_aside() {
        let path = std::env::temp_dir().join(format!("cd-log-{}.log", std::process::id()));
        std::fs::write(&path, "0123456789").unwrap();
        rotate_if_large(&path, 100);
        assert!(path.exists());
        rotate_if_large(&path, 5);
        assert!(!path.exists());
        std::fs::remove_file(path.with_extension("old.log")).unwrap();
    }
}
