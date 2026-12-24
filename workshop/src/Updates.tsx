import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ArrowRight, Check, Download, LoaderCircle, RefreshCw } from "lucide-react"
import type { TFunction } from "i18next"
import { useTranslation } from "react-i18next"
import { version } from "../src-tauri/tauri.conf.json"

export const installedVersion = "v" + version
const cacheKey = "workshop.updates." + version

type Update = {version:string; digest:string; notes:string}
type CheckResult = {time:number; update:Update|null}
type Props = {
  updates:ReturnType<typeof useUpdates>
  busy:boolean
  queued:boolean
  run:(label:string, action:()=>Promise<void>, report:(message:string)=>void)=>Promise<void>
}

function lastResult():CheckResult|undefined {
  try {
    const result = JSON.parse(localStorage.getItem(cacheKey) ?? "null")
    const update = result?.update
    if(Number.isFinite(result?.time) && (update===null ||
      (typeof update?.version==="string" && typeof update.notes==="string" && typeof update.digest==="string"))) return result
  } catch { /* A fresh check still works if storage is unavailable. */ }
}

function checkedAt(time:number|undefined, language:string, t:TFunction) {
  if(!time) return t("updates.never")
  const date = new Date(time)
  const day = date.toDateString()===new Date().toDateString() ? t("updates.today") : date.toLocaleDateString(language)
  return day+", "+date.toLocaleTimeString(language,{hour:"numeric",minute:"2-digit"})
}

// Keep release text inert. Display the dedicated changelog when available,
// otherwise show the entire release description, including older releases.
function Changelog({notes}:{notes:string}) {
  const { t } = useTranslation()
  const sections = notes.split(/^#{1,3} +(?:what['’]s new|changelog)[ \t]*\r?$/im)
  const changes = sections[1]?.split(/^#{1,3} +/m,1)[0].trim()
  const text = (changes || notes.trim())
    .replace(/!?\[([^\]]+)\]\([^)]+\)/g,"$1").replace(/\*\*|\x60/g,"")
  if(!text) return <p>{t("updates.noNotes")}</p>
  return <>{text.split(/\r?\n/).map((line,i)=>{
    const value = line.trim()
    if(/^[-*+]\s/.test(value)) return <div className="changeItem" key={i}>{value.slice(2)}</div>
    if(/^#{1,6} /.test(value)) return <h4 key={i}>{value.replace(/^#+ /,"")}</h4>
    return value && <p key={i}>{value.replace(/^> ?/,"")}</p>
  })}</>
}

export function useUpdates() {
  const [result,setResult] = useState(lastResult)
  const [checking,setChecking] = useState(true)
  const inFlight = useRef(false)
  const [error,setError] = useState("")
  const [reviewing,setReviewing] = useState(false)
  const available = checking||error ? null : result?.update
  const check = useCallback(async()=>{
    if(inFlight.current)return
    inFlight.current=true
    setChecking(true)
    setError("")
    try {
      const update = await invoke<Update|null>("check_update")
      const checked = {time:Date.now(),update}
      setResult(checked)
      try {localStorage.setItem(cacheKey,JSON.stringify(checked))}catch{}
    }catch(e){setError(String(e))}
    finally{inFlight.current=false;setChecking(false)}
  },[])
  useEffect(()=>{void check()},[check])
  return {result,checking,error,available,check,reviewing,setReviewing}
}

export function Updates({updates,busy,queued,run}:Props) {
  const { t, i18n } = useTranslation()
  const {result,checking,error,available,check,reviewing,setReviewing} = updates
  const [installing,setInstalling] = useState(false)
  const [installError,setInstallError] = useState("")
  const dialog = useRef<HTMLDialogElement>(null)
  useLayoutEffect(()=>{
    if(reviewing && available) {
      setInstallError("")
      dialog.current?.showModal()
      dialog.current?.querySelector(".changelog")?.scrollTo(0,0)
    }
  },[reviewing,available])
  function install(){
    if(!available || queued || busy || installing)return
    void run(t("updates.updating"),async()=>{
      setInstalling(true)
      await invoke("install_update",{version:available.version,digest:available.digest})
    },message=>{
      setInstallError(message)
      if(message)setInstalling(false)
    })
  }
  return <article className="updates">
    <h3>{t("updates.title")}</h3>
    <div className="updateStatus" role="status">
      {checking ? <LoaderCircle className="spin"/> : error ? null : available ? <Download/> :
        result ? <Check className="updateCheck"/> : null}
      <div>{checking ? t("updates.checking") : error ? t("updates.error") :
        available ? t("updates.available", { version: available.version }) : result ? t("updates.latest") : t("updates.prompt")}
        <small>{t("updates.installedVersion")} <span>{installedVersion}</span></small>
        <small>{t("updates.lastChecked", { time: checkedAt(result?.time, i18n.language, t) })}</small>
      </div>
    </div>
    {error&&<div role="alert">{error}</div>}
    <div className="updateButtons">
      <button className="outline" disabled={busy||checking} onClick={check}>
        <RefreshCw size={17} className={checking?"spin":""}/>{checking?t("updates.checkShort"):t("updates.checkButton")}
      </button>
      {available&&<button className="setupPrimary" disabled={busy||queued}
        onClick={()=>setReviewing(true)}>{t("common.install")}</button>}
    </div>
    {available&&queued&&<small>{t("updates.waitQueue")}</small>}
    {available&&<dialog className="updateDialog" ref={dialog} aria-labelledby="updateTitle" onClose={()=>setReviewing(false)}
      onCancel={e=>{if(installing)e.preventDefault()}}>
      <h2 id="updateTitle">{t("updates.dialogTitle")}</h2>
      <div className="versionChange">{installedVersion}<ArrowRight size={18}/>v{available.version}</div>
      <h3 id="changesTitle">{t("updates.whatsNew")}</h3>
      <div className="changelog" role="region" aria-labelledby="changesTitle" tabIndex={0}>
        <Changelog notes={available.notes}/>
      </div>
      <div className="updateConfirm">
        {installError&&<div role="alert">{installError}</div>}
        <p role="status">{installing?t("updates.downloading"):
          busy||queued?t("updates.waitTasks"):
          t("updates.restartNote")}</p>
        <div className="updateButtons">
          <button className="outline" disabled={installing} onClick={()=>dialog.current?.close()}>{t("common.cancel")}</button>
          <button className="setupPrimary" disabled={busy||queued||installing} onClick={install}>
            {installing?<><LoaderCircle className="spin" size={17}/>{t("updates.updatingShort")}</>:t("common.continue")}
          </button>
        </div>
      </div>
    </dialog>}
  </article>
}

type ViseRelease = {version:string; digest:string}
type ViseProps = Pick<Props,"busy"|"queued"|"run"> & {
  folder?:string|null
  detected:boolean
  current?:string|null
  refresh:()=>Promise<unknown>
  openSetup:()=>void
}

export function ViseUpdates({folder,detected,current,busy,queued,run,refresh,openSetup}:ViseProps){
  const { t } = useTranslation()
  const [available,setAvailable]=useState<ViseRelease|null>()
  const [checking,setChecking]=useState(false)
  const [error,setError]=useState("")
  const [installing,setInstalling]=useState(false)
  const [attempt,retry]=useState(0)
  useEffect(()=>{
    if(!detected||!current)return
    let active=true
    setChecking(true)
    setAvailable(undefined)
    setError("")
    invoke<ViseRelease|null>("check_vise_update",{current})
      .then(result=>{if(active)setAvailable(result)})
      .catch(e=>{if(active)setError(String(e))})
      .finally(()=>{if(active)setChecking(false)})
    return ()=>{active=false}
  },[current,detected,attempt])

  function upgrade(){
    if(!available||!folder||!current)return
    void run(t("settings.runner.upgrading"),async()=>{
      setInstalling(true)
      try{
        await invoke("install_vise",{folder,upgrade:{current,...available}})
      }finally{
        setInstalling(false)
        await refresh()
      }
    },setError)
  }

  return <article className="updates">
    <h3>{t("settings.runner.title")}</h3>
    <p role="status">
      {!folder?t("settings.runner.needed"):!detected?t("settings.runner.vfsUnavailable"):
       !current?t("settings.runner.unverified"):
       installing?t("settings.runner.downloading"):
       checking?t("settings.runner.checking"):
       available?t("settings.runner.available", { version: available.version }):
       available===null?t("settings.runner.upToDate"):t("settings.runner.checkFailed")}
      {detected&&current&&<small>{t("updates.installedVersion")} <span>v{current}</span></small>}
      {available&&!installing&&<small>{queued?t("settings.runner.waitQueue"):t("settings.runner.closeGame")}</small>}
    </p>
    {folder&&<code>{folder}</code>}
    {error&&<p role="alert">{error}</p>}
    <div className="updateButtons">
      <button className="outline" disabled={busy} onClick={openSetup}>{t("settings.runner.openSetup")}</button>
      {detected&&current&&<button className="outline" disabled={busy||checking}
        onClick={()=>retry(n=>n+1)}><RefreshCw size={17} className={checking?"spin":""}/>{t("settings.runner.checkButton")}</button>}
      {available&&<button className="setupPrimary" disabled={busy||checking||queued}
        onClick={upgrade}><Download size={17}/>{t("settings.runner.upgradeButton", { version: available.version })}</button>}
    </div>
  </article>
}
