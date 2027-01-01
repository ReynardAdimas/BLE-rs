import type { AppState } from "../state";
import { deviceName } from "./format";
import { DEVICES_HASH, formatRoute } from "./router";

export interface Layout {
  root: HTMLElement;
  tabs: HTMLElement;
  toolbar: HTMLElement;
  banners: HTMLElement;
  content: HTMLElement;
  toast: HTMLElement;
}

export interface SidebarHandlers {
  select(hash: string): void;
  close(id: string): void;
}

export function createLayout(mount: HTMLElement): Layout {
  mount.innerHTML = `
    <div class="flex h-full min-h-0 w-full flex-col bg-window text-ink md:flex-row">
      <aside class="flex w-full shrink-0 flex-col border-b border-white/10 bg-sidebar/95 md:h-full md:w-64 md:border-r md:border-b-0 md:backdrop-blur">
        <div class="hidden items-center gap-3 px-4 pt-4 pb-3 md:flex">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-accent text-sm font-semibold text-white shadow-sm">B</div>
          <div class="min-w-0">
            <div class="truncate text-sm font-semibold tracking-tight">WebBLE</div>
            <div class="truncate text-xs text-ink-secondary">Bluetooth LE Explorer</div>
          </div>
        </div>
        <nav class="flex flex-row gap-1 overflow-x-auto px-2 py-2 md:min-h-0 md:flex-1 md:flex-col md:overflow-x-hidden md:overflow-y-auto" data-slot="tabs" aria-label="Views"></nav>
      </aside>
      <div class="flex min-h-0 min-w-0 flex-1 flex-col">
        <header class="min-h-14 shrink-0 border-b border-white/10 bg-window/80 empty:hidden" data-slot="toolbar"></header>
        <div class="shrink-0" data-slot="banners"></div>
        <main class="min-h-0 flex-1 overflow-y-auto p-4 md:p-6" data-slot="content"></main>
      </div>
      <div class="pointer-events-none fixed right-4 bottom-4 z-50 flex w-[min(22rem,calc(100vw-2rem))] flex-col items-end gap-2" data-slot="toast" aria-live="polite" popover="manual"></div>
    </div>
  `;
  return {
    root: mount.firstElementChild as HTMLElement,
    tabs: mount.querySelector<HTMLElement>('[data-slot="tabs"]')!,
    toolbar: mount.querySelector<HTMLElement>('[data-slot="toolbar"]')!,
    banners: mount.querySelector<HTMLElement>('[data-slot="banners"]')!,
    content: mount.querySelector<HTMLElement>('[data-slot="content"]')!,
    toast: mount.querySelector<HTMLElement>('[data-slot="toast"]')!,
  };
}

function makeTab(options: {
  label: string;
  active: boolean;
  onSelect: () => void;
  onClose?: () => void;
}): HTMLElement {
  const tab = document.createElement("div");
  tab.className = [
    "group flex max-w-56 shrink-0 items-center rounded-[10px] transition-colors md:w-full md:max-w-none",
    options.active
      ? "bg-white/10 text-ink"
      : "text-ink-secondary hover:bg-white/5 hover:text-ink",
  ].join(" ");

  const select = document.createElement("button");
  select.type = "button";
  select.className = [
    "min-w-0 flex-1 truncate py-2 text-left text-sm font-medium",
    options.onClose ? "pl-3 pr-1" : "px-3",
  ].join(" ");
  select.textContent = options.label;
  select.title = options.label;
  if (options.active) select.setAttribute("aria-current", "page");
  select.addEventListener("click", options.onSelect);
  tab.append(select);

  if (options.onClose) {
    const close = document.createElement("button");
    close.type = "button";
    close.className =
      "mr-1 flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-base leading-none text-ink-secondary hover:bg-white/10 hover:text-ink";
    close.setAttribute("aria-label", `Close ${options.label}`);
    close.textContent = "×";
    close.addEventListener("click", (event) => {
      event.stopPropagation();
      options.onClose?.();
    });
    tab.append(close);
  }

  return tab;
}

export function renderSidebar(
  layout: Layout,
  state: AppState,
  handlers: SidebarHandlers,
): void {
  const fragment = document.createDocumentFragment();
  fragment.append(
    makeTab({
      label: "Devices",
      active: state.activeTab === null,
      onSelect: () => handlers.select(DEVICES_HASH),
    }),
  );

  for (const id of Object.keys(state.tabs)) {
    const device = state.devices[id];
    const label = device ? deviceName(device) : id;
    fragment.append(
      makeTab({
        label,
        active: state.activeTab === id,
        onSelect: () => handlers.select(formatRoute({ kind: "device", id })),
        onClose: () => handlers.close(id),
      }),
    );
  }

  layout.tabs.replaceChildren(fragment);
}
