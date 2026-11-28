import { signal } from "@preact/signals";
import zh from "./locales/zh-CN.json";
import ja from "./locales/ja.json";
import fr from "./locales/fr.json";
import es from "./locales/es.json";

export type Language = "en" | "zh-CN" | "ja" | "fr" | "es";
const dictionaries: Record<Exclude<Language, "en">, Record<string, string>> = { "zh-CN": zh, ja, fr, es };
const storageKey = "camel.interface-language";

function languageOf(value: string): Language {
  const code = value.toLowerCase();
  if (code.startsWith("zh")) return "zh-CN";
  if (code.startsWith("ja")) return "ja";
  if (code.startsWith("fr")) return "fr";
  if (code.startsWith("es")) return "es";
  return "en";
}

function initialLanguage(): Language {
  try {
    return languageOf(localStorage.getItem(storageKey) ?? navigator.language);
  } catch {
    return languageOf(navigator.language);
  }
}

export const language = signal<Language>(initialLanguage());
document.documentElement.lang = language.value;

export function setLanguage(value: Language): void {
  language.value = value;
  document.documentElement.lang = value;
  try {
    localStorage.setItem(storageKey, value);
  } catch {
    // A storage restriction only prevents saving the language for next time.
  }
}

export function t(message: string): string {
  const selected = language.value;
  return selected === "en" ? message : dictionaries[selected][message] ?? message;
}
