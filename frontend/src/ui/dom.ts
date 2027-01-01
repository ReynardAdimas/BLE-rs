export type BadgeTone = "success" | "accent" | "warning" | "muted";

export function makeBadge(
  text: string,
  tone: BadgeTone,
  textClass = "text-[11px]",
): HTMLSpanElement {
  const tones: Record<BadgeTone, string> = {
    success: "border-success/30 bg-success/15 text-success",
    accent: "border-accent/30 bg-accent/15 text-accent",
    warning: "border-warning/30 bg-warning/15 text-warning",
    muted: "border-white/10 bg-white/5 text-ink-secondary",
  };
  const badge = document.createElement("span");
  badge.className = `inline-flex shrink-0 items-center rounded-full border px-2 py-0.5 ${textClass} font-medium ${tones[tone]}`;
  badge.textContent = text;
  return badge;
}

export function makeSpinner(small = false): HTMLSpanElement {
  const spinner = document.createElement("span");
  spinner.className = `inline-block shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent ${
    small ? "h-3 w-3" : "h-3.5 w-3.5"
  }`;
  spinner.setAttribute("aria-hidden", "true");
  return spinner;
}
