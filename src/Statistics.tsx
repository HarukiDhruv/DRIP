import { useState, type CSSProperties, type PointerEventHandler } from "react";
import { amount, countdown, dateLabel, levelColor, periodFor, periods, reading, sizes, unavailable, type Day, type Limit, type Period, type Snapshot } from "./model";

function Metric({ label, value, title }: { label: string; value: string; title?: string }) {
  return (
    <div className="metric-cell" title={title}>
      <span className="metric-label">{label}</span>
      <span className={`metric-value${value === unavailable ? " is-unavailable" : ""}`}>{value}</span>
    </div>
  );
}

function Graph({ days, account, changeSource, hasAccount }: {
  days: Day[]; account: boolean; changeSource: () => void; hasAccount: boolean;
}) {
  const [selected, select] = useState<number | null>(null);
  const active = days[selected ?? 6];
  const max = Math.max(1, ...days.map((day) => day.tokens ?? 0));
  return (
    <div className="graph-card">
      <div className="graph-header">
        {hasAccount
          ? <button className="text-button graph-title" onClick={() => { select(null); changeSource(); }}
            title="Switch between local and account token history">7-day usage · {account ? "Account" : "Local"}</button>
          : <span className="graph-title">7-day usage · Local</span>}
        <span className="graph-readout">{active ? `${active === days[6] && !account ? "Today" : dateLabel(active.date, { weekday: "short" })} · ${amount(active.tokens)}` : unavailable}</span>
      </div>
      {days.length > 0 && <div className="bars" onMouseLeave={() => select(null)}>
        {days.map((day, index) => (
          <button key={day.date} type="button" className={`bar-col${index === 6 ? " is-today-col" : ""}`}
            aria-label={`${dateLabel(day.date, { dateStyle: "medium" })}, ${amount(day.tokens)} tokens`}
            onMouseEnter={() => select(index)} onFocus={() => select(index)} onBlur={() => select(null)}>
            <span className={`bar${index === 6 ? " is-today" : ""}${day.tokens === null ? " no-data" : ""}`}
              style={{ height: day.tokens === null ? 2 : day.tokens === 0 ? 1 : Math.max(3, 42 * day.tokens / max) }} />
            <span className="bar-day">{dateLabel(day.date, { weekday: "narrow" })}</span>
          </button>
        ))}
      </div>}
    </div>
  );
}

export function Statistics({ snapshot, now, remaining, selected, selectedLimit, choose, zoom, resize, preview, expanded, refreshing, collapse, refresh, cycle, pointer }: {
  snapshot: Snapshot; now: number; remaining: number | null; preview: boolean; expanded: boolean; refreshing: boolean;
  selected: Period; selectedLimit: Limit | undefined; choose: (period: Period) => void; zoom: number; resize: (zoom: number) => void;
  collapse: () => void; refresh: () => void; cycle: () => void; pointer: PointerEventHandler<HTMLElement>;
}) {
  const [accountChart, setAccountChart] = useState(false);
  const activeAccount = accountChart && !preview && !!snapshot.accountDays;
  const days = activeAccount ? snapshot.accountDays! : snapshot.days;
  const known = days.filter((day) => day.tokens !== null);
  const weekly = known.length
    ? `${known.length === 7 ? "" : "≥"}${amount(known.reduce((sum, day) => sum + (day.tokens ?? 0), 0))}`
    : unavailable;
  const synced = snapshot.lastAccountSync;
  return (
    <section className="expanded-view" inert={!expanded} aria-label="Usage statistics">
      <header className="header" onPointerDown={pointer}>
        <div className="title-group">
          <span className="status-dot" />
          <h1 className="title">ChatGPT &amp; Codex</h1>
        </div>
        <div className="header-actions">
          {preview && <button className="text-button preview-control" onClick={cycle} title="Cycle sample allowance">Preview</button>}
          <span className="header-pill">{reading(remaining)}</span>
          <button className="collapse-btn" type="button" onClick={collapse} aria-label="Collapse widget">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
              <path d="M4 10l4-4 4 4" />
            </svg>
          </button>
        </div>
      </header>
      <div className="limits-card" aria-label="Reported usage limits">
        <div className="allowance-heading">
          <span>Shared allowance</span>
          {snapshot.accountStale && <span className="cached-label">Last synced</span>}
        </div>
        {(Object.keys(periods) as Period[]).map((key) => {
          const item = periods[key];
          const limit = snapshot.limits.find((candidate) => periodFor(candidate) === key);
          const value = limit?.remaining ?? null;
          const reset = limit?.resetsAt ?? null;
          return (
            <button key={key} className="period-row" type="button" aria-pressed={key === selected}
              disabled={!limit && snapshot.limits.some(periodFor)} onClick={() => choose(key)}
              style={{ "--row-accent": item.color, "--reading-color": levelColor(value, item.color) } as CSSProperties}>
              <span className="period-info"><span className="period-dot" /><span>{item.title}</span></span>
              <span className="limit-reset">{reset === null ? (limit ? "Reset time not reported" : "No reading") :
                `${reset > now ? "Resets in " : ""}${countdown(reset, now)}`}</span>
              <span className="limit-pct">{reading(value)}</span>
              <span className="track" aria-hidden="true"><span className="fill" style={{ width: `${value ?? 0}%` }} /></span>
            </button>
          );
        })}
        {snapshot.limits.filter((limit) => !periodFor(limit)).map((limit) => (
          <div className="limit-row" key={limit.key}>
            <div className="limit-meta">
              <div><span className="limit-name">{limit.name}</span>
                {limit.resetsAt !== null && <span className="limit-reset">{limit.resetsAt > now ? "Resets in " : ""}{countdown(limit.resetsAt, now)}</span>}</div>
              <span className="limit-pct">{reading(limit.remaining)}</span>
            </div>
            <div className="track" role="progressbar" aria-label={`${limit.name} remaining`} aria-valuenow={limit.remaining}>
              <div className="fill" style={{ width: `${limit.remaining}%` }} />
            </div>
          </div>
        ))}
        {snapshot.credits !== null && <div className="limit-meta"><span className="limit-name">Credits</span><span className="limit-pct">{snapshot.credits}</span></div>}
        {snapshot.resetCredits !== null && <div className="limit-meta"><span className="limit-name">Banked resets</span><span className="limit-pct">{snapshot.resetCredits}</span></div>}
      </div>
      <div className="metrics-grid">
        <Metric label="Tracked tokens" value={amount(snapshot.localTotal)} title="Tokens reported by local Codex logs" />
        <Metric label="Account tokens" value={amount(snapshot.accountTotal)} title="Lifetime activity reported by the signed-in account" />
        <Metric label="Renewal date" value={snapshot.renewalDate ? dateLabel(snapshot.renewalDate, { dateStyle: "medium" }) : unavailable} />
        <Metric label={`${periods[selected].title} reset`} value={selectedLimit?.resetsAt ? countdown(selectedLimit.resetsAt, now, true) : "—"} />
      </div>
      <Graph days={days} account={activeAccount} hasAccount={!preview && !!snapshot.accountDays}
        changeSource={() => setAccountChart(!activeAccount)} />
      <dl className="details">
        {[
          ["Input tokens", amount(snapshot.input)], ["Output tokens", amount(snapshot.output)],
          ["Cached input", amount(snapshot.cached)], [activeAccount ? "Latest day" : "Today", amount(days[6]?.tokens ?? null)],
          ["Last 7 days", weekly], ["Last allowance sync", synced ? new Date(synced * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "—"],
        ].map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}
      </dl>
      <footer className="footer">
        <div className="footer-controls">
          <label className="size-control">Widget size
            <select value={zoom} onChange={(event) => resize(Number(event.target.value))}>
              {sizes.map((size) => <option key={size} value={size}>{size}%</option>)}
            </select>
          </label>
          {!preview && <button className="text-button refresh-btn" type="button" onClick={refresh} disabled={refreshing}>{refreshing ? "Refreshing…" : "Refresh"}</button>}
        </div>
        <span role="status">{snapshot.accountStatus}<br />{snapshot.localStatus}</span>
      </footer>
    </section>
  );
}
