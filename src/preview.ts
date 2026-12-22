import { empty, type Snapshot } from "./model";

export const previewLevels = [74, 24, 0, 100, 15];

export function previewSnapshot(remaining: number, startedAt: number): Snapshot {
  const days = [42000, 68000, 54000, 31000, 79000, 61000, 26000].map((tokens, index) => {
    const date = new Date(startedAt * 1000);
    date.setDate(date.getDate() + index - 6);
    const parts = [date.getFullYear(), date.getMonth() + 1, date.getDate()];
    return { date: parts.map((n) => String(n).padStart(2, "0")).join("-"), tokens };
  });
  return {
    ...empty, days, localTotal: 1428900, input: 1228900, output: 200000, cached: 470000,
    lastLocalSync: startedAt, lastAccountSync: startedAt, renewalDate: "2027-01-14",
    accountStatus: "Sample account data", localStatus: "Sample token history",
    limits: [
      { key: "short", name: "5-hour allowance", remaining, resetsAt: startedAt + 8048, shared: true, durationMinutes: 300 },
      { key: "week", name: "Weekly allowance", remaining: Math.min(100, remaining + 12), resetsAt: startedAt + 385200, shared: true, durationMinutes: 10080 },
    ],
  };
}
