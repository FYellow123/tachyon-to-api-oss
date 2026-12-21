// Small formatting helpers shared by the pages.

import type { Lang } from "./api";

const LOCALES: Record<Lang, string> = { ja: "ja-JP", zh: "zh-CN", en: "en-US" };

export function locale(lang: Lang): string {
  return LOCALES[lang];
}

/// Tachyon's credits are yen: whole numbers, e.g. "22" for 22.076.
export function yen(lang: Lang, value: number): string {
  return new Intl.NumberFormat(locale(lang), { maximumFractionDigits: 0 }).format(value);
}

/// "Claude Code、OpenCode" / "Jira, Bitbucket and Backlog".
export function listText(lang: Lang, items: string[]): string {
  const joints = listJoints(lang, items.length);
  return items.map((item, i) => joints[i] + item).join("");
}

/// What goes before each of `count` items of a list (for lists of elements): "", "、", … /
/// "", ", ", " and ".
export function listJoints(lang: Lang, count: number): string[] {
  return Array.from({ length: count }, (_, i) => {
    if (i === 0) return "";
    if (lang !== "en") return "、";
    return i === count - 1 ? " and " : ", ";
  });
}

export function integer(lang: Lang, value: number): string {
  return new Intl.NumberFormat(locale(lang)).format(value);
}

/// A message capacity: "220 万字节" / "220 万バイト" / "2.2 MB".
export function capacityText(lang: Lang, bytes: number): string {
  if (lang === "en") return `${new Intl.NumberFormat("en-US", { maximumFractionDigits: 2 }).format(bytes / 1_000_000)} MB`;
  const man = new Intl.NumberFormat(locale(lang), { maximumFractionDigits: 1 }).format(bytes / 10_000);
  return lang === "ja" ? `${man} 万バイト` : `${man} 万字节`;
}

/// The context window the clients get for a capacity (catalog::window_for): 90% of it, in
/// tokens of bytes / 4, rounded down to thousands.
export function windowFor(bytes: number): number {
  return Math.floor((bytes * 0.9) / 4 / 1000) * 1000;
}

/// A window in tokens: "495K".
export function windowText(tokens: number): string {
  return `${Math.round(tokens / 1000)}K`;
}

/// A download size: "126 MB".
export function megabytes(bytes: number): string {
  return `${Math.round(bytes / 1_000_000)} MB`;
}

/// Seconds with one decimal, e.g. "12.3".
export function seconds(lang: Lang, ms: number): string {
  return new Intl.NumberFormat(locale(lang), { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(ms / 1000);
}

/// "2026-10-30T10:01:02.345+09:00" -> "10:01:02" (the record's own local time).
export function timeOf(started: string): string {
  return started.slice(11, 19);
}

/// A moment as the local time of day, "09:05".
export function clock(ms: number): string {
  const at = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(at.getHours())}:${pad(at.getMinutes())}`;
}

/// "2026-10-30T10:01:02.345+09:00" -> "2026-10-30".
export function dayOf(started: string): string {
  return started.slice(0, 10);
}

/// Today in local time, "2026-10-30".
export function today(): string {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}
