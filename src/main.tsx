import { useCallback, useEffect, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import { createRoot } from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Liquid } from "./Liquid";
import { Statistics } from "./Statistics";
import { empty, levelColor, periodFor, periods, sizes, type Period, type Snapshot } from "./model";
import { previewLevels, previewSnapshot } from "./preview";
import "./stitch.css";
import "./widget.css";

const native = isTauri();
const collapsedHeight = 228;

function App() {
  const [expanded, setExpanded] = useState(false);
  const [height, setHeight] = useState(704);
  const [zoom, setZoom] = useState(() => {
    const saved = Number(localStorage.getItem("drip-size"));
    return sizes.includes(saved) ? saved : 100;
  });
  const zoomRef = useRef(zoom);
  const [period, setPeriod] = useState<Period>(() => localStorage.getItem("drip-period") === "week" ? "week" : "short");
  const [live, setLive] = useState(empty);
  const [preview, setPreview] = useState(!native && new URLSearchParams(location.search).get("preview") === "1");
  const [previewIndex, setPreviewIndex] = useState(0);
  const [previewStart, setPreviewStart] = useState(() => Math.floor(Date.now() / 1000));
  const [now, setNow] = useState(() => Math.floor(Date.now() / 1000));
  const [refreshing, setRefreshing] = useState(false);
  const [visible, setVisible] = useState(!document.hidden);
  const expandedRef = useRef(false);
  const animating = useRef(false);
  const refreshBusy = useRef(false);
  const suppressUntil = useRef(0);
  const shell = useRef<HTMLElement>(null);
  const snapshot = preview ? previewSnapshot(previewLevels[previewIndex], previewStart) : live;
  const hasShort = snapshot.limits.some((limit) => periodFor(limit) === "short");
  const hasWeek = snapshot.limits.some((limit) => periodFor(limit) === "week");
  const active = hasShort === hasWeek ? period : hasShort ? "short" : "week";
  const selected = snapshot.limits.find((limit) => periodFor(limit) === active)
    ?? (!hasShort && !hasWeek ? snapshot.limits.find((limit) => limit.shared) : undefined);
  const remaining = selected?.remaining ?? null;
  const accent = periods[active].color;

  function choose(next: Period) {
    setPeriod(next);
    localStorage.setItem("drip-period", next);
  }

  async function resize(next: number) {
    if (animating.current || !sizes.includes(next)) return;
    animating.current = true;
    try {
      if (native) setHeight(await invoke<number>("resize_widget", { expanded: true, zoom: next }));
      zoomRef.current = next;
      setZoom(next);
      localStorage.setItem("drip-size", String(next));
    } finally {
      animating.current = false;
    }
  }

  const refresh = useCallback(async () => {
    if (!native || refreshBusy.current) return;
    refreshBusy.current = true;
    setRefreshing(true);
    try {
      setLive(await invoke<Snapshot>("refresh_usage"));
    } catch {
      setLive((previous) => ({ ...previous, accountStatus: "Could not refresh Codex. Try Refresh.", accountStale: previous.limits.length > 0 }));
    } finally {
      refreshBusy.current = false;
      setRefreshing(false);
    }
  }, []);

  const toggle = useCallback(async (openSize = false) => {
    if (animating.current) return;
    if (openSize && expandedRef.current) {
      shell.current?.querySelector<HTMLSelectElement>(".size-control select")?.focus();
      return;
    }
    animating.current = true;
    const next = !expandedRef.current;
    try {
      if (next && native) setHeight(await invoke<number>("resize_widget", { expanded: true, zoom: zoomRef.current }));
      expandedRef.current = next;
      setExpanded(next);
      await new Promise((resolve) => setTimeout(resolve, matchMedia("(prefers-reduced-motion: reduce)").matches ? 35 : 500));
      if (!next && native) await invoke("resize_widget", { expanded: false, zoom: zoomRef.current });
      shell.current?.querySelector<HTMLElement>(openSize ? ".size-control select" : next ? ".collapse-btn" : ".collapsed-view")
        ?.focus({ preventScroll: !openSize });
    } catch {
      expandedRef.current = false;
      setExpanded(false);
    } finally {
      animating.current = false;
    }
  }, []);

  useEffect(() => {
    const visibility = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", visibility);
    return () => document.removeEventListener("visibilitychange", visibility);
  }, []);

  useEffect(() => {
    if (!expanded || !visible) return;
    const tick = () => setNow(Math.floor(Date.now() / 1000));
    tick();
    const timer = setInterval(tick, 1000);
    return () => clearInterval(timer);
  }, [expanded, visible]);

  useEffect(() => {
    if (!native) return;
    const stop = Promise.all([
      listen("drip-refresh", () => void refresh()),
      listen("drip-toggle", () => void toggle()),
      listen("drip-size", () => void toggle(true)),
      listen<boolean>("drip-preview", ({ payload }) => {
        setPreview(payload);
        setPreviewIndex(0);
        setPreviewStart(Math.floor(Date.now() / 1000));
      }),
    ]);
    void invoke("show_ready_widget", { zoom: zoomRef.current }).catch(() => {
      setLive((previous) => ({ ...previous, localStatus: "The desktop window could not be opened." }));
    });
    void refresh();
    const timer = setInterval(() => void refresh(), 60_000);
    return () => {
      clearInterval(timer);
      void stop.then((unlisten) => unlisten.forEach((remove) => remove()));
    };
  }, [refresh, toggle]);

  useEffect(() => {
    if (!native) return;
    const now = Date.now();
    const future = live.limits.flatMap(({ resetsAt }) => resetsAt && resetsAt * 1000 > now ? [resetsAt] : []);
    if (!future.length) return;
    const delay = Math.min(...future) * 1000 - now + 1500;
    // Normal polling covers distant dates and keeps this timer within the platform limit.
    if (delay > 60_000) return;
    const timer = setTimeout(() => void refresh(), delay);
    return () => clearTimeout(timer);
  }, [live.limits, refresh]);

  function drag(event: PointerEvent<HTMLElement>) {
    if (!native || event.button !== 0 || animating.current) return;
    if ((event.target as Element).closest("button") !== null && event.currentTarget.tagName !== "BUTTON") return;
    const startX = event.screenX;
    const startY = event.screenY;
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
      window.removeEventListener("pointercancel", stop);
      window.removeEventListener("blur", stop);
    };
    const move = (next: globalThis.PointerEvent) => {
      if (!(next.buttons & 1)) return stop();
      if (Math.hypot(next.screenX - startX, next.screenY - startY) < 4) return;
      stop();
      suppressUntil.current = Infinity;
      void getCurrentWindow().startDragging().catch(() => {});
      window.addEventListener("pointerdown", () => { suppressUntil.current = 0; }, { once: true, capture: true });
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop, { once: true });
    window.addEventListener("pointercancel", stop, { once: true });
    window.addEventListener("blur", stop, { once: true });
  }

  const suppressClick = () => Date.now() < suppressUntil.current;
  return (
    <main ref={shell} className={`widget${expanded ? "" : " is-collapsed"}${visible ? "" : " is-hidden"}`}
      style={{ zoom: zoom / 100, "--accent": accent, "--level-color": levelColor(remaining, "#f4f4f5"), "--expanded-height": `${height}px`, "--collapsed-height": `${collapsedHeight}px` } as CSSProperties}
      onKeyDown={(event) => { if (event.key === "Escape" && expanded) void toggle(); }}
      onClick={(event) => {
        const target = event.target as Element;
        if (expanded && !suppressClick() && !target.closest("button")
          && (target.matches(".expanded-view") || target.closest(".header"))) void toggle();
      }}>
      <Liquid value={remaining} stale={snapshot.accountStale && remaining !== null} label={selected?.name ?? periods[active].title}
        preview={preview} expanded={expanded} toggle={() => void toggle()} pointer={drag} suppressClick={suppressClick} />
      {(!selected || hasShort || hasWeek) && <div className="period-switch" inert={expanded} aria-label="Allowance window">
        {(Object.keys(periods) as Period[]).map((key) => <button key={key} type="button" aria-pressed={key === active}
          disabled={hasShort !== hasWeek && key !== active}
          aria-label={periods[key].title + " allowance"} style={{ "--period-accent": periods[key].color } as CSSProperties}
          onClick={() => choose(key)}>{periods[key].label}</button>)}
      </div>}
      <Statistics snapshot={snapshot} now={now} remaining={remaining} selected={active} selectedLimit={selected} choose={choose}
        zoom={zoom} resize={(next) => void resize(next).catch(() => {})}
        preview={preview} expanded={expanded} refreshing={refreshing}
        collapse={() => void toggle()} refresh={() => void refresh()} cycle={() => setPreviewIndex((index) => (index + 1) % previewLevels.length)} pointer={drag} />
    </main>
  );
}

createRoot(document.getElementById("root")!).render(<App />);
