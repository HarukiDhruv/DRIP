use crate::account::Day;
use chrono::{DateTime, Days, Local, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env,
    fs::{File, Metadata},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const MAX_RECORD_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize)]
struct Tokens {
    total_tokens: i64,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cached_input_tokens: Option<i64>,
}

fn delta(current: Option<i64>, previous: Option<i64>) -> Option<i64> {
    let (current, previous) = (current?, previous?);
    (current >= previous && previous >= 0).then(|| current - previous)
}

impl Tokens {
    fn zero() -> Self {
        Self {
            total_tokens: 0,
            input_tokens: Some(0),
            output_tokens: Some(0),
            cached_input_tokens: Some(0),
        }
    }

    fn increase(self, previous: Self) -> Option<Self> {
        let total = delta(Some(self.total_tokens), Some(previous.total_tokens))
            .filter(|total| *total > 0)?;
        Some(Self {
            total_tokens: total,
            input_tokens: delta(self.input_tokens, previous.input_tokens),
            output_tokens: delta(self.output_tokens, previous.output_tokens),
            cached_input_tokens: delta(self.cached_input_tokens, previous.cached_input_tokens),
        })
    }
}

#[derive(Deserialize)]
struct Rollout<'a> {
    timestamp: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    payload: Payload<'a>,
}

#[derive(Deserialize)]
struct Payload<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    info: Option<Info>,
}

#[derive(Deserialize)]
struct Info {
    total_token_usage: Option<Tokens>,
    last_token_usage: Option<Tokens>,
}

fn parse(line: &[u8]) -> Option<(i64, Info)> {
    // Avoid deserializing ordinary conversation and tool records.
    if !line
        .windows(b"\"token_count\"".len())
        .any(|part| part == b"\"token_count\"")
    {
        return None;
    }
    let event: Rollout = serde_json::from_slice(line).ok()?;
    if event.kind != "event_msg" || event.payload.kind != "token_count" {
        return None;
    }
    let timestamp = DateTime::parse_from_rfc3339(event.timestamp)
        .ok()?
        .timestamp();
    Some((timestamp, event.payload.info?))
}

#[derive(Default)]
pub struct History {
    pub total: Option<i64>,
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub cached: Option<i64>,
    pub days: Vec<Day>,
    pub last_sync: Option<i64>,
    pub status: &'static str,
}

pub fn codex_home() -> Option<PathBuf> {
    env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".codex")))
}

pub fn refresh(path: &Path) -> Result<History> {
    let mut database = Connection::open(path)?;
    schema(&database)?;
    scan(&mut database)
}

fn schema(database: &Connection) -> rusqlite::Result<()> {
    database.execute_batch("
        PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS imports (
            file TEXT PRIMARY KEY, offset INTEGER NOT NULL, observed_size INTEGER NOT NULL,
            modified INTEGER NOT NULL, total INTEGER, input INTEGER, output INTEGER, cached INTEGER
        );
        CREATE TABLE IF NOT EXISTS activity (
            file TEXT NOT NULL REFERENCES imports(file) ON DELETE CASCADE,
            offset INTEGER NOT NULL, at INTEGER NOT NULL, total INTEGER NOT NULL,
            input INTEGER, output INTEGER, cached INTEGER, PRIMARY KEY(file, offset)
        );
        CREATE INDEX IF NOT EXISTS activity_at ON activity(at);
        CREATE TABLE IF NOT EXISTS scan (id INTEGER PRIMARY KEY CHECK(id=1), last_sync INTEGER NOT NULL);
    ")
}

fn scan(database: &mut Connection) -> Result<History> {
    let mut files = BTreeMap::new();
    let mut found_directory = false;
    let mut incomplete = false;
    if let Some(home) = codex_home() {
        for directory in ["archived_sessions", "sessions"] {
            let root = home.join(directory);
            match root.try_exists() {
                Ok(true) => found_directory = true,
                Ok(false) => continue,
                Err(_) => {
                    incomplete = true;
                    continue;
                }
            }
            for entry in walkdir::WalkDir::new(root)
                .follow_links(false)
                .follow_root_links(false)
            {
                let Ok(entry) = entry else {
                    incomplete = true;
                    continue;
                };
                if !entry.file_type().is_file() {
                    continue;
                }
                let Some(name) = entry.file_name().to_str() else {
                    continue;
                };
                if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    incomplete = true;
                    continue;
                };
                // The rollout name stays the same when Codex moves it into the archive.
                let replace = files
                    .get(name)
                    .is_none_or(|(_, other): &(PathBuf, Metadata)| {
                        (metadata.len(), modified(&metadata)) >= (other.len(), modified(other))
                    });
                if replace {
                    files.insert(name.to_owned(), (entry.into_path(), metadata));
                }
            }
        }
    }
    for (key, (file, metadata)) in files {
        let transaction = database.transaction()?;
        if import(&transaction, &key, &file, &metadata).is_err() {
            incomplete = true;
            continue;
        }
        transaction.commit()?;
    }
    if found_directory && !incomplete {
        database.execute(
            "INSERT OR REPLACE INTO scan VALUES(1, ?1)",
            [Utc::now().timestamp()],
        )?;
    }
    let mut history = summarize(database)?;
    history.status = match (found_directory, incomplete, history.total) {
        (_, true, _) => "Local history partial · Some logs could not be read.",
        (false, _, Some(_)) => "Local logs unavailable · Showing saved history.",
        (false, _, None) => "Local Codex logs unavailable",
        (_, _, Some(_)) => "Local Codex log counts",
        _ => "No local token counts found",
    };
    Ok(history)
}

fn modified(metadata: &Metadata) -> u128 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos())
}

fn import(transaction: &Transaction, key: &str, file: &Path, metadata: &Metadata) -> Result<()> {
    let size = i64::try_from(metadata.len())?;
    let mtime = i64::try_from(modified(metadata)).unwrap_or(0);
    let existing = transaction.query_row(
        "SELECT offset, observed_size, modified, total, input, output, cached FROM imports WHERE file=?1",
        [key], |row| {
            let previous = row.get::<_, Option<i64>>(3)?.map(|total| -> rusqlite::Result<Tokens> {
                Ok(Tokens { total_tokens: total, input_tokens: row.get(4)?, output_tokens: row.get(5)?, cached_input_tokens: row.get(6)? })
            }).transpose()?;
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, previous))
        },
    ).optional()?;
    let (mut offset, mut baseline) = match existing {
        Some((_, previous_size, previous_mtime, _))
            if size == previous_size && mtime == previous_mtime =>
        {
            return Ok(())
        }
        Some((offset, previous_size, _, baseline))
            if offset >= 0 && offset <= previous_size && size > previous_size =>
        {
            (offset, baseline)
        }
        _ => {
            transaction.execute("DELETE FROM imports WHERE file=?1", [key])?;
            transaction.execute(
                "INSERT INTO imports(file,offset,observed_size,modified) VALUES(?1,0,0,0)",
                [key],
            )?;
            (0, None)
        }
    };
    let mut reader = BufReader::new(File::open(file)?);
    reader.seek(SeekFrom::Start(u64::try_from(offset)?))?;
    let mut line = Vec::new();
    let mut insert = transaction.prepare_cached(
        "INSERT INTO activity(file,offset,at,total,input,output,cached) VALUES(?1,?2,?3,?4,?5,?6,?7)"
    )?;
    let mut reader = reader.take(u64::try_from(size - offset)?);
    while reader.limit() > 0 {
        line.clear();
        let bytes = (&mut reader)
            .take(MAX_RECORD_BYTES)
            .read_until(b'\n', &mut line)? as u64;
        if line.last() != Some(&b'\n') {
            if bytes < MAX_RECORD_BYTES {
                break;
            }
            // Large tool or image records are outside the accounting schema.
            let skipped = reader.skip_until(b'\n')? as u64;
            if reader.limit() == 0 {
                // The trailing line may be incomplete. Retry it when the file grows.
                break;
            }
            offset += i64::try_from(bytes + skipped)?;
            continue;
        }
        offset += i64::try_from(bytes)?;
        let Some((at, info)) = parse(&line) else {
            continue;
        };
        if let Some(tokens) = advance(&mut baseline, info) {
            insert.execute(params![
                key,
                offset,
                at,
                tokens.total_tokens,
                tokens.input_tokens,
                tokens.output_tokens,
                tokens.cached_input_tokens
            ])?;
        }
    }
    transaction.execute(
        "UPDATE imports SET offset=?2,observed_size=?3,modified=?4,total=?5,input=?6,output=?7,cached=?8 WHERE file=?1",
        params![key, offset, size, mtime, baseline.map(|value| value.total_tokens),
            baseline.and_then(|value| value.input_tokens), baseline.and_then(|value| value.output_tokens),
            baseline.and_then(|value| value.cached_input_tokens)],
    )?;
    Ok(())
}

fn advance(previous: &mut Option<Tokens>, info: Info) -> Option<Tokens> {
    let current = info
        .total_token_usage
        .filter(|tokens| tokens.total_tokens >= 0)?;
    let result = match *previous {
        Some(old) if current.total_tokens <= old.total_tokens => return None,
        Some(old) => current.increase(old),
        // A resumed or forked rollout can start with inherited cumulative counts.
        None => info
            .last_token_usage
            .filter(|last| (1..=current.total_tokens).contains(&last.total_tokens))
            .and_then(|last| last.increase(Tokens::zero())),
    };
    *previous = Some(current);
    result
}

fn summarize(database: &Connection) -> Result<History> {
    let mut history = database.query_row(
        "
        SELECT SUM(total), CASE WHEN COUNT(input)=COUNT(*) THEN SUM(input) END,
          CASE WHEN COUNT(output)=COUNT(*) THEN SUM(output) END,
          CASE WHEN COUNT(cached)=COUNT(*) THEN SUM(cached) END,
          (SELECT last_sync FROM scan WHERE id=1) FROM activity
    ",
        [],
        |row| {
            Ok(History {
                total: row.get(0)?,
                input: row.get(1)?,
                output: row.get(2)?,
                cached: row.get(3)?,
                last_sync: row.get(4)?,
                ..History::default()
            })
        },
    )?;
    let today = Local::now().date_naive();
    let first = today - Days::new(6);
    let mut query = database.prepare(
        "SELECT date(at, 'unixepoch', 'localtime'), SUM(total) FROM activity
         WHERE at >= CAST(strftime('%s', date(?1, '-1 day')) AS INTEGER)
         GROUP BY 1",
    )?;
    let buckets = query
        .query_map([first.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    let earliest = database.query_row(
        "SELECT date(MIN(at),'unixepoch','localtime') FROM activity",
        [],
        |row| row.get::<_, Option<String>>(0),
    )?;
    history.days = (0..7)
        .map(|index| {
            let date = (first + Days::new(index)).to_string();
            let tokens = buckets.get(&date).copied().or_else(|| {
                earliest
                    .as_ref()
                    .filter(|earliest| **earliest <= date)
                    .map(|_| 0)
            });
            Day { date, tokens }
        })
        .collect();
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(total: i64, last: i64) -> String {
        format!(
            r#"{{"timestamp":"2026-12-20T12:00:00Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"total_tokens":{total},"input_tokens":{total}}},"last_token_usage":{{"total_tokens":{last},"input_tokens":{last}}}}}}}}}"#
        )
    }

    #[test]
    fn cumulative_deltas_skip_duplicate_updates_and_inherited_usage() {
        let mut baseline = None;
        let mut next = |total, last| {
            advance(
                &mut baseline,
                parse(event(total, last).as_bytes()).unwrap().1,
            )
        };
        assert_eq!(next(120, 20).unwrap().total_tokens, 20);
        assert!(next(120, 20).is_none());
        let delta = next(150, 1).unwrap();
        assert_eq!(delta.input_tokens, Some(30));
        assert_eq!(delta.cached_input_tokens, None);
        assert!(next(140, 20).is_none());
        assert_eq!(next(160, 30).unwrap().total_tokens, 10);
    }

    #[test]
    fn parser_ignores_non_usage_partial_and_invalid_records() {
        assert!(parse(br#"{"type":"response_item","payload":{"type":"token_count"}}"#).is_none());
        let valid = event(5, 5);
        assert!(parse(&valid.as_bytes()[..valid.len() - 1]).is_none());
        assert!(parse(
            valid
                .replace("2026-12-20T12:00:00Z", "yesterday")
                .as_bytes()
        )
        .is_none());
    }

    #[test]
    fn import_resumes_an_unterminated_line_without_double_counting() {
        use std::io::Write;

        let stamp = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("drip-test-{}-{stamp}.jsonl", std::process::id()));
        let first = event(30, 30);
        let second = event(70, 40);
        std::fs::write(&path, format!("{first}\n{second}")).unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        schema(&db).unwrap();
        let refresh = |db: &mut Connection| {
            let transaction = db.transaction().unwrap();
            import(
                &transaction,
                "rollout-fixture.jsonl",
                &path,
                &path.metadata().unwrap(),
            )
            .unwrap();
            transaction.commit().unwrap();
            summarize(db).unwrap().total
        };
        assert_eq!(refresh(&mut db), Some(30));
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file).unwrap();
        drop(file);
        assert_eq!(refresh(&mut db), Some(70));
        assert_eq!(refresh(&mut db), Some(70));
        std::fs::remove_file(path).unwrap();
    }
}
