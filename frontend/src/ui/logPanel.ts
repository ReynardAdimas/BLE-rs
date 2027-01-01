import type { AppState, LogEntry } from "../state";
import { formatTimestamp, hexToAscii } from "./format";

export interface LogPanelHandlers {
  onClearLog(id: string): void;
}

export interface LogPanelView {
  element: HTMLElement;
  render(state: AppState, id: string): void;
}

const EMPTY_LOG: LogEntry[] = [];

function makeDirectionBadge(direction: LogEntry["direction"]): HTMLSpanElement {
  const badge = document.createElement("span");
  badge.className = `inline-flex shrink-0 items-center rounded-full border px-2 py-0.5 text-[10px] font-medium ${
    direction === "read"
      ? "border-accent/30 bg-accent/15 text-accent"
      : "border-success/30 bg-success/15 text-success"
  }`;
  badge.textContent = direction === "read" ? "Read" : "Notify";
  return badge;
}

function renderEntry(entry: LogEntry): HTMLElement {
  const row = document.createElement("div");
  row.className = "border-b border-white/5 px-3 py-2.5 last:border-b-0";

  const header = document.createElement("div");
  header.className = "flex flex-wrap items-center gap-2";

  const time = document.createElement("span");
  time.className = "font-mono text-[11px] text-ink-secondary";
  time.textContent = formatTimestamp(entry.timestamp);

  const label = document.createElement("span");
  label.className = "min-w-0 text-xs font-medium break-all text-ink";
  const primary = entry.name ?? entry.path;
  label.textContent = primary;
  label.title = primary;

  header.append(time, makeDirectionBadge(entry.direction), label);
  row.append(header);

  if (entry.name) {
    const path = document.createElement("div");
    path.className = "mt-0.5 font-mono text-[11px] break-all text-ink-secondary";
    path.textContent = entry.path;
    path.title = entry.path;
    row.append(path);
  }

  const valueBox = document.createElement("div");
  valueBox.className = "mt-1.5 rounded-md border border-white/5 bg-window/50 p-2";

  const hex = document.createElement("div");
  hex.className = "font-mono text-xs break-all whitespace-pre-wrap text-ink";
  hex.textContent = entry.valueHex;

  const ascii = document.createElement("div");
  ascii.className =
    "mt-0.5 font-mono text-xs break-all whitespace-pre-wrap text-ink-secondary";
  ascii.textContent = hexToAscii(entry.valueHex);

  valueBox.append(hex, ascii);
  row.append(valueBox);
  return row;
}

export function createLogPanel(handlers: LogPanelHandlers): LogPanelView {
  const element = document.createElement("section");
  element.className = "rounded-xl border border-white/10 bg-card p-4 shadow-sm md:p-5";

  const top = document.createElement("div");
  top.className = "flex flex-wrap items-center justify-between gap-2";

  const titleWrap = document.createElement("div");
  titleWrap.className = "flex items-center gap-2";
  const heading = document.createElement("h2");
  heading.className = "text-xs font-semibold tracking-wider text-ink-secondary uppercase";
  heading.textContent = "Log";
  const count = document.createElement("span");
  count.className = "font-mono text-[11px] text-ink-secondary";
  titleWrap.append(heading, count);

  const clearButton = document.createElement("button");
  clearButton.type = "button";
  clearButton.className =
    "inline-flex h-7 items-center justify-center rounded-full border border-white/10 bg-white/5 px-3 text-xs font-medium text-ink transition-colors hover:bg-white/10 disabled:cursor-not-allowed disabled:opacity-40";
  clearButton.textContent = "Clear";

  top.append(titleWrap, clearButton);

  const scroll = document.createElement("div");
  scroll.className =
    "mt-3 max-h-80 overflow-y-auto rounded-[10px] border border-white/10 bg-window/40";
  scroll.tabIndex = 0;
  scroll.setAttribute("aria-label", "Device log");

  element.append(top, scroll);

  let currentId: string | null = null;
  let lastLog: LogEntry[] | null = null;

  clearButton.addEventListener("click", () => {
    if (currentId !== null) handlers.onClearLog(currentId);
  });

  return {
    element,
    render(state, id) {
      const tab = state.tabs[id];
      const log = tab?.log ?? EMPTY_LOG;
      currentId = id;

      if (log === lastLog) return;
      lastLog = log;
      clearButton.disabled = log.length === 0;
      count.textContent = `${log.length}`;

      const nearBottom =
        scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight <= 32;
      const previousScrollTop = scroll.scrollTop;

      if (log.length === 0) {
        const empty = document.createElement("div");
        empty.className = "px-3 py-8 text-center text-sm text-ink-secondary";
        empty.textContent = "No log entries yet.";
        scroll.replaceChildren(empty);
        return;
      }

      const fragment = document.createDocumentFragment();
      for (const entry of log) fragment.append(renderEntry(entry));
      scroll.replaceChildren(fragment);
      scroll.scrollTop = nearBottom ? scroll.scrollHeight : previousScrollTop;
    },
  };
}
