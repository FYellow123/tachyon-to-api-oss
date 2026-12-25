// What went wrong, in the window's language (the Rust side words it the same way in
// src-tauri/src/problem.rs, for the tray's notifications and the log).

import type { Lang, Problem } from "../api";
import table from "./problems.json";

type Texts = { en: string; ja: string; zh: string };
const PROBLEMS: Record<string, Texts> = table.problems;
const CAUSES: Record<string, Texts> = table.causes;

const cjk = (lang: Lang) => lang === "ja" || lang === "zh";

function fill(template: string, args: Record<string, string>): string {
  return template.replace(/\{(\w+)\}/g, (whole, name: string) => (name in args ? args[name] : whole));
}

export function problemText(problem: Problem, lang: Lang): string {
  let text = one(problem, lang);
  for (const other of problem.also ?? []) text += (cjk(lang) ? "；" : "; ") + problemText(other, lang);
  return text;
}

function one(problem: Problem, lang: Lang): string {
  const texts = PROBLEMS[problem.key];
  const sentence = texts ? fill(texts[lang] ?? texts.en, problem.args ?? {}) : problem.key;
  const cause = problem.cause;
  if (!cause) return sentence;
  if (cause.type === "problem") {
    const inner = problemText(cause.problem, lang);
    return cjk(lang) ? `${sentence}：${inner}` : `${sentence}: ${inner}`;
  }
  const known = cause.kind ? CAUSES[cause.kind] : undefined;
  const why = known ? known[lang] ?? known.en : cause.text;
  if (!sentence) return why; // only the error: the sentence around it is the page's
  if (!known && lang === "ja") return `${sentence}（詳細：${why}）`;
  if (!known && lang === "zh") return `${sentence}（详情：${why}）`;
  return cjk(lang) ? `${sentence}（${why}）` : `${sentence} (${why})`;
}

/// What a command's rejection (or anything else that failed) is, as a Problem: the commands
/// reject with one; anything else is shown in its own words.
export function asProblem(error: unknown): Problem {
  if (typeof error === "object" && error !== null && typeof (error as Problem).key === "string") return error as Problem;
  const text = typeof error === "string" ? error : error instanceof Error ? error.message : JSON.stringify(error);
  return { key: "error", cause: { type: "error", text } };
}
