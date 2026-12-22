# DRIP

DRIP is a Windows desktop widget for the shared ChatGPT and Codex allowance and for local Codex token history. The pill and statistics panel use the supplied Stitch export’s Segoe UI typography, 116 × 228 and 336 px layouts, palette, rounded corners, progress bars, chart, and SVG wave paths. The original HTML and screenshots are in [reference](reference/stitch_minimalist_ai_usage_widget).

## DRIP 0.2.0 in action

| 5-hour allowance | Weekly allowance | Expanded panel |
| :---: | :---: | :---: |
| <img src="docs/screenshots/drip-5-hour.png" width="116" alt="Collapsed DRIP widget with a teal liquid wave and a 74% 5-hour allowance reading"> | <img src="docs/screenshots/drip-weekly.png" width="116" alt="Collapsed DRIP widget with a violet liquid wave and an 86% weekly allowance reading"> | <img src="docs/screenshots/drip-panel.png" width="280" alt="Expanded DRIP panel showing both allowance periods, reset times, token statistics, the seven-day chart, and the widget size control"> |

Screenshots show DRIP’s built-in preview with sample usage data.

## Install and use

Run the x64 setup executable from the [latest GitHub release](https://github.com/HarukiDhruv/DRIP/releases/latest) on Windows 10 or 11. Setup installs for the current user. DRIP uses Microsoft Edge WebView2 and setup downloads Microsoft’s WebView2 bootstrapper if that runtime is missing. The release is unsigned. DRIP runs independently of Node.js, Rust, Python, Docker, and VS Code.

- Click the pill to expand. Use the chevron or Escape to collapse.
- Drag the pill or its expanded header to move it between monitors. DRIP saves the position and sits behind application windows when it loses focus. Minimize covering windows, or use the DRIP tray icon to bring it forward temporarily.
- Choose **Widget size** in the panel or tray to scale DRIP from 70% to 150%. DRIP remembers your selection.
- Use **5h** or **Week** on the pill, or select its row in the panel. Teal identifies the 5-hour allowance and violet identifies the weekly allowance. The percentage uses amber or red text at low levels. A period without a reported window shows a dash.
- Left-click the DRIP tray icon to show or hide it. Right-click for refresh, expanded view, widget size, startup, preview, and quit.
- DRIP refreshes on launch and approximately once a minute. Use **Refresh** in the panel or **Refresh now** in the tray for an immediate check.
- Turn on **Preview sample data** in the tray to see the isolated design preview. Click **Preview** in its header to cycle through sample levels, including depletion and refill. The preview never supplies values to live mode or to the database.

## Connect account usage

For live account data, install the official standalone [Codex CLI for Windows](https://learn.chatgpt.com/docs/enterprise/windows-deployment), then run `codex login` and sign in with ChatGPT. The standalone CLI also runs without Node.js or VS Code. If Codex is already signed in, DRIP can use that session through Codex App Server. DRIP checks the standard standalone install location, executable entries on the user’s PATH, and common global installs. To choose a specific binary, set the Windows user environment variable `DRIP_CODEX_EXE` to its absolute `codex.exe` path and restart DRIP. Local history and preview work without the CLI installed.

DRIP calls the documented `account/read`, `account/rateLimits/read`, and `account/usage/read` methods over standard input and output. It reads limits and activity for the ChatGPT account selected by Codex. If a method is unavailable in an older CLI, upgrade the CLI and refresh. [OpenAI Codex App Server](https://learn.chatgpt.com/docs/app-server#accounts)

## Data sources and coverage

| Statistic | Source and coverage |
| --- | --- |
| Shared allowance and resets | The server’s reported windows. The pill shows your selected 5-hour or weekly allowance in the shared `codex` bucket and defaults to the only period reported on plans with one window. The statistics panel shows both periods and any other reported windows. The reset follows the selected period. When a reset passes, DRIP waits for an updated allowance before refilling. |
| Credits and banked resets | Displayed when the rate-limit response includes a credit balance or reset-credit count. |
| Account tokens and daily activity | The signed-in account’s lifetime token-activity total and daily buckets, when the service returns them. Click the chart heading to switch between account and local history when both are available. The account chart ends on the latest date supplied by the server. Missing days stay unavailable. |
| Tracked, input, output, and cached tokens | Counters in available `rollout-*.jsonl` files under `%USERPROFILE%\.codex\sessions` and `archived_sessions`, or under an absolute `CODEX_HOME` override. They cover the sessions captured in those files. Cached input is already included in input tokens. |
| Today and last seven days | Local activity uses Windows local dates. A day with no recorded events after the first recorded activity shows zero recorded tokens. Days before the observed history are unavailable. If fewer than seven daily values are available, the total is shown as a lower bound. |
| Subscription renewal and limits outside the interface | Renewal is **Unavailable** because the supported account interface does not report it. Individual model, feature, or workspace limits visible only in ChatGPT or Codex settings are unavailable in DRIP. The widget does not create separate ChatGPT and Codex limit rows from one shared quota. |

Server-reported allowances and reset times are the authoritative values at the last account refresh. Local token fields are counted from Codex’s reported counters. The importer uses increases in cumulative counts to avoid counting repeated rate-limit events and uses the reported latest increment when a rollout starts with an inherited total. Missing or truncated logs, absent counters, inherited history, and events covering several requests can make the local totals incomplete and daily attribution approximate. DRIP does not estimate missing token counts or extrapolate them into a plan percentage, reset date, or renewal date.

A Codex timeout, connection failure, or partial response can interrupt a refresh. DRIP keeps the last good allowance in memory and labels it **Last synced** until a new reading arrives. A cold start without a reading shows a dash. Signing out or switching accounts clears the previous reading.

OpenAI API platform usage and billing are separate from ChatGPT subscription usage. DRIP does not query the API platform usage endpoint, and local Codex logs can include API-key-backed sessions if both types are stored in the same Codex home. [Shared usage limits](https://help.openai.com/en/articles/20001625-understanding-chatgpt-and-codex-shared-usage-limits) · [ChatGPT and API billing](https://help.openai.com/en/articles/8156167-invoice-dates-for-chatgpt-and-api-billing)

## Architecture and local storage

- `src/` contains the React panel, SVG liquid, Stitch styles, and isolated preview data. The wave is CSS-animated and pauses when the panel is expanded or the page is hidden. Reduced-motion preferences are respected.
- `src-tauri/src/account.rs` handles read-only Codex App Server requests, timeouts, and the account response parser. The CLI owns authentication. DRIP does not open browser credential stores or the Codex auth file, send conversation content, or persist account replies.
- `src-tauri/src/history.rs` incrementally imports token-count events into bundled SQLite using transactionally recorded file offsets. The database stores file identifiers, timestamps, and counters, with no prompts, replies, emails, or credentials.
- `src-tauri/src/desktop.rs` owns the frameless window, monitor positioning, tray, startup preference, and clean exit. A debounced writer saves window position outside the UI thread. The WebView stores the size and period preferences.

The two databases live under `%LOCALAPPDATA%\app.dripwidget.desktop` with Windows user-profile permissions. SQLite uses ordinary local files without application-level encryption. Close DRIP before deleting `usage.sqlite3` to clear locally tracked history. The next scan imports the current logs again.

## Build and test

For development on Windows, install Node.js 22.12 or later, Rust stable with the MSVC toolchain, Microsoft C++ Build Tools with a Windows SDK, and WebView2. Run these from a terminal configured for the Microsoft x64 tools.

```powershell
npm ci
npm run tauri dev
npm run build
npm test
npm run tauri build -- --bundles nsis
```

The NSIS setup executable is generated in `src-tauri/target/release/bundle/nsis/`. For a browser-only design check, run `npm run dev` and open `http://127.0.0.1:1420/?preview=1`. Rust tests cover limit normalization, missing days, rollout parsing, and duplicate or inherited counters.
