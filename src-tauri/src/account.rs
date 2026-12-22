use chrono::{NaiveDate, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub key: String,
    pub name: String,
    pub remaining: f64,
    pub resets_at: Option<i64>,
    pub shared: bool,
    pub duration_minutes: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Day {
    pub date: String,
    pub tokens: Option<i64>,
}

#[derive(Clone, Default)]
pub struct Account {
    pub limits: Vec<Limit>,
    pub credits: Option<String>,
    pub reset_credits: Option<u64>,
    pub total: Option<i64>,
    pub days: Option<Vec<Day>>,
    pub synced_at: Option<i64>,
    pub limits_read: bool,
    pub activity_read: bool,
}

pub enum Outcome {
    Read {
        identity: Value,
        account: Box<Account>,
        status: &'static str,
    },
    Disconnected(&'static str),
    Failed(&'static str),
}

fn codex_executable() -> Option<PathBuf> {
    if let Some(path) = env::var_os("DRIP_CODEX_EXE") {
        let path = PathBuf::from(path);
        if executable(&path) {
            return Some(path);
        }
    }
    let candidates = env::var_os("PATH").into_iter().flat_map(|path| {
        env::split_paths(&path)
            .map(|directory| directory.join("codex.exe"))
            .collect::<Vec<_>>()
    });
    let installed = env::var_os("LOCALAPPDATA").into_iter().flat_map(|local| {
        let root = PathBuf::from(local);
        [
            root.join("Programs/OpenAI/Codex/bin/codex.exe"),
            root.join("Microsoft/WinGet/Links/codex.exe"),
        ]
    });
    let npm_root = env::var_os("APPDATA")
        .map(|appdata| PathBuf::from(appdata).join("npm/node_modules/@openai/codex"));
    let npm = npm_root.into_iter().flat_map(|root| {
        let (package, target) = if cfg!(target_arch = "aarch64") {
            ("codex-win32-arm64", "aarch64-pc-windows-msvc")
        } else {
            ("codex-win32-x64", "x86_64-pc-windows-msvc")
        };
        let vendor = PathBuf::from("vendor").join(target);
        let platform = root.join("node_modules/@openai").join(package);
        [
            platform.join(&vendor).join("bin/codex.exe"),
            platform.join(&vendor).join("codex/codex.exe"),
            root.join(&vendor).join("bin/codex.exe"),
            root.join(&vendor).join("codex/codex.exe"),
        ]
    });
    let extension_bin = env::var_os("USERPROFILE").and_then(|profile| {
        let extensions = PathBuf::from(profile).join(".vscode/extensions");
        let architecture = if cfg!(target_arch = "aarch64") {
            "windows-aarch64"
        } else {
            "windows-x86_64"
        };
        std::fs::read_dir(extensions)
            .ok()?
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("openai.chatgpt-")
            })
            .filter_map(|entry| {
                let path = entry
                    .path()
                    .join("bin")
                    .join(architecture)
                    .join("codex.exe");
                Some((path.metadata().ok()?.modified().ok()?, path))
            })
            .max_by_key(|(modified, _)| *modified)
            .map(|(_, path)| path)
    });
    installed
        .chain(candidates)
        .chain(npm)
        .chain(extension_bin)
        .find(|path| executable(path))
}

fn executable(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        && path.is_file()
}

struct Server {
    child: Child,
    replies: Receiver<Value>,
}

impl Server {
    fn open(executable: &Path, private_dir: &Path) -> Option<Self> {
        let mut command = Command::new(executable);
        command
            .args(["app-server", "--stdio"])
            .current_dir(private_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().ok()?;
        let stdout = child.stdout.take()?;
        let (send, replies) = mpsc::sync_channel(8);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(message) = serde_json::from_str::<Value>(&line) {
                    if message.get("id").and_then(Value::as_u64).is_some()
                        && send.send(message).is_err()
                    {
                        break;
                    }
                }
            }
        });
        Some(Self { child, replies })
    }

    fn send(&mut self, frame: Value) -> Option<()> {
        let input = self.child.stdin.as_mut()?;
        writeln!(input, "{frame}").ok()?;
        input.flush().ok()
    }

    fn response(&self, id: u64, deadline: Instant) -> Option<Value> {
        loop {
            let frame = self
                .replies
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()?;
            if frame["id"].as_u64() == Some(id) {
                return frame.get("result").cloned();
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn refresh(private_dir: &Path) -> Outcome {
    let Some(executable) = codex_executable() else {
        return Outcome::Failed("Codex CLI not found. Install Codex to sync usage.");
    };
    let Some(mut server) = Server::open(&executable, private_dir) else {
        return Outcome::Failed("Could not start Codex CLI. Try Refresh.");
    };
    let ready_by = Instant::now() + Duration::from_secs(10);
    if server
        .send(json!({"id":1,"method":"initialize","params":{"clientInfo":{
            "name":"drip","title":"DRIP","version":env!("CARGO_PKG_VERSION")
        }}}))
        .is_none()
        || server.response(1, ready_by).is_none()
        || server.send(json!({"method":"initialized"})).is_none()
        || server
            .send(json!({"id":2,"method":"account/read","params":{"refreshToken":false}}))
            .is_none()
    {
        return Outcome::Failed("Codex took too long to start. Try Refresh.");
    }
    let Some(identity) = server.response(2, ready_by) else {
        return Outcome::Failed("Could not check your Codex sign-in. Try Refresh.");
    };
    if identity["account"]["type"].as_str() != Some("chatgpt") {
        return Outcome::Disconnected("Sign in to Codex with ChatGPT to sync usage.");
    }

    let _ = server.send(json!({"id":3,"method":"account/rateLimits/read"}));
    let _ = server.send(json!({"id":4,"method":"account/usage/read"}));
    let deadline = Instant::now() + Duration::from_secs(12);
    // Responses can arrive in either order. Never discard the earlier reply.
    let mut limits = None;
    let mut usage = None;
    let mut received = BTreeSet::new();
    while received.len() < 2 {
        let Ok(frame) = server
            .replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        else {
            break;
        };
        match frame["id"].as_u64() {
            Some(3) => {
                received.insert(3);
                limits = frame.get("result").cloned();
            }
            Some(4) => {
                received.insert(4);
                usage = frame.get("result").cloned();
            }
            _ => {}
        }
    }
    let mut account = parse_limits(limits.as_ref().unwrap_or(&Value::Null));
    account.limits_read =
        !account.limits.is_empty() || account.credits.is_some() || account.reset_credits.is_some();
    account.activity_read = usage.is_some();
    let status = match (account.limits_read, account.activity_read) {
        (true, true) => "Codex account synchronized",
        (true, false) => "Allowance synced. Account activity did not refresh.",
        _ => "Codex did not return an allowance. Try Refresh.",
    };
    if let Some(usage_result) = usage {
        account.total = count(&usage_result["summary"]["lifetimeTokens"]);
        account.days = parse_days(&usage_result["dailyUsageBuckets"]);
    }
    account.synced_at = account.limits_read.then(|| Utc::now().timestamp());
    Outcome::Read {
        identity: identity["account"].clone(),
        account: Box::new(account),
        status,
    }
}

fn count(value: &Value) -> Option<i64> {
    value.as_i64().filter(|value| *value >= 0)
}

fn parse_days(value: &Value) -> Option<Vec<Day>> {
    let mut buckets = BTreeMap::new();
    for bucket in value.as_array()? {
        let parsed = bucket["startDate"]
            .as_str()
            .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok());
        if let (Some(date), Some(tokens)) = (parsed, count(&bucket["tokens"])) {
            buckets.insert(date, tokens);
        }
    }
    let latest = *buckets.last_key_value()?.0;
    Some(
        (0..7)
            .rev()
            .filter_map(|offset| {
                let date = latest.checked_sub_days(chrono::Days::new(offset))?;
                Some(Day {
                    date: date.to_string(),
                    tokens: buckets.get(&date).copied(),
                })
            })
            .collect(),
    )
}

fn parse_limits(result: &Value) -> Account {
    let mut buckets = BTreeMap::new();
    let fallback = &result["rateLimits"];
    if fallback.is_object() {
        buckets.insert(fallback["limitId"].as_str().unwrap_or("codex"), fallback);
    }
    if let Some(all) = result["rateLimitsByLimitId"].as_object() {
        for (key, value) in all.iter().filter(|(_, value)| value.is_object()) {
            buckets.insert(value["limitId"].as_str().unwrap_or(key), value);
        }
    }
    let mut state = Account::default();
    let mut credits = BTreeSet::new();
    for (id, bucket) in buckets {
        let shared = id == "codex";
        let name = bucket["limitName"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(id);
        if let Some(balance) = credit_balance(&bucket["credits"]) {
            credits.insert(if shared {
                balance
            } else {
                format!("{} {balance}", clean_label(name))
            });
        }
        for (slot, fallback) in [
            ("primary", "Primary window"),
            ("secondary", "Secondary window"),
        ] {
            let window = &bucket[slot];
            let Some(used) = window["usedPercent"]
                .as_f64()
                .filter(|used| used.is_finite() && *used >= 0.0)
            else {
                continue;
            };
            let duration = match window["windowDurationMins"].as_u64() {
                Some(300) => "5-hour allowance".to_owned(),
                Some(10080) => "Weekly allowance".to_owned(),
                Some(mins) if mins > 0 && mins % 1440 == 0 => {
                    format!("{}-day allowance", mins / 1440)
                }
                Some(mins) if mins > 0 && mins % 60 == 0 => format!("{}-hour allowance", mins / 60),
                Some(mins) if mins > 0 => format!("{mins}-min allowance"),
                _ => fallback.to_owned(),
            };
            state.limits.push(Limit {
                key: format!("{id}/{slot}"),
                name: if shared {
                    duration
                } else {
                    format!("{} · {duration}", clean_label(name))
                },
                remaining: (100.0 - used).clamp(0.0, 100.0),
                resets_at: window["resetsAt"].as_i64().filter(|reset| *reset > 0),
                shared,
                duration_minutes: window["windowDurationMins"].as_u64(),
            });
        }
    }
    if !credits.is_empty() {
        state.credits = Some(credits.into_iter().collect::<Vec<_>>().join(" · "));
    }
    state.reset_credits = result["rateLimitResetCredits"]["availableCount"].as_u64();
    state
}

fn clean_label(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_control())
        .take(48)
        .collect()
}

fn credit_balance(credits: &Value) -> Option<String> {
    if credits["unlimited"].as_bool() == Some(true) {
        return Some("Unlimited".to_owned());
    }
    let balance = credits["balance"]
        .as_str()
        .and_then(|value| value.parse::<f64>().ok())
        .or_else(|| credits["balance"].as_f64())
        .filter(|balance| balance.is_finite() && *balance >= 0.0);
    if let Some(balance) = balance {
        return Some(balance.to_string());
    }
    match credits["hasCredits"].as_bool() {
        Some(true) => Some("Available".to_owned()),
        Some(false) => Some("None available".to_owned()),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_bucket_precedes_legacy_and_keeps_missing_fields() {
        let result = parse_limits(&json!({
            "rateLimits":{"primary":{"usedPercent":1}},
            "rateLimitsByLimitId":{
                "codex":{"primary":{"usedPercent":26,"windowDurationMins":300,"resetsAt":1900000000},
                         "secondary":{"usedPercent":103,"windowDurationMins":10080},
                         "credits":{"balance":"2.50","hasCredits":true}},
                "feature":{"limitName":"Feature","primary":{"usedPercent":10}}
            },
            "rateLimitResetCredits":{"availableCount":2}
        }));
        assert_eq!(result.limits.len(), 3);
        assert_eq!(result.limits[0].remaining, 74.0);
        assert_eq!(result.limits[1].remaining, 0.0);
        assert!(result.limits[1].resets_at.is_none());
        assert!(!result.limits[2].shared);
        assert_eq!(result.credits.as_deref(), Some("2.5"));
        assert_eq!(result.reset_credits, Some(2));
    }

    #[test]
    fn account_buckets_do_not_invent_missing_days() {
        let result = parse_days(&json!([
            {"startDate":"2026-12-19","tokens":0},{"startDate":"2026-12-21","tokens":100},
            {"startDate":"2026-12-22","tokens":-1},{"startDate":"invalid","tokens":500}
        ]))
        .unwrap();
        assert_eq!(result[4].tokens, Some(0));
        assert_eq!(result[5].tokens, None);
        assert_eq!(result[6].tokens, Some(100));
    }
}
