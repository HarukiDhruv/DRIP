import type { CSSProperties, PointerEventHandler } from "react";
import { reading } from "./model";

export function Liquid({ value, stale, label, preview, expanded, toggle, pointer, suppressClick }: {
  value: number | null;
  stale: boolean;
  label: string;
  preview: boolean;
  expanded: boolean;
  toggle: () => void;
  pointer: PointerEventHandler<HTMLButtonElement>;
  suppressClick: () => boolean;
}) {
  return (
    <button className={`collapsed-view${value === 0 ? " is-exhausted" : ""}${value === null ? " has-no-reading" : ""}`} type="button" inert={expanded} aria-expanded={expanded}
      aria-label={`${preview ? "Preview. " : ""}Expand usage widget. ${label}: ${value === null ? "No reading yet" : reading(value)}${stale ? ", last synced" : ""}`}
      onPointerDown={pointer} onClick={(event) => { if (!event.detail || !suppressClick()) toggle(); }}>
      <div className="liquid-stage" style={{ "--level": `${100 - (value ?? 0)}%` } as CSSProperties} aria-hidden="true">
        <svg className="wave-layer wave-back" viewBox="0 0 232 240" preserveAspectRatio="none">
          <path d="M 0 14 Q 29 0, 58 14 T 116 14 T 174 14 T 232 14 L 232 240 L 0 240 Z" />
        </svg>
        <svg className="wave-layer wave-front" viewBox="0 0 232 240" preserveAspectRatio="none">
          <path d="M 0 14 Q 29 5, 58 14 T 116 14 T 174 14 T 232 14 L 232 240 L 0 240 Z" />
        </svg>
      </div>
      <span className="collapsed-pill">{reading(value)}</span>
      {stale && !preview && <span className="preview-tag stale-tag">Last synced</span>}
      {preview && <span className="preview-tag">Preview</span>}
    </button>
  );
}
