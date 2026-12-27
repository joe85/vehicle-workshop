import i18n from "i18next"
import { initReactI18next } from "react-i18next"
import en from "./locales/en.json"
import esCO from "./locales/es-CO.json"
import ptBR from "./locales/pt-BR.json"
import zhCN from "./locales/zh-CN.json"

export const LANGUAGE_STORAGE_KEY = "workshop.language"

export const supportedLanguages = [
  { code: "en", label: "English" },
  { code: "es-CO", label: "Español (Colombia)" },
  { code: "pt-BR", label: "Português (Brasil)" },
  { code: "zh-CN", label: "简体中文" },
] as const

export type SupportedLanguage = (typeof supportedLanguages)[number]["code"]

function normalizeLanguage(lang?: string | null): SupportedLanguage {
  const base = lang?.toLowerCase().split(/[-_]/, 1)[0]
  return supportedLanguages.find(({ code }) => code.split("-")[0] === base)?.code ?? "en"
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
      "es-CO": { translation: esCO },
      "pt-BR": { translation: ptBR },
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
