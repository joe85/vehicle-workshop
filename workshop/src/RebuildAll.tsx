import { useRef, useState } from "react"
import { RefreshCw } from "lucide-react"
import { useTranslation } from "react-i18next"
import { maxRebuildThreads, rebuildAll, rebuildPlan, type Batch, type RebuildProgress, type Scan } from "./rebuild"

const threadKey="workshop.rebuildThreads"
function readThreads(){
  try{
    const n=Number(localStorage.getItem(threadKey))
    if(Number.isInteger(n)&&n>=1&&n<=maxRebuildThreads)return n
  }catch{ /* Storage may be unavailable. */ }
  return navigator.hardwareConcurrency===1?1:2
}

type Props = {
  data?:Scan
  busy:boolean
  queued:boolean
  run:(label:string,action:()=>Promise<void>)=>Promise<void>
  refresh:()=>Promise<Scan>
  convert:(root:string,name:string,rebuildId:string)=>Promise<void>
  install:(root:string,names:string[],progress:(text:string)=>void,rebuildId:string)=>Promise<Batch>
  discard:(rebuildId:string)=>void
  stages:Record<string,string>
}

export function RebuildAll({data,busy,queued,run,refresh,convert,install,discard,stages}:Props) {
  const { t } = useTranslation()
  const dialog=useRef<HTMLDialogElement>(null)
  const rebuildId=useRef("")
  const [plan,setPlan]=useState<ReturnType<typeof rebuildPlan>>()
  const [result,setResult]=useState<Awaited<ReturnType<typeof rebuildAll>>>()
  const [threads,setThreads]=useState(readThreads)
  const [progress,setProgress]=useState<RebuildProgress>()
  const [installing,setInstalling]=useState(false)
  const [installStage,setInstallStage]=useState("")
  const stop=useRef(false)
  const [stopping,setStopping]=useState(false)
  const total=plan?.names.length??0
  const blocked=!data?.online||!data.packaging?t("rebuildAll.blockedFolders"):
    queued?t("rebuildAll.blockedQueue"):
    !data.cars.some(c=>c.installed)?t("rebuildAll.blockedEmpty"):""

  function review(){
    void run(t("rebuildAll.checkingVehicles"),async()=>{
      const current=await refresh()
      if(!current.online||!current.packaging)throw new Error(t("rebuildAll.foldersError"))
      setPlan(rebuildPlan(current))
      rebuildId.current=crypto.randomUUID()
      setResult(undefined)
      setStopping(false)
      stop.current=false
      dialog.current?.showModal()
    })
  }
  function start(){
    if(!plan||blocked||busy||!total)return
    // After a problem such as an open game, only install what is already converted.
    const prior=result
    const names=prior?.converted??[]
    void run(t("rebuildAll.rebuilding"),async()=>{
      setResult(undefined)
      setInstallStage("")
      setInstalling(names.length>0)
      setProgress(names.length?undefined:{processed:0,active:[]})
      const next=await rebuildAll(names.length?{...plan,names}:plan,{
        scan:refresh,
        threads,
        progress:setProgress,
        convert:(root,name)=>convert(root,name,rebuildId.current),
        install:async(root,names)=>{
          setInstalling(true)
          setProgress(undefined)
          return install(root,names,setInstallStage,rebuildId.current)
        },
        stopped:()=>stop.current,
      },names)
      setResult(prior?{...next,installed:prior.installed+next.installed,failed:[...prior.failed,...next.failed],
        remaining:prior.remaining-names.length+next.remaining}:next)
      setProgress(undefined)
      setInstalling(false)
    })
  }
  const summary=result&&<p role="status">{t("rebuildAll.summary", { installed: result.installed, failed: result.failed.length, skipped: plan?.skipped.length ?? 0, remaining: result.remaining })}</p>
  return <article>
    <h3>{t("rebuildAll.title")}</h3>
    <p>{blocked||t("rebuildAll.description")}</p>
    <div className="rebuildActions">
      <button className="outline" disabled={busy||!!blocked} onClick={review}>
        <RefreshCw size={17}/>{t("rebuildAll.action")}
      </button>
      <label>{t("rebuildAll.threads")}
        <select value={threads} disabled={busy} aria-describedby="rebuildThreadsHelp" onChange={e=>{
          const value=e.currentTarget.value
          setThreads(Number(value))
          try{localStorage.setItem(threadKey,value)}catch{ /* Keep the selection for this session. */ }
        }}>
          {Array.from({length:maxRebuildThreads},(_,i)=><option key={i+1} value={i+1}>{i+1}</option>)}
        </select>
      </label>
    </div>
    <small id="rebuildThreadsHelp">{t("rebuildAll.threadsHelp")}</small>
    {summary}
    <dialog ref={dialog} className="rebuildDialog batchDialog" aria-labelledby="batchTitle"
      onClose={()=>{if(result?.converted.length)discard(rebuildId.current)}}
      onCancel={e=>{if(busy)e.preventDefault()}}>
      <article>
        <h2 id="batchTitle">{result?result.remaining?t("rebuildAll.statusStopped"):t("rebuildAll.statusComplete"):
          installing?t("rebuildAll.statusInstalling"):progress?t("rebuildAll.statusRunning"):total?t("rebuildAll.statusConfirm", { count: total }):t("rebuildAll.statusNone")}</h2>
        {result?<>{summary}
          {result.reason&&<p role="alert">{result.reason}</p>}
          {result.warning&&<p role="alert">{result.warning}</p>}
          {result.failed.length>0&&<><h3>{t("rebuildAll.failedHeading")}</h3><ul>{result.failed.map(v=><li key={v.name}><strong>{v.name}</strong> · {v.reason}</li>)}</ul></>}
        </>:installing?<div role="status">
          <p>{t("rebuildAll.installingDescription")}</p>
          <progress aria-label={t("rebuildAll.statusInstalling")}/>
          <p>{installStage||t("rebuildAll.checkingFiles")}</p>
        </div>:progress?<div>
          <p role="status">{t("rebuildAll.progress", { current: progress.processed, total })}</p>
          <progress value={progress.processed} max={total} aria-label={t("rebuildAll.progressAria")}/>
          <ul className="rebuildWorkers">{progress.active.map(name=>
            <li key={name}><strong>{name}</strong> · {stages[name]||t("rebuildAll.checkingFiles")}</li>
          )}</ul>
        </div>:total>0&&<>
          <p>{t("rebuildAll.confirmDescription")}</p>
          <details><summary>{t("rebuildAll.vehiclesToRebuild", { count: total })}</summary><ul>{plan?.names.map(name=><li key={name}>{name}</li>)}</ul></details>
          <p className="saveRisk">{t("rebuildAll.saveRisk")}</p>
        </>}
        {!progress&&!installing&&!!plan?.skipped.length&&<><p>{t("rebuildAll.skippedCount", { count: plan.skipped.length })}</p>
          <ul>{plan.skipped.map(v=><li key={v.name}><strong>{v.name}</strong> · {v.reason}</li>)}</ul></>}
        {progress?<button className="outline" disabled={stopping||progress.processed+progress.active.length>=total}
          onClick={()=>{stop.current=true;setStopping(true)}}>{stopping?t("rebuildAll.stopping"):t("rebuildAll.stopAfterCurrent")}</button>:
          !installing&&<div className="choiceActions">
            <button onClick={()=>dialog.current?.close()}>{result||!total?t("common.done"):t("common.cancel")}</button>
            {!result&&total>0&&<button disabled={busy||!!blocked} onClick={start}>{t("common.rebuildAndReinstall")}</button>}
            {!!result?.converted.length&&<button disabled={busy||!!blocked} onClick={start}>{t("rebuildAll.installConverted", { count: result.converted.length })}</button>}
          </div>}
      </article>
    </dialog>
  </article>
}
