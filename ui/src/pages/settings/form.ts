// Shared by the settings page and its parts.

import type { Settings } from "../../api";

/// Changes one section of the form; the other sections stay as they are.
export type Update = <K extends keyof Settings>(section: K, change: Partial<Settings[K]>) => void;

/// For the parts of the page that edit sections of the form.
export type SectionProps = { form: Settings; update: Update };

/// NumberInput reports "" while the field is empty.
export function num(value: number | string): number {
  return typeof value === "number" ? value : Number(value) || 0;
}
