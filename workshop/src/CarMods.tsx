import { useEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ImageOff, LoaderCircle, RotateCcw, Undo2 } from "lucide-react"
import { useTranslation } from "react-i18next"

export type ModSelection = Record<string, string>
export type WheelChoice = "own" | "stock"
const WHEELS_KEY = "__WHEELS__"
type ModOption = { key: string; modelName: string; label: string; linkedModels: string[]; hasAlpha?: boolean; selectableWrap?: boolean }
type ModCategory = { type: string; options: ModOption[] }
type ModCatalog = { categories: ModCategory[]; selected: ModSelection; wheels?: WheelChoice }

function cleanSelection(sel: ModSelection): ModSelection {
  const out: ModSelection = {}
  for (const [k, v] of Object.entries(sel)) {
    if (v) out[k] = v
  }
  return out
}

function sameSelection(a: ModSelection, b: ModSelection): boolean {
  const ca = cleanSelection(a)
  const cb = cleanSelection(b)
  const keysA = Object.keys(ca)
  const keysB = Object.keys(cb)
  if (keysA.length !== keysB.length) return false
  return keysA.every(k => ca[k] === cb[k])
}

const modRenderThreadsKey = "workshop.modRenderThreads"
export function readModRenderThreads(): number {
  const saved = Number(localStorage.getItem(modRenderThreadsKey))
  return Number.isInteger(saved) && saved >= 1 && saved <= 16 ? saved : 4
}

export function useMods(vehicle: string, busy: boolean, handlingSupported = true, modsOpen = false, queued?: ModSelection, queuedWheels?: WheelChoice) {
  const { t } = useTranslation()
  const [data, setData] = useState<ModCatalog>()
  const [draft, setDraft] = useState<ModSelection>({})
  const [wheelDraft, setWheelDraft] = useState<WheelChoice>("own")
  const [activeType, setActiveType] = useState("")
  const [error, setError] = useState("")
  const [attempt, retry] = useState(0)
  const [thumbRevision, setThumbRevision] = useState(0)
  const [renderingThumbs, setRenderingThumbs] = useState(false)
  const [thumbs, setThumbs] = useState<Record<string, string>>({})
  const [focusedExtra, setFocusedExtra] = useState<string | null>(null)
  const thumbUrls = useRef<string[]>([])

  useEffect(() => {
    let live = true
    setError("")
    for (const u of thumbUrls.current) URL.revokeObjectURL(u)
    thumbUrls.current = []
    setThumbs({})
    setRenderingThumbs(false)
    invoke<ModCatalog>("car_mods", { name: vehicle })
      .then(catalog => {
        if (!live) return
        setData(catalog)
        setDraft(queued ?? catalog.selected)
        setWheelDraft(queuedWheels ?? catalog.wheels ?? "own")
        setActiveType(prev => {
          if (prev === WHEELS_KEY && handlingSupported) return prev
          if (catalog.categories.some(c => c.type === prev)) return prev
          return catalog.categories[0]?.type ?? (handlingSupported ? WHEELS_KEY : "")
        })
      })
      .catch(e => {
        if (live) setError(String(e))
      })
    return () => {
      live = false
    }
  }, [vehicle, attempt])

  const catCount = data?.categories.length ?? 0
  useEffect(() => {
    if (!modsOpen || catCount === 0) return
    let live = true
    setRenderingThumbs(true)
    void invoke("render_mod_previews", { name: vehicle, threads: readModRenderThreads() })
      .catch(() => {})
      .finally(() => {
        if (!live) return
        setThumbRevision(r => r + 1)
        setRenderingThumbs(false)
      })
    return () => {
      live = false
      setRenderingThumbs(false)
      void invoke("cancel_mod_previews", { name: vehicle }).catch(() => {})
    }
  }, [vehicle, modsOpen, catCount])

  const categories = data?.categories ?? []
  const available = handlingSupported || categories.length > 0
  const saved = data?.selected ?? {}
  const savedWheels: WheelChoice = data?.wheels ?? "own"
  const wheelsDirty = !!data && handlingSupported && wheelDraft !== savedWheels
  const modsDirty = !!data && !sameSelection(draft, saved)
  const dirty = modsDirty || wheelsDirty
  const hasAnySelected = Object.values(draft).some(Boolean) || (handlingSupported && wheelDraft !== "own")
  const isWheelsTab = handlingSupported && (activeType === WHEELS_KEY || (categories.length === 0 && activeType === ""))
  const active = isWheelsTab ? undefined : (categories.find(c => c.type === activeType) ?? categories[0])

  useEffect(() => {
    if (!renderingThumbs) return
    const timer = window.setInterval(() => {
      setThumbRevision(r => r + 1)
    }, 450)
    return () => window.clearInterval(timer)
  }, [renderingThumbs])

  useEffect(() => {
    return () => {
      for (const u of thumbUrls.current) URL.revokeObjectURL(u)
      thumbUrls.current = []
    }
  }, [])

  useEffect(() => {
    if (!active) return
    let live = true
    for (const opt of active.options) {
      if (thumbs[opt.key]) continue
      void invoke<ArrayBuffer>("mod_preview_image", { name: vehicle, key: opt.key })
        .then(buf => {
          if (!live || !buf.byteLength) return
          const url = URL.createObjectURL(new Blob([buf], { type: "image/png" }))
          thumbUrls.current.push(url)
          setThumbs(prev => (prev[opt.key] ? prev : { ...prev, [opt.key]: url }))
        })
        .catch(() => {})
    }
    return () => {
      live = false
    }
  }, [vehicle, active?.type, thumbRevision])

  function categoryLabel(modType: string): string {
    return t(`mods.types.${modType}`, { defaultValue: modType.replace(/^VMT_/, "") })
  }

  function optionLabel(cat: ModCategory, sel: ModSelection): string {
    if (cat.type === "WORKSHOP_EXTRA") {
      const off = sel["WORKSHOP_EXTRA_OFF"]
      return off ? t("mods.extras.hidden", { list: off.split(",").filter(Boolean).join(", ") }) : t("mods.extras.allOn")
    }
    const key = sel[cat.type]
    if (!key) return t(cat.type === "WORKSHOP_LIVERY" ? "mods.none" : "mods.stock")
    const found = cat.options.find(o => o.key === key)
    const base = found ? found.label : key
    if (cat.type !== "WORKSHOP_LIVERY") return base
    const rawMode = sel["WORKSHOP_LIVERY_MODE"]
    const mode = rawMode === "fixed" || rawMode === "paintable" || rawMode === "selectable" ? rawMode : "auto"
    const modeText = t(`mods.liveryMode.${mode}`)
    const bg = mode === "fixed" && sel["WORKSHOP_LIVERY_BG"] ? ` ${sel["WORKSHOP_LIVERY_BG"].toUpperCase()}` : ""
    return `${base} · ${modeText}${bg}`
  }

  const isCategoryChanged = (modType: string): boolean => {
    if (modType === "WORKSHOP_EXTRA") {
      return (draft["WORKSHOP_EXTRA_OFF"] ?? "") !== (saved["WORKSHOP_EXTRA_OFF"] ?? "")
    }
    if ((draft[modType] ?? "") !== (saved[modType] ?? "")) return true
    if (modType !== "WORKSHOP_LIVERY") return false
    return (draft["WORKSHOP_LIVERY_MODE"] ?? "") !== (saved["WORKSHOP_LIVERY_MODE"] ?? "")
      || (draft["WORKSHOP_LIVERY_BG"] ?? "") !== (saved["WORKSHOP_LIVERY_BG"] ?? "")
  }

  const changedCategories = categories.filter(c => isCategoryChanged(c.type))
  const selectedOpt = active?.options.find(o => o.key === draft[active.type])

  const actions = data && (
    <>
      <button disabled={busy || !dirty} onClick={() => { setDraft(saved); setWheelDraft(savedWheels) }}>
        <Undo2 size={16} />
        {t("mods.reset")}
      </button>
      <button disabled={busy || !hasAnySelected} onClick={() => { setDraft({}); setWheelDraft("own") }}>
        <RotateCcw size={16} />
        {t("mods.restoreStock")}
      </button>
    </>
  )

  const editorView = error ? (
    <div className="plateAvailability" role="alert">
      <p>{error}</p>
      <button className="outline" onClick={() => retry(n => n + 1)}>
        {t("plate.retry")}
      </button>
      {active && active.type !== "WORKSHOP_EXTRA" && (
        <div className="modsPreview">
          {selectedOpt ? (
            <>
              <div className={"modsPreviewStage" + (!thumbs[selectedOpt.key] && renderingThumbs ? " isLoading" : "")}>
                {thumbs[selectedOpt.key] ? (
                  <img src={thumbs[selectedOpt.key]} alt={selectedOpt.label} />
                ) : renderingThumbs ? (
                  <div className="modsPreviewLoading">
                    <LoaderCircle className="spin" size={28} />
                    <span>{t("mods.renderingPreview")}</span>
                  </div>
                ) : (
                  <ImageOff size={28} />
                )}
              </div>
              <div className="modsPreviewMeta">
                <strong>{selectedOpt.label}</strong>
                <small>{selectedOpt.modelName}</small>
                {selectedOpt.linkedModels.length > 0 && (
                  <small>+ {selectedOpt.linkedModels.join(", ")}</small>
                )}
              </div>
            </>
          ) : (
            <div className="modsPreviewStock">
              <strong>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.none" : "mods.stock")}</strong>
              <p>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.noneHelp" : "mods.stockHelp")}</p>
            </div>
          )}
        </div>
      )}
    </div>
  ) : !data ? (
    <div className="plateAvailability" role="status">
      <LoaderCircle className="spin" />
      {active && active.type !== "WORKSHOP_EXTRA" && (
        <div className="modsPreview">
          {selectedOpt ? (
            <>
              <div className={"modsPreviewStage" + (!thumbs[selectedOpt.key] && renderingThumbs ? " isLoading" : "")}>
                {thumbs[selectedOpt.key] ? (
                  <img src={thumbs[selectedOpt.key]} alt={selectedOpt.label} />
                ) : renderingThumbs ? (
                  <div className="modsPreviewLoading">
                    <LoaderCircle className="spin" size={28} />
                    <span>{t("mods.renderingPreview")}</span>
                  </div>
                ) : (
                  <ImageOff size={28} />
                )}
              </div>
              <div className="modsPreviewMeta">
                <strong>{selectedOpt.label}</strong>
                <small>{selectedOpt.modelName}</small>
                {selectedOpt.linkedModels.length > 0 && (
                  <small>+ {selectedOpt.linkedModels.join(", ")}</small>
                )}
              </div>
            </>
          ) : (
            <div className="modsPreviewStock">
              <strong>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.none" : "mods.stock")}</strong>
              <p>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.noneHelp" : "mods.stockHelp")}</p>
            </div>
          )}
        </div>
      )}
    </div>
  ) : (
    <div className="modsBody">
      <div className="modsCategories" role="tablist" aria-label={t("mods.categories")}>
        {categories.map(cat => {
          const changed = isCategoryChanged(cat.type)
          const selected = cat.type === "WORKSHOP_EXTRA" ? !!draft["WORKSHOP_EXTRA_OFF"] : !!draft[cat.type]
          return (
            <button
              key={cat.type}
              role="tab"
              aria-selected={active?.type === cat.type}
              aria-pressed={active?.type === cat.type}
              onClick={() => setActiveType(cat.type)}
            >
              <span>{categoryLabel(cat.type)}</span>
              {selected && <small>{optionLabel(cat, draft)}</small>}
              {changed && <i />}
            </button>
          )
        })}
        {handlingSupported && (
          <button
            role="tab"
            aria-selected={isWheelsTab}
            aria-pressed={isWheelsTab}
            onClick={() => setActiveType(WHEELS_KEY)}
          >
            <span>{t("mods.wheels.title")}</span>
            {wheelDraft === "stock" && <small>{t("mods.wheels.stock")}</small>}
            {wheelsDirty && <i />}
          </button>
        )}
      </div>
      {isWheelsTab ? (
        <>
          <div className="modsOptions" role="radiogroup" aria-label={t("mods.wheels.title")}>
            {(["own", "stock"] as const).map(choice => (
              <label key={choice} className="donorOption modOption">
                <input
                  type="radio"
                  name="mod-__WHEELS__"
                  value={choice}
                  disabled={busy}
                  checked={wheelDraft === choice}
                  onChange={() => setWheelDraft(choice)}
                />
                <span className="donorName">
                  {t(`mods.wheels.${choice}`)}
                  <small>{t(`mods.wheels.${choice}Help`)}</small>
                </span>
              </label>
            ))}
          </div>
          <div className="modsPreview">
            <div className="modsPreviewStock">
              <strong>{t(`mods.wheels.${wheelDraft}`)}</strong>
              <p>{t(`mods.wheels.${wheelDraft}Help`)}</p>
            </div>
          </div>
        </>
      ) : active && active.type === "WORKSHOP_EXTRA" ? (
        (() => {
          const offSet = new Set((draft["WORKSHOP_EXTRA_OFF"] ?? "").split(",").filter(Boolean))
          const enabledCount = active.options.filter(o => !offSet.has(o.key)).length
          const previewKey = (focusedExtra && active.options.some(o => o.key === focusedExtra) ? focusedExtra : active.options[0]?.key) ?? null
          return (
            <>
              <div className="modsOptions" role="group" aria-label={categoryLabel(active.type)}>
                {active.options.map(opt => {
                  const checked = !offSet.has(opt.key)
                  return (
                    <label
                      key={opt.key}
                      className="donorOption modOption"
                      onMouseEnter={() => setFocusedExtra(opt.key)}
                    >
                      <input
                        type="checkbox"
                        disabled={busy}
                        checked={checked}
                        onFocus={() => setFocusedExtra(opt.key)}
                        onChange={() => {
                          setFocusedExtra(opt.key)
                          const nextSet = new Set(offSet)
                          if (checked) {
                            nextSet.add(opt.key)
                          } else {
                            nextSet.delete(opt.key)
                          }
                          const next = { ...draft }
                          if (nextSet.size > 0) {
                            next["WORKSHOP_EXTRA_OFF"] = Array.from(nextSet).sort().join(",")
                          } else {
                            delete next["WORKSHOP_EXTRA_OFF"]
                          }
                          setDraft(next)
                        }}
                      />
                      <span className={"modThumb" + (!thumbs[opt.key] && renderingThumbs ? " isLoading" : "")}>
                        {thumbs[opt.key] ? (
                          <img src={thumbs[opt.key]} alt="" />
                        ) : renderingThumbs ? (
                          <LoaderCircle className="spin" size={18} />
                        ) : null}
                      </span>
                      <span className="donorName">{opt.label}</span>
                    </label>
                  )
                })}
              </div>
              <div className="modsPreview">
                {previewKey ? (
                  <>
                    <div className={"modsPreviewStage" + (!thumbs[previewKey] && renderingThumbs ? " isLoading" : "")}>
                      {thumbs[previewKey] ? (
                        <img src={thumbs[previewKey]} alt={previewKey} />
                      ) : renderingThumbs ? (
                        <div className="modsPreviewLoading">
                          <LoaderCircle className="spin" size={28} />
                          <span>{t("mods.renderingPreview")}</span>
                        </div>
                      ) : (
                        <ImageOff size={28} />
                      )}
                    </div>
                    <div className="modsPreviewMeta">
                      <strong>{previewKey}</strong>
                      <small>{t("mods.extras.summary", { enabled: enabledCount, total: active.options.length })}</small>
                    </div>
                  </>
                ) : (
                  <div className="modsPreviewStock">
                    <strong>{t("mods.extras.summary", { enabled: enabledCount, total: active.options.length })}</strong>
                    <p>{t("mods.extras.help")}</p>
                  </div>
                )}
              </div>
            </>
          )
        })()
      ) : active && (
        <div className="modsOptions" role="radiogroup" aria-label={categoryLabel(active.type)}>
          {active.type === "WORKSHOP_LIVERY" && draft[active.type] && (
            <div className="donorOption modOption" style={{ flexDirection: "column", alignItems: "stretch", gap: "6px" }}>
              <span className="donorName">
                {t("mods.liveryMode.title")}
                <small>{t("mods.liveryMode.help")}</small>
              </span>
              <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
                {(["", "fixed", "paintable", "selectable"] as const).filter(mode =>
                  mode !== "selectable" || selectedOpt?.selectableWrap
                ).map(mode => (
                  <label key={mode || "auto"} style={{ display: "inline-flex", alignItems: "center", gap: "4px", cursor: busy ? "default" : "pointer", fontSize: "12px" }}>
                    <input
                      type="radio"
                      name="mod-WORKSHOP_LIVERY_MODE"
                      value={mode}
                      disabled={busy}
                      checked={(draft["WORKSHOP_LIVERY_MODE"] ?? "") === mode}
                      onChange={() => {
                        const next = { ...draft }
                        if (mode) {
                          next["WORKSHOP_LIVERY_MODE"] = mode
                        } else {
                          delete next["WORKSHOP_LIVERY_MODE"]
                        }
                        setDraft(next)
                      }}
                    />
                    <span>{t(`mods.liveryMode.${mode || "auto"}`)}</span>
                  </label>
                ))}
              </div>
              {!draft["WORKSHOP_LIVERY_MODE"] && selectedOpt?.selectableWrap && <small>{t("mods.liveryMode.autoWrapHelp")}</small>}
              {draft["WORKSHOP_LIVERY_MODE"] === "selectable" && <small>{t("mods.liveryMode.selectableHelp")}</small>}
              {draft["WORKSHOP_LIVERY_MODE"] === "fixed" && selectedOpt?.hasAlpha && (
                <div style={{ display: "flex", alignItems: "center", gap: "8px", marginTop: "4px", paddingTop: "6px", borderTop: "1px solid var(--border, rgba(255,255,255,0.08))" }}>
                  <span style={{ fontSize: "12px", color: "var(--muted)" }}>{t("mods.liveryBg.title")}</span>
                  <input
                    type="color"
                    aria-label={t("mods.liveryBg.title")}
                    disabled={busy}
                    value={draft["WORKSHOP_LIVERY_BG"] || "#ffffff"}
                    onChange={e => setDraft({ ...draft, WORKSHOP_LIVERY_BG: e.target.value })}
                    style={{ width: "28px", height: "22px", padding: 0, border: "1px solid var(--border, rgba(255,255,255,0.2))", borderRadius: "4px", background: "transparent", cursor: busy ? "default" : "pointer" }}
                  />
                  <code style={{ fontSize: "11px" }}>{(draft["WORKSHOP_LIVERY_BG"] || "#ffffff").toUpperCase()}</code>
                </div>
              )}
            </div>
          )}
          <label className="donorOption modOption">
            <input
              type="radio"
              name={`mod-${active.type}`}
              value=""
              disabled={busy}
              checked={!draft[active.type]}
              onChange={() => {
                const next = { ...draft }
                delete next[active.type]
                if (active.type === "WORKSHOP_LIVERY") delete next.WORKSHOP_LIVERY_MODE
                setDraft(next)
              }}
            />
            <span className="donorName">
              {t(active.type === "WORKSHOP_LIVERY" ? "mods.none" : "mods.stock")}
              <small>{t(active.type === "WORKSHOP_LIVERY" ? "mods.noneHelp" : "mods.stockHelp")}</small>
            </span>
          </label>
          {active.options.map(opt => (
            <label key={opt.key} className="donorOption modOption">
              <input
                type="radio"
                name={`mod-${active.type}`}
                value={opt.key}
                disabled={busy}
                checked={draft[active.type] === opt.key}
                onChange={() => {
                  const next = { ...draft, [active.type]: opt.key }
                  if (active.type === "WORKSHOP_LIVERY" && !opt.selectableWrap && next.WORKSHOP_LIVERY_MODE === "selectable") {
                    delete next.WORKSHOP_LIVERY_MODE
                  }
                  setDraft(next)
                }}
              />
              <span className={"modThumb" + (!thumbs[opt.key] && renderingThumbs ? " isLoading" : "")}>
                {thumbs[opt.key] ? (
                  <img src={thumbs[opt.key]} alt="" />
                ) : renderingThumbs ? (
                  <LoaderCircle className="spin" size={18} />
                ) : null}
              </span>
              <span className="donorName">
                {opt.label}
                {(opt.label !== opt.modelName || opt.linkedModels.length > 0) && (
                  <small>
                    {opt.modelName}
                    {opt.linkedModels.length > 0 ? ` + ${opt.linkedModels.join(", ")}` : ""}
                  </small>
                )}
              </span>
            </label>
          ))}
        </div>
      )}
      {active && active.type !== "WORKSHOP_EXTRA" && (
        <div className="modsPreview">
          {selectedOpt ? (
            <>
              <div className={"modsPreviewStage" + (!thumbs[selectedOpt.key] && renderingThumbs ? " isLoading" : "")}>
                {thumbs[selectedOpt.key] ? (
                  <img src={thumbs[selectedOpt.key]} alt={selectedOpt.label} />
                ) : renderingThumbs ? (
                  <div className="modsPreviewLoading">
                    <LoaderCircle className="spin" size={28} />
                    <span>{t("mods.renderingPreview")}</span>
                  </div>
                ) : (
                  <ImageOff size={28} />
                )}
              </div>
              <div className="modsPreviewMeta">
                <strong>{selectedOpt.label}</strong>
                <small>{selectedOpt.modelName}</small>
                {selectedOpt.linkedModels.length > 0 && (
                  <small>+ {selectedOpt.linkedModels.join(", ")}</small>
                )}
              </div>
            </>
          ) : (
            <div className="modsPreviewStock">
              <strong>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.none" : "mods.stock")}</strong>
              <p>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.noneHelp" : "mods.stockHelp")}</p>
            </div>
          )}
        </div>
      )}
    </div>
  )

  const reviewItems = [
    ...changedCategories.map(cat => ({
      type: cat.type,
      category: categoryLabel(cat.type),
      from: optionLabel(cat, saved),
      to: optionLabel(cat, draft),
    })),
    ...(wheelsDirty ? [{
      type: WHEELS_KEY,
      category: t("mods.wheels.title"),
      from: t(`mods.wheels.${savedWheels}`),
      to: t(`mods.wheels.${wheelDraft}`),
    }] : []),
  ]

  return {
    available,
    dirty,
    changeCount: changedCategories.length + Number(wheelsDirty),
    editorView,
    actions,
    reviewItems,
    selectCategory: setActiveType,
    change: modsDirty ? cleanSelection(draft) : undefined,
    wheelChange: wheelsDirty ? wheelDraft : undefined,
  }
}
