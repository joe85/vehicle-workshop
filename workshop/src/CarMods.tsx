import { useEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ImageOff, LoaderCircle, RotateCcw, Undo2 } from "lucide-react"
import { useTranslation } from "react-i18next"

export type ModSelection = Record<string, string>
export type WheelChoice = "own" | "stock"
const WHEELS_KEY = "__WHEELS__"
type ModOption = { key: string; modelName: string; label: string; linkedModels: string[] }
type ModCategory = { type: string; options: ModOption[] }
type ModCatalog = { categories: ModCategory[]; selected: ModSelection; missing?: string[]; wheels?: WheelChoice }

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

  function noLivery(modType: string, key?: string): boolean {
    return modType === "WORKSHOP_LIVERY" && key === "none"
  }

  function optionLabel(cat: ModCategory, key?: string): string {
    if (!key) return t("mods.stock")
    if (noLivery(cat.type, key)) return t("mods.none")
    const found = cat.options.find(o => o.key === key)
    return found ? found.label : key
  }

  const changedCategories = categories.filter(c => (draft[c.type] ?? "") !== (saved[c.type] ?? ""))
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
      {active && (
        <div className="modsPreview">
          {selectedOpt && active && noLivery(active.type, selectedOpt.key) ? (
            <div className="modsPreviewStock">
              <strong>{t("mods.none")}</strong>
              <p>{t("mods.noneHelp")}</p>
            </div>
          ) : selectedOpt ? (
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
              <strong>{t("mods.stock")}</strong>
              <p>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.stockLiveryHelp" : "mods.stockHelp")}</p>
            </div>
          )}
        </div>
      )}
    </div>
  ) : !data ? (
    <div className="plateAvailability" role="status">
      <LoaderCircle className="spin" />
      {active && (
        <div className="modsPreview">
          {selectedOpt && active && noLivery(active.type, selectedOpt.key) ? (
            <div className="modsPreviewStock">
              <strong>{t("mods.none")}</strong>
              <p>{t("mods.noneHelp")}</p>
            </div>
          ) : selectedOpt ? (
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
              <strong>{t("mods.stock")}</strong>
              <p>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.stockLiveryHelp" : "mods.stockHelp")}</p>
            </div>
          )}
        </div>
      )}
    </div>
  ) : (
    <>
    {!!data.missing?.length && (
      <div className="plateAvailability" role="status">
        <p>{t("mods.missing", { count: data.missing.length })}</p>
      </div>
    )}
    <div className="modsBody">
      <div className="modsCategories" role="tablist" aria-label={t("mods.categories")}>
        {categories.map(cat => {
          const changed = (draft[cat.type] ?? "") !== (saved[cat.type] ?? "")
          const selected = !!draft[cat.type]
          return (
            <button
              key={cat.type}
              role="tab"
              aria-selected={active?.type === cat.type}
              aria-pressed={active?.type === cat.type}
              onClick={() => setActiveType(cat.type)}
            >
              <span>{categoryLabel(cat.type)}</span>
              {selected && <small>{optionLabel(cat, draft[cat.type])}</small>}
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
      ) : active && (
        <div className="modsOptions" role="radiogroup" aria-label={categoryLabel(active.type)}>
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
                setDraft(next)
              }}
            />
            <span className="donorName">
              {t("mods.stock")}
              <small>{t(active.type === "WORKSHOP_LIVERY" ? "mods.stockLiveryHelp" : "mods.stockHelp")}</small>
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
                onChange={() => setDraft({ ...draft, [active.type]: opt.key })}
              />
              <span className={"modThumb" + (!thumbs[opt.key] && renderingThumbs ? " isLoading" : "")}>
                {thumbs[opt.key] ? (
                  <img src={thumbs[opt.key]} alt="" />
                ) : renderingThumbs ? (
                  <LoaderCircle className="spin" size={18} />
                ) : null}
              </span>
              <span className="donorName">
                {optionLabel(active, opt.key)}
                {noLivery(active.type, opt.key) && <small>{t("mods.noneHelp")}</small>}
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
      {active && (
        <div className="modsPreview">
          {selectedOpt && active && noLivery(active.type, selectedOpt.key) ? (
            <div className="modsPreviewStock">
              <strong>{t("mods.none")}</strong>
              <p>{t("mods.noneHelp")}</p>
            </div>
          ) : selectedOpt ? (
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
              <strong>{t("mods.stock")}</strong>
              <p>{t(active?.type === "WORKSHOP_LIVERY" ? "mods.stockLiveryHelp" : "mods.stockHelp")}</p>
            </div>
          )}
        </div>
      )}
    </div>
    </>
  )

  const reviewItems = [
    ...changedCategories.map(cat => ({
      type: cat.type,
      category: categoryLabel(cat.type),
      from: optionLabel(cat, saved[cat.type]),
      to: optionLabel(cat, draft[cat.type]),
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
