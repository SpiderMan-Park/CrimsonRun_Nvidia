import { createSignal } from "solid-js";
import type { Language } from "./types";
import { zhCN } from "./zh-CN";

export const DEFAULT_LANGUAGE: Language = "zh-CN";
export const [language, setLanguage] = createSignal<Language>(DEFAULT_LANGUAGE);
export type Message = keyof typeof zhCN;

export function translate(message: Message, values?: Readonly<Record<string, number | string>>): string {
  const text = language() === "zh-CN" ? zhCN[message] : message;
  if (!values) return text;
  return text.replace(/\{(\w+)\}/g, (placeholder, key: string) =>
    Object.hasOwn(values, key) ? String(values[key]) : placeholder,
  );
}

/** Displays a known message from the desktop backend in the selected language. */
export function translateBackend(text: string): string {
  return Object.hasOwn(zhCN, text) ? translate(text as Message) : text;
}
