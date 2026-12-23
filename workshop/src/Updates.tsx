import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ArrowRight, Check, Download, LoaderCircle, RefreshCw } from "lucide-react"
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

function checkedAt(time?:number) {
  if(!time) return "Never"
  const date = new Date(time)
  const day = date.toDateString()===new Date().toDateString() ? "Today" : date.toLocaleDateString()
  return day+", "+date.toLocaleTimeString(undefined,{hour:"numeric",minute:"2-digit"})
}

// Keep release text inert. Display the dedicated changelog when available,
// otherwise show the entire release description, including older releases.
function Changelog({notes}:{notes:string}) {
  const sections = notes.split(/^#{1,3} +(?:what['’]s new|changelog)[ \t]*\r?$/im)
  const changes = sections[1]?.split(/^#{1,3} +/m,1)[0].trim()
  const text = (changes || notes.trim())
    .replace(/!?\[([^\]]+)\]\([^)]+\)/g,"$1").replace(/\*\*|\x60/g,"")
  if(!text) return <p>No release notes were provided.</p>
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
    void run("Updating Workshop…",async()=>{
      setInstalling(true)
      await invoke("install_update",{version:available.version,digest:available.digest})
    },message=>{
      setInstallError(message)
      if(message)setInstalling(false)
    })
  }
  return <article className="updates">
    <h3>Updates</h3>
    <div className="updateStatus" role="status">
      {checking ? <LoaderCircle className="spin"/> : error ? null : available ? <Download/> :
        result ? <Check className="updateCheck"/> : null}
      <div>{checking ? "Checking for updates…" : error ? "Couldn’t check for updates" :
        available ? "Update available: v"+available.version : result ? "You’re on the latest version" : "Check GitHub for a newer version of Vehicle Workshop."}
        <small>Installed version: <span>{installedVersion}</span></small>
        <small>Last checked: {checkedAt(result?.time)}</small>
      </div>
    </div>
    {error&&<div role="alert">{error}</div>}
    <div className="updateButtons">
      <button className="outline" disabled={busy||checking} onClick={check}>
        <RefreshCw size={17} className={checking?"spin":""}/>{checking?"Checking…":"Check For Updates"}
      </button>
      {available&&<button className="setupPrimary" disabled={busy||queued}
        onClick={()=>setReviewing(true)}>Install</button>}
    </div>
    {available&&queued&&<small>Wait for the queue to finish before installing.</small>}
    {available&&<dialog className="updateDialog" ref={dialog} aria-labelledby="updateTitle" onClose={()=>setReviewing(false)}
      onCancel={e=>{if(installing)e.preventDefault()}}>
      <h2 id="updateTitle">Install update</h2>
      <div className="versionChange">{installedVersion}<ArrowRight size={18}/>v{available.version}</div>
      <h3 id="changesTitle">What’s new</h3>
      <div className="changelog" role="region" aria-labelledby="changesTitle" tabIndex={0}>
        <Changelog notes={available.notes}/>
      </div>
      <div className="updateConfirm">
        {installError&&<div role="alert">{installError}</div>}
        <p role="status">{installing?"Downloading and verifying the update…":
          busy||queued?"Wait for current tasks to finish before updating.":
          "Vehicle Workshop will restart to complete the update. Back up your game saves before continuing."}</p>
        <div className="updateButtons">
          <button className="outline" disabled={installing} onClick={()=>dialog.current?.close()}>Cancel</button>
          <button className="setupPrimary" disabled={busy||queued||installing} onClick={install}>
            {installing?<><LoaderCircle className="spin" size={17}/>Updating…</>:"Continue"}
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
    void run("Upgrading VISE…",async()=>{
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
    <h3>Runner and VISE</h3>
    <p role="status">
      {!folder?"Runner folder needed":!detected?"VISE or vise-vfs unavailable":
       !current?"VISE detected. Workshop couldn’t verify its version. Use the official VISE installer to update this copy.":
       installing?"Downloading and verifying VISE…":
       checking?"Checking for VISE updates…":
       available?"VISE v"+available.version+" is available.":
       available===null?"VISE is up to date.":"Couldn’t check for VISE updates."}
      {detected&&current&&<small>Installed version: <span>v{current}</span></small>}
      {available&&!installing&&<small>{queued?"Wait for the queue to finish before upgrading.":"Close GTA VI before upgrading. Your current menu selection will be kept."}</small>}
    </p>
    {folder&&<code>{folder}</code>}
    {error&&<p role="alert">{error}</p>}
    <div className="updateButtons">
      <button className="outline" disabled={busy} onClick={openSetup}>Open setup</button>
      {detected&&current&&<button className="outline" disabled={busy||checking}
        onClick={()=>retry(n=>n+1)}><RefreshCw size={17} className={checking?"spin":""}/>Check for VISE updates</button>}
      {available&&<button className="setupPrimary" disabled={busy||checking||queued}
        onClick={upgrade}><Download size={17}/>Upgrade to v{available.version}</button>}
    </div>
  </article>
}
