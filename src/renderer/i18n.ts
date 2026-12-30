import type { LanguageMode, ResolvedLang } from "../shared/types";

export type { ResolvedLang };

const LANG_STORAGE_KEY = "site_switcher_language_v1";
const MODES: LanguageMode[] = ["auto", "es-ES", "en-US", "zh-CN", "zh-TW", "ko-KR", "ru-RU", "vi-VN", "id-ID"];

export function loadLanguagePref(): LanguageMode {
  try {
    const raw = localStorage.getItem(LANG_STORAGE_KEY) as LanguageMode | null;
    if (raw && MODES.includes(raw)) return raw;
  } catch { /* ignore */ }
  return "auto";
}

export function saveLanguagePref(mode: LanguageMode): void {
  try { localStorage.setItem(LANG_STORAGE_KEY, mode); } catch { /* ignore */ }
}

export function resolveLang(pref?: LanguageMode): ResolvedLang {
  const mode = pref ?? loadLanguagePref();
  if (mode !== "auto") return mode;
  const nav = (typeof navigator !== "undefined" ? navigator.language : "es-ES") || "es-ES";
  const lower = nav.toLowerCase();
  if (lower.startsWith("es")) return "es-ES";
  if (/^zh-(?:tw|hk|mo|hant)\b/.test(lower)) return "zh-TW";
  if (lower.startsWith("zh")) return "zh-CN";
  if (lower.startsWith("ko")) return "ko-KR";
  if (lower.startsWith("ru")) return "ru-RU";
  if (lower.startsWith("vi")) return "vi-VN";
  if (lower.startsWith("id")) return "id-ID";
  return "en-US";
}
