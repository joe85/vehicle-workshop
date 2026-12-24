import i18n from "i18next"
import { initReactI18next } from "react-i18next"
import en from "./locales/en.json"
import zhCN from "./locales/zh-CN.json"

export const LANGUAGE_STORAGE_KEY = "workshop.language"

export const supportedLanguages = [
  { code: "en", label: "English" },
  { code: "zh-CN", label: "简体中文" },
] as const

export type SupportedLanguage = (typeof supportedLanguages)[number]["code"]

function normalizeLanguage(lang?: string | null): SupportedLanguage {
  if (!lang) return "en"
  const lower = lang.toLowerCase()
  if (lower === "zh-cn" || lower.startsWith("zh")) return "zh-CN"
  return "en"
}

function detectInitialLanguage(): SupportedLanguage {
  try {
    const saved = localStorage.getItem(LANGUAGE_STORAGE_KEY)
    if (saved) return normalizeLanguage(saved)
  } catch {
    // Fall back to navigator language if localStorage is unavailable.
  }
  return normalizeLanguage(typeof navigator !== "undefined" ? navigator.language : "en")
}

const initialLanguage = detectInitialLanguage()

void i18n
  .use(initReactI18next)
  .init({
    resources: {
      en: { translation: en },
      "zh-CN": { translation: zhCN },
    },
    lng: initialLanguage,
    fallbackLng: "en",
    interpolation: {
      escapeValue: false,
    },
  })

document.documentElement.lang = initialLanguage

i18n.on("languageChanged", (lng) => {
  const normalized = normalizeLanguage(lng)
  document.documentElement.lang = normalized
  try {
    localStorage.setItem(LANGUAGE_STORAGE_KEY, normalized)
  } catch {
    // Ignore storage write failures.
  }
})

export default i18n
