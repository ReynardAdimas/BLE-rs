import type { GattKind } from "../api";
import { writePreview, type WriteMode } from "../hex";

export type GattWriteType = "request" | "command";

export interface WriteTarget {
  id: string;
  path: string;
  kind: GattKind;
  name: string | null;
  uuid: string;
  flags: string[];
}

export interface WriteFormHandlers {
  onSubmit(
    target: WriteTarget,
    valueHex: string,
    writeType: GattWriteType,
  ): Promise<number | null>;
  onClose(): void;
}

export interface WriteFormView {
  element: HTMLElement;
  render(target: WriteTarget | null, busy: boolean): void;
}

function hasFlag(flags: string[], name: string): boolean {
  return flags.includes(name);
}

export function showsWriteTypeChoice(target: Pick<WriteTarget, "kind" | "flags">): boolean {
  return (
    target.kind === "characteristic" &&
    hasFlag(target.flags, "write") &&
    hasFlag(target.flags, "write-without-response")
  );
}

export function resolveWriteType(
  target: Pick<WriteTarget, "kind" | "flags">,
  choice: GattWriteType,
): GattWriteType {
  if (target.kind === "descriptor") return "request";
  const canRequest = hasFlag(target.flags, "write");
  const canCommand = hasFlag(target.flags, "write-without-response");
  if (!canRequest && canCommand) return "command";
  if (canRequest && canCommand) return choice;
  return "request";
}

function makeSpinner(): HTMLSpanElement {
  const spinner = document.createElement("span");
  spinner.className =
    "inline-block h-3.5 w-3.5 shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent";
  spinner.setAttribute("aria-hidden", "true");
  spinner.style.display = "none";
  return spinner;
}

export function createWriteForm(handlers: WriteFormHandlers): WriteFormView {
  const root = document.createElement("dialog");
  root.className =
    "fixed inset-0 m-auto max-h-[calc(100vh-2rem)] w-[min(32rem,calc(100vw-2rem))] overflow-y-auto rounded-xl border border-white/10 bg-card p-0 text-ink shadow-2xl backdrop:bg-black/50";
  root.setAttribute("aria-label", "Write value");
  root.addEventListener("cancel", (event) => {
    event.preventDefault();
    handlers.onClose();
  });

  const panel = document.createElement("div");
  panel.className = "p-4 md:p-5";

  const header = document.createElement("div");
  header.className = "flex items-start justify-between gap-3";

  const headerText = document.createElement("div");
  headerText.className = "min-w-0";
  const title = document.createElement("div");
  title.className = "text-sm font-semibold text-ink";
  title.textContent = "Write";
  const targetLabel = document.createElement("div");
  targetLabel.className = "mt-0.5 font-mono text-xs break-all text-ink-secondary";
  headerText.append(title, targetLabel);

  const closeButton = document.createElement("button");
  closeButton.type = "button";
  closeButton.className =
    "flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-base leading-none text-ink-secondary hover:bg-white/10 hover:text-ink";
  closeButton.setAttribute("aria-label", "Close write panel");
  closeButton.textContent = "×";
  closeButton.addEventListener("click", () => handlers.onClose());
  header.append(headerText, closeButton);

  const controls = document.createElement("div");
  controls.className = "mt-3 flex flex-wrap items-center gap-3";

  const modeGroup = document.createElement("div");
  modeGroup.className =
    "inline-flex rounded-full border border-white/10 bg-white/5 p-0.5";
  modeGroup.setAttribute("role", "group");
  modeGroup.setAttribute("aria-label", "Write mode");

  const modes: { mode: WriteMode; label: string }[] = [
    { mode: "hex", label: "Hex" },
    { mode: "ascii", label: "ASCII" },
    { mode: "text", label: "Text" },
  ];
  const modeButtons = new Map<WriteMode, HTMLButtonElement>();
  for (const entry of modes) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = entry.label;
    button.addEventListener("click", () => {
      if (isBusy()) return;
      mode = entry.mode;
      status = "";
      recompute();
      syncUI();
    });
    modeButtons.set(entry.mode, button);
    modeGroup.append(button);
  }

  const writeTypeWrap = document.createElement("label");
  writeTypeWrap.className = "items-center gap-2 text-xs text-ink-secondary";
  writeTypeWrap.style.display = "none";
  const writeTypeText = document.createElement("span");
  writeTypeText.textContent = "Write type";
  const writeTypeSelect = document.createElement("select");
  writeTypeSelect.className =
    "h-8 rounded-[10px] border border-white/10 bg-white/5 px-2 text-xs text-ink outline-none focus:border-accent/70 disabled:opacity-50";
  for (const value of ["request", "command"] as const) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = value === "request" ? "Request" : "Command";
    option.className = "bg-card text-ink";
    writeTypeSelect.append(option);
  }
  writeTypeSelect.addEventListener("change", () => {
    choice = writeTypeSelect.value === "command" ? "command" : "request";
  });
  writeTypeWrap.append(writeTypeText, writeTypeSelect);
  controls.append(modeGroup, writeTypeWrap);

  const textarea = document.createElement("textarea");
  textarea.rows = 3;
  textarea.spellcheck = false;
  textarea.autocomplete = "off";
  textarea.setAttribute("aria-label", "Write value");
  textarea.className =
    "mt-2 min-h-20 w-full resize-y rounded-[10px] border border-white/10 bg-window/60 p-3 font-mono text-xs text-ink placeholder:text-ink-secondary/60 outline-none focus:border-accent/70 disabled:opacity-50";
  textarea.addEventListener("input", () => {
    input = textarea.value;
    status = "";
    recompute();
    syncUI();
  });

  const previewBox = document.createElement("div");
  previewBox.className =
    "mt-2 rounded-[10px] border border-white/10 bg-window/40 p-2.5";
  const previewTop = document.createElement("div");
  previewTop.className = "flex items-center justify-between gap-2";
  const previewLabel = document.createElement("span");
  previewLabel.className = "text-[11px] text-ink-secondary";
  previewLabel.textContent = "Preview";
  const byteCount = document.createElement("span");
  byteCount.className = "font-mono text-[11px] text-ink-secondary";
  previewTop.append(previewLabel, byteCount);
  const previewHex = document.createElement("div");
  previewHex.className =
    "mt-1 font-mono text-xs break-all whitespace-pre-wrap text-ink";
  previewBox.append(previewTop, previewHex);

  const errorEl = document.createElement("div");
  errorEl.className = "mt-2 text-xs break-words text-danger";
  errorEl.style.display = "none";
  errorEl.setAttribute("role", "alert");

  const statusEl = document.createElement("div");
  statusEl.className = "mt-2 text-xs break-words text-success";
  statusEl.style.display = "none";
  statusEl.setAttribute("role", "status");

  const footer = document.createElement("div");
  footer.className = "mt-3 flex justify-end";
  const submitButton = document.createElement("button");
  submitButton.type = "button";
  submitButton.className =
    "inline-flex h-9 items-center justify-center gap-2 rounded-full bg-accent px-4 text-sm font-semibold text-white transition-colors hover:bg-accent/90 disabled:cursor-not-allowed disabled:opacity-40";
  const submitSpinner = makeSpinner();
  const submitText = document.createElement("span");
  submitText.textContent = "Write";
  submitButton.append(submitSpinner, submitText);
  submitButton.addEventListener("click", () => void submit());
  footer.append(submitButton);

  panel.append(header, controls, textarea, previewBox, errorEl, statusEl, footer);
  root.append(panel);
  root.addEventListener("click", (event) => {
    if (event.target === root) handlers.onClose();
  });

  let target: WriteTarget | null = null;
  let currentKey: string | null = null;
  let mode: WriteMode = "hex";
  let input = "";
  let choice: GattWriteType = "request";
  let valid = true;
  let previewHexValue = "";
  let byteCountValue = 0;
  let validationError: string | null = null;
  let status = "";
  let busyState = false;
  let activeSubmit: number | null = null;
  let submitSeq = 0;

  function isBusy(): boolean {
    return busyState || activeSubmit !== null;
  }

  function recompute(): void {
    try {
      const preview = writePreview(mode, input);
      valid = true;
      previewHexValue = preview.hex;
      byteCountValue = preview.byteCount;
      validationError = null;
    } catch (err) {
      valid = false;
      previewHexValue = "";
      byteCountValue = 0;
      validationError = err instanceof Error ? err.message : String(err);
    }
  }

  function updatePreviewUI(): void {
    previewHex.textContent = valid ? previewHexValue || "—" : "—";
    byteCount.textContent = valid ? `${byteCountValue} bytes` : "—";
    if (validationError) {
      errorEl.textContent = validationError;
      errorEl.style.display = "block";
    } else {
      errorEl.textContent = "";
      errorEl.style.display = "none";
    }
  }

  function updateStatusUI(): void {
    if (status) {
      statusEl.textContent = status;
      statusEl.style.display = "block";
    } else {
      statusEl.textContent = "";
      statusEl.style.display = "none";
    }
  }

  function updateModeUI(): void {
    for (const entry of modes) {
      const button = modeButtons.get(entry.mode)!;
      const active = entry.mode === mode;
      button.disabled = isBusy();
      button.setAttribute("aria-pressed", String(active));
      button.className = [
        "h-7 rounded-full px-3 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40",
        active ? "bg-white/15 text-ink" : "text-ink-secondary hover:text-ink",
      ].join(" ");
    }
  }

  function updateWriteTypeUI(): void {
    if (!target) return;
    const show = showsWriteTypeChoice(target);
    writeTypeWrap.style.display = show ? "flex" : "none";
    writeTypeSelect.value = choice;
    writeTypeSelect.disabled = isBusy();
  }

  function updateControlsUI(): void {
    const busy = isBusy();
    textarea.disabled = busy;
    textarea.placeholder =
      mode === "hex" ? "01 02 AB" : mode === "ascii" ? "Hello" : "Text…";
    submitButton.disabled = busy || !valid;
    if (busy) submitButton.setAttribute("aria-busy", "true");
    else submitButton.removeAttribute("aria-busy");
    submitSpinner.style.display = busy ? "inline-block" : "none";
    submitText.textContent = busy ? "Writing…" : "Write";
  }

  function syncUI(): void {
    updatePreviewUI();
    updateStatusUI();
    updateModeUI();
    updateWriteTypeUI();
    updateControlsUI();
  }

  async function submit(): Promise<void> {
    if (!target || !valid || isBusy()) return;
    const submitTarget = target;
    const submitKey = currentKey;
    const valueHex = previewHexValue;
    const writeType = resolveWriteType(target, choice);

    const id = ++submitSeq;
    activeSubmit = id;
    status = "";
    syncUI();

    try {
      const count = await handlers.onSubmit(submitTarget, valueHex, writeType);
      if (activeSubmit === id && currentKey === submitKey && count !== null) {
        status = `Wrote ${count} bytes`;
      }
    } catch {
      // API errors are surfaced as a global toast by the handler.
    } finally {
      if (activeSubmit === id) {
        activeSubmit = null;
        syncUI();
      }
    }
  }

  return {
    element: root,
    render(nextTarget, busy) {
      busyState = busy;
      const nextKey = nextTarget ? `${nextTarget.kind}:${nextTarget.path}` : null;
      if (nextKey !== currentKey) {
        currentKey = nextKey;
        target = nextTarget;
        mode = "hex";
        input = "";
        choice = "request";
        status = "";
        textarea.value = "";
        writeTypeSelect.value = "request";
        if (nextTarget) recompute();
        else {
          valid = true;
          previewHexValue = "";
          byteCountValue = 0;
          validationError = null;
        }
      } else {
        target = nextTarget;
      }

      if (!target) {
        if (root.open) root.close();
        return;
      }

      const label = target.name
        ? `${target.name} (${target.uuid}) · ${target.kind}`
        : `${target.uuid} · ${target.kind}`;
      targetLabel.textContent = label;
      syncUI();
      if (!root.open && root.isConnected) {
        root.showModal();
        textarea.focus();
      }
    },
  };
}
