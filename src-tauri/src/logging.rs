//! Shared UTC timestamps and the always-on debug journal.
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

const MAX_RECORD_BYTES: usize = 8 * 1024;
const MAX_LOG_BYTES: u64 = 1024 * 1024;

fn prefix_at_boundary(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn format_record(prefix: &str, message: &str) -> String {
    let input = prefix_at_boundary(message, MAX_RECORD_BYTES);
    let mut record = String::new();
    const CUT: &str = "…\n";
    let mut lines = input.lines().peekable();
    loop {
        let line = lines.next().unwrap_or_default();
        let last = lines.peek().is_none();
        record.push_str(prefix);
        let remaining = MAX_RECORD_BYTES - record.len();
        if (last && input.len() == message.len() && line.len() < remaining)
            || (!last && line.len() + 1 + prefix.len() + CUT.len() <= remaining)
        {
            record.push_str(line);
            record.push('\n');
        } else {
            record.push_str(prefix_at_boundary(line, remaining - CUT.len()));
            record.push_str(CUT);
            break;
        }
        if last {
            break;
        }
    }
    record
}

fn format_utc(at: OffsetDateTime) -> Result<String, String> {
    at.to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .map_err(|_| "紀錄時間格式錯誤".to_string())
}

pub(crate) fn utc_timestamp() -> Result<String, String> {
    format_utc(OffsetDateTime::now_utc())
}

pub(crate) fn append_debug(dir: &Path, message: &str) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|_| "無法創建紀錄目錄")?;
    let at = utc_timestamp()?;
    let prefix = format!("[{at}] [pid={}] ", std::process::id());
    let record = format_record(&prefix, message);
    let persist = || -> std::io::Result<()> {
        // Lock a stable inode: rotating debug.log must also be safe across app instances.
        let writer = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("debug.log.lock"))?;
        writer.lock()?;
        let path = dir.join("debug.log");
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
        let mut file = options.open(&path)?;
        let size = file.metadata()?.len();
        if size.saturating_add(record.len() as u64) > MAX_LOG_BYTES {
            let previous = dir.join("debug.previous.log");
            if size > MAX_LOG_BYTES {
                // Migrate an older unbounded journal, preserving recent complete lines.
                file.seek(SeekFrom::End(-(MAX_LOG_BYTES as i64) - 1))?;
                let mut tail = Vec::new();
                Read::by_ref(&mut file)
                    .take(MAX_LOG_BYTES + 1)
                    .read_to_end(&mut tail)?;
                let first = tail
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(tail.len(), |n| n + 1);
                fs::write(previous, &tail[first..])?;
                file.set_len(0)?;
            } else {
                drop(file);
                fs::rename(&path, previous)?;
                file = options.open(&path)?;
            }
        }
        file.seek(SeekFrom::End(0))?;
        file.write_all(record.as_bytes())
    };
    persist().map_err(|_| "無法寫入調試紀錄".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn test_dir() -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hghub-debug-log-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn timestamps_are_utc_even_when_input_has_another_offset() {
        let instant = OffsetDateTime::from_unix_timestamp(0)
            .unwrap()
            .replace_nanosecond(123_456_789)
            .unwrap();
        for offset in [
            UtcOffset::UTC,
            UtcOffset::from_hms(8, 0, 0).unwrap(),
            UtcOffset::from_hms(-7, 0, 0).unwrap(),
        ] {
            assert_eq!(
                format_utc(instant.to_offset(offset)).unwrap(),
                "1970-01-01T00:00:00.123456789Z"
            );
        }
    }

    #[test]
    fn debug_errors_and_continuation_lines_have_utc_and_preserve_history() {
        let dir = test_dir();
        let path = dir.join("debug.log");
        fs::write(&path, "legacy entry without timestamp\n").unwrap();
        append_debug(&dir, "[api] api_feed → HTTP 503\r\n<html>\r\nerror\n").unwrap();
        append_debug(&dir, "[reject] failure\n    at handler").unwrap();
        append_debug(&dir, "").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines[0], "legacy entry without timestamp");
        assert_eq!(lines.len(), 7);
        for line in &lines[1..] {
            let (at, rest) = line.strip_prefix('[').unwrap().split_once("] ").unwrap();
            assert!(at.ends_with('Z'));
            assert!(at.contains('T'));
            assert!(rest.starts_with(&format!("[pid={}] ", std::process::id())));
            assert!(!line.contains('\r'));
        }
        assert!(lines[1].ends_with("[api] api_feed → HTTP 503"));
        assert!(lines[5].ends_with("    at handler"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn record_cap_includes_timestamps_and_preserves_utf8() {
        let prefix = "[timestamp] ";
        for message in [
            "界".repeat(MAX_RECORD_BYTES),
            "\n".repeat(MAX_RECORD_BYTES),
            "a\n".repeat(MAX_RECORD_BYTES),
        ] {
            let record = format_record(prefix, &message);
            assert!(record.len() <= MAX_RECORD_BYTES);
            assert!(record.ends_with("…\n"));
            assert!(record.lines().all(|line| line.starts_with(prefix)));
        }
    }

    #[test]
    fn rotate_at_limit_and_keep_recent_legacy_history() {
        let dir = test_dir();
        let active = dir.join("debug.log");
        let previous = dir.join("debug.previous.log");
        let normal = "a".repeat(MAX_LOG_BYTES as usize - 1) + "\n";
        fs::write(&previous, "older generation\n").unwrap();
        fs::write(&active, &normal).unwrap();
        append_debug(&dir, "new record").unwrap();
        assert_eq!(fs::read_to_string(&previous).unwrap(), normal);
        assert!(fs::read_to_string(&active)
            .unwrap()
            .ends_with("new record\n"));

        fs::write(&active, normal + "recent record\n").unwrap();
        append_debug(&dir, "newer record").unwrap();
        assert_eq!(fs::read_to_string(previous).unwrap(), "recent record\n");
        assert!(fs::read_to_string(active)
            .unwrap()
            .ends_with("newer record\n"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_multiline_records_remain_together() {
        let dir = test_dir();
        let writers: Vec<_> = (0..4)
            .map(|worker| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    for entry in 0..8 {
                        append_debug(
                            &dir,
                            &format!("start {worker}/{entry}\nend {worker}/{entry}"),
                        )
                        .unwrap();
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        let text = fs::read_to_string(dir.join("debug.log")).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 64);
        for pair in lines.chunks_exact(2) {
            assert_eq!(pair[1], pair[0].replace("start ", "end "));
            assert!(pair[0].contains("Z] [pid="));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
