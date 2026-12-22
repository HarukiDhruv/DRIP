export type Limit = {
  key: string;
  name: string;
  remaining: number;
  resetsAt: number | null;
  shared: boolean;
  durationMinutes: number | null;
};

export type Period = "short" | "week";
export const periods = {
  short: { minutes: 300, label: "5h", title: "5-hour", color: "#20c99b" },
  week: { minutes: 10080, label: "Week", title: "Weekly", color: "#a4a0ff" },
} as const;
export const sizes = [70, 85, 100, 115, 130, 150];

export type Day = { date: string; tokens: number | null };

export type Snapshot = {
  limits: Limit[];
  credits: string | null;
  resetCredits: number | null;
  lastAccountSync: number | null;
  lastLocalSync: number | null;
  renewalDate: string | null;
  localTotal: number | null;
  input: number | null;
  output: number | null;
  cached: number | null;
  days: Day[];
  accountTotal: number | null;
  accountDays: Day[] | null;
  accountStatus: string;
  accountStale: boolean;
  localStatus: string;
};

export const unavailable = "Unavailable";
export const empty: Snapshot = {
  limits: [], credits: null, resetCredits: null,
  lastAccountSync: null, lastLocalSync: null, renewalDate: null,
  localTotal: null, input: null, output: null, cached: null, days: [],
  accountTotal: null, accountDays: null,
  accountStatus: "Checking Codex account…", accountStale: false, localStatus: "Checking local history…",
};

export const amount = (value: number | null) => value === null ? unavailable : value.toLocaleString();
export const pct = (value: number | null) => value === null ? unavailable : `${Number(value.toFixed(1))}%`;
export const periodFor = (limit: Limit): Period | undefined => limit.shared
  ? limit.durationMinutes === periods.short.minutes ? "short" : limit.durationMinutes === periods.week.minutes ? "week" : undefined
  : undefined;
export const levelColor = (value: number | null, accent: string) =>
  value === null ? "#b1b1bb" : value < 20 ? "#ff8793" : value <= 50 ? "#ffd08a" : accent;
export const reading = (value: number | null) => value === null ? "—" : pct(value);

export function countdown(reset: number | null, now: number, detailed = false) {
  if (reset === null) return unavailable;
  const seconds = Math.ceil(reset - now);
  if (seconds <= 0) return "Awaiting update";
  const days = Math.floor(seconds / 86400);
  const hours = Math.floor(seconds / 3600) % 24;
  const minutes = Math.floor(seconds / 60) % 60;
  if (days) return `${days}d ${hours}h`;
  if (detailed) return [hours, minutes, seconds % 60].map((n) => String(n).padStart(2, "0")).join(":");
  return hours ? `${hours}h ${minutes}m` : minutes ? `${minutes}m` : "<1m";
}

export function dateLabel(date: string, options: Intl.DateTimeFormatOptions) {
  return new Date(`${date}T12:00:00`).toLocaleDateString(undefined, options);
}
