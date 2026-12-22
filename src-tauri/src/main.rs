#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod desktop;
mod history;

use account::{Account, Day, Limit, Outcome};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{Manager, State};

struct Usage {
    private_dir: PathBuf,
    refresh: Arc<Mutex<RefreshState>>,
}

#[derive(Default)]
struct RefreshState {
    identity: Option<serde_json::Value>,
    last: Account,
}

impl RefreshState {
    fn update(&mut self, outcome: Outcome) -> (&Account, &'static str, bool) {
        let (status, current) = match outcome {
            Outcome::Read {
                identity,
                account,
                status,
            } => {
                if self.identity.as_ref() != Some(&identity) {
                    self.last = Account::default();
                    self.identity = Some(identity);
                }
                if account.limits_read {
                    self.last.limits = account.limits;
                    self.last.credits = account.credits;
                    self.last.reset_credits = account.reset_credits;
                    self.last.synced_at = account.synced_at;
                }
                if account.activity_read {
                    self.last.total = account.total;
                    self.last.days = account.days;
                }
                (status, account.limits_read)
            }
            Outcome::Disconnected(status) => {
                *self = Self::default();
                (status, false)
            }
            Outcome::Failed(status) => (status, false),
        };
        (&self.last, status, !current && !self.last.limits.is_empty())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    limits: Vec<Limit>,
    credits: Option<String>,
    reset_credits: Option<u64>,
    renewal_date: Option<String>,
    last_account_sync: Option<i64>,
    last_local_sync: Option<i64>,
    local_total: Option<i64>,
    input: Option<i64>,
    output: Option<i64>,
    cached: Option<i64>,
    days: Vec<Day>,
    account_total: Option<i64>,
    account_days: Option<Vec<Day>>,
    account_status: &'static str,
    account_stale: bool,
    local_status: &'static str,
}

#[tauri::command]
async fn refresh_usage(usage: State<'_, Usage>) -> Result<Snapshot, &'static str> {
    let lock = Arc::clone(&usage.refresh);
    let private_dir = usage.private_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut refresh = lock.lock().map_err(|_| "Refresh unavailable")?;
        let (account, local) = std::thread::scope(|scope| {
            let account_request = scope.spawn(|| account::refresh(&private_dir));
            let local = history::refresh(&private_dir.join("usage.sqlite3")).unwrap_or_else(|_| {
                history::History {
                    status: "Local history unavailable · Could not open the usage database.",
                    ..Default::default()
                }
            });
            (account_request.join(), local)
        });
        let (account, account_status, account_stale) = refresh
            .update(account.unwrap_or(Outcome::Failed("Could not refresh Codex. Try Refresh.")));
        let account = account.clone();
        Ok(Snapshot {
            limits: account.limits,
            credits: account.credits,
            reset_credits: account.reset_credits,
            renewal_date: None,
            last_account_sync: account.synced_at,
            last_local_sync: local.last_sync,
            local_total: local.total,
            input: local.input,
            output: local.output,
            cached: local.cached,
            days: local.days,
            account_total: account.total,
            account_days: account.days,
            account_status,
            account_stale,
            local_status: local.status,
        })
    })
    .await
    .map_err(|_| "Refresh unavailable")?
}

fn main() {
    let application = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            desktop::show(app)
        }))
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            refresh_usage,
            desktop::resize_widget,
            desktop::show_ready_widget
        ])
        .setup(|app| {
            let private_dir = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&private_dir)?;
            app.manage(Usage {
                private_dir: private_dir.clone(),
                refresh: Default::default(),
            });
            desktop::setup(app, &private_dir)?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Could not start DRIP");
    application.run(|app, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            desktop::shutdown(app);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn response(account: &str, remaining: Option<f64>) -> Outcome {
        let limits = remaining
            .into_iter()
            .map(|remaining| Limit {
                key: "codex/primary".to_owned(),
                name: "5-hour allowance".to_owned(),
                remaining,
                resets_at: Some(1800000000),
                shared: true,
                duration_minutes: Some(300),
            })
            .collect();
        Outcome::Read {
            identity: json!({"type":"chatgpt","email":account}),
            account: Box::new(Account {
                limits,
                limits_read: remaining.is_some(),
                synced_at: remaining.map(|_| 1799998000),
                ..Default::default()
            }),
            status: "Test",
        }
    }

    #[test]
    fn transient_errors_keep_the_previous_reading_and_its_sync_time() {
        let mut cache = RefreshState::default();
        assert!(!cache.update(response("first", Some(72.0))).2);
        let (cached, _, stale) = cache.update(Outcome::Failed("Network"));
        assert!(stale);
        assert_eq!(cached.limits[0].remaining, 72.0);
        assert_eq!(cached.synced_at, Some(1799998000));
        assert!(cache.update(response("first", None)).2);
        assert!(!cache.update(response("first", Some(100.0))).2);
    }

    #[test]
    fn account_changes_and_signout_remove_the_previous_reading() {
        let mut cache = RefreshState::default();
        cache.update(response("first", Some(72.0)));
        let (current, _, stale) = cache.update(response("second", None));
        assert!(!stale);
        assert!(current.limits.is_empty());
        cache.update(response("second", Some(44.0)));
        let (current, _, stale) = cache.update(Outcome::Disconnected("Signed out"));
        assert!(!stale);
        assert!(current.limits.is_empty());
    }
}
