import type { AppState } from "../state";

export interface ToolbarHandlers {
  onPowerChange(powered: boolean): void;
  onScanToggle(): void;
}

function makeBadge(text: string, tone: "success" | "warning"): HTMLSpanElement {
  const badge = document.createElement("span");
  const tones = {
    success: "border-success/30 bg-success/15 text-success",
    warning: "border-warning/30 bg-warning/15 text-warning",
  };
  badge.className = `inline-flex shrink-0 items-center rounded-full border px-2 py-0.5 text-[11px] font-medium ${tones[tone]}`;
  badge.textContent = text;
  return badge;
}

function makeSpinner(): HTMLSpanElement {
  const spinner = document.createElement("span");
  spinner.className =
    "inline-block h-3.5 w-3.5 shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent";
  spinner.setAttribute("aria-hidden", "true");
  return spinner;
}

function confirmPowerOff(onConfirm: () => void): void {
  document.querySelectorAll("dialog[data-power-off]").forEach((el) => el.remove());

  const dialog = document.createElement("dialog");
  dialog.dataset.powerOff = "";
  dialog.className =
    "fixed inset-0 m-auto w-[min(22rem,calc(100vw-2rem))] rounded-xl border border-white/10 bg-card p-0 text-ink shadow-2xl backdrop:bg-black/50";
  dialog.setAttribute("aria-labelledby", "power-off-title");
  dialog.innerHTML = `
    <div class="p-4">
      <h2 id="power-off-title" class="text-sm font-semibold">Turn off Bluetooth?</h2>
      <p class="mt-2 text-sm text-ink-secondary">Connected devices will be disconnected and scanning will stop.</p>
      <div class="mt-4 flex justify-end gap-2">
        <button type="button" data-action="cancel" class="h-9 rounded-full border border-white/10 bg-white/5 px-4 text-sm font-medium text-ink hover:bg-white/10">Cancel</button>
        <button type="button" data-action="confirm" class="h-9 rounded-full bg-danger px-4 text-sm font-semibold text-white hover:bg-danger/90">Turn Off</button>
      </div>
    </div>
  `;
  dialog.addEventListener("close", () => dialog.remove());
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) dialog.close();
  });
  dialog.querySelector('[data-action="cancel"]')?.addEventListener("click", () => dialog.close());
  dialog.querySelector('[data-action="confirm"]')?.addEventListener("click", () => {
    dialog.close();
    onConfirm();
  });

  document.body.append(dialog);
  dialog.showModal();
}

export function renderToolbar(
  container: HTMLElement,
  state: AppState,
  handlers: ToolbarHandlers,
): void {
  const adapter = state.adapter;
  const powerBusy = state.busy.power === true;
  const scanBusy = state.busy.scan === true;

  const root = document.createElement("div");
  root.className = "flex min-h-14 flex-wrap items-center gap-x-4 gap-y-2 px-3 py-2 md:px-4";

  const info = document.createElement("div");
  info.className = "flex min-w-0 flex-1 items-center gap-2";

  const identity = document.createElement("div");
  identity.className = "min-w-0";
  const nameEl = document.createElement("div");
  nameEl.className = adapter
    ? "truncate text-sm font-semibold"
    : "truncate text-sm font-semibold text-ink-secondary";
  const addressEl = document.createElement("div");
  addressEl.className = "truncate font-mono text-xs text-ink-secondary";

  if (adapter) {
    const displayName = adapter.name || adapter.alias || adapter.id;
    nameEl.textContent = displayName;
    nameEl.title = displayName;
    addressEl.textContent = adapter.address;
    addressEl.title = adapter.address;
    identity.append(nameEl, addressEl);
    info.append(identity);
    if (adapter.powered) info.append(makeBadge("Powered", "success"));
    if (adapter.discovering) info.append(makeBadge("Discovering", "warning"));
  } else {
    nameEl.textContent = "No Bluetooth adapter";
    identity.append(nameEl);
    info.append(identity);
  }

  const controls = document.createElement("div");
  controls.className = "flex shrink-0 items-center gap-2";

  const powerGroup = document.createElement("div");
  powerGroup.className = "flex items-center gap-2";
  if (powerBusy) powerGroup.append(makeSpinner());

  const powerLabel = document.createElement("span");
  powerLabel.className = "hidden text-xs font-medium text-ink-secondary sm:inline";
  powerLabel.textContent = "Power";

  const powered = adapter?.powered === true;
  const powerSwitch = document.createElement("button");
  powerSwitch.type = "button";
  powerSwitch.setAttribute("role", "switch");
  powerSwitch.setAttribute("aria-label", "Adapter power");
  powerSwitch.setAttribute("aria-checked", String(powered));
  if (powerBusy) powerSwitch.setAttribute("aria-busy", "true");
  powerSwitch.disabled = adapter === null || powerBusy;
  powerSwitch.className = [
    "relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border border-white/10 transition-colors",
    "disabled:cursor-not-allowed disabled:opacity-40",
    powered ? "bg-accent" : "bg-white/15",
  ].join(" ");
  const thumb = document.createElement("span");
  thumb.className = [
    "inline-block h-5 w-5 rounded-full bg-white shadow transition-transform",
    powered ? "translate-x-5" : "translate-x-0.5",
  ].join(" ");
  powerSwitch.append(thumb);
  powerSwitch.addEventListener("click", () => {
    if (!adapter || powerBusy) return;
    const next = !adapter.powered;
    if (!next) {
      const hasConnected = Object.values(state.devices).some((device) => device.connected);
      if (adapter.discovering || hasConnected) {
        confirmPowerOff(() => handlers.onPowerChange(false));
        return;
      }
    }
    handlers.onPowerChange(next);
  });
  powerGroup.append(powerLabel, powerSwitch);

  const scanning = adapter?.discovering === true;
  const scanButton = document.createElement("button");
  scanButton.type = "button";
  scanButton.disabled = adapter === null || scanBusy;
  if (scanBusy) scanButton.setAttribute("aria-busy", "true");
  scanButton.className =
    "inline-flex h-9 items-center justify-center gap-2 rounded-full border border-white/10 bg-white/5 px-4 text-sm font-medium text-ink transition-colors hover:bg-white/10 disabled:cursor-not-allowed disabled:opacity-40";
  if (scanBusy) scanButton.append(makeSpinner());
  const scanLabel = document.createElement("span");
  scanLabel.textContent = scanning ? "Stop Scan" : "Start Scan";
  scanButton.append(scanLabel);
  scanButton.addEventListener("click", () => {
    if (!adapter || scanBusy) return;
    handlers.onScanToggle();
  });

  controls.append(powerGroup, scanButton);
  root.append(info, controls);
  container.replaceChildren(root);
}
