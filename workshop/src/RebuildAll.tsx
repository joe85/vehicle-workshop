import { useRef, useState } from "react"
import { RefreshCw } from "lucide-react"
import { useTranslation } from "react-i18next"
import { rebuildAll, rebuildPlan, type Batch, type Scan } from "./rebuild"

type Props = {
  data?:Scan
  busy:boolean
  queued:boolean
  run:(label:string,action:()=>Promise<void>)=>Promise<void>
  refresh:()=>Promise<Scan>
  convert:(root:string,name:string)=>Promise<void>
  install:(root:string,names:string[],progress:(text:string)=>void)=>Promise<Batch>
  stages:Record<string,string>
}

export function RebuildAll({data,busy,queued,run,refresh,convert,install,stages}:Props) {
  const { t } = useTranslation()
  const dialog=useRef<HTMLDialogElement>(null)
  const [plan,setPlan]=useState<ReturnType<typeof rebuildPlan>>()
  const [result,setResult]=useState<Awaited<ReturnType<typeof rebuildAll>>>()
  const [active,setActive]=useState("")
  const [installing,setInstalling]=useState(false)
  const [installStage,setInstallStage]=useState("")
  const stop=useRef(false)
  const [stopping,setStopping]=useState(false)
  const total=plan?.names.length??0
  const index=plan?.names.indexOf(active)??-1
  const blocked=!data?.online||!data.packaging?t("rebuildAll.blockedFolders"):
    queued?t("rebuildAll.blockedQueue"):
    !data.cars.some(c=>c.installed)?t("rebuildAll.blockedEmpty"):""

  function review(){
    void run(t("rebuildAll.checkingVehicles"),async()=>{
      const current=await refresh()
      if(!current.online||!current.packaging)throw new Error(t("rebuildAll.foldersError"))
      setPlan(rebuildPlan(current))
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
      const next=await rebuildAll(names.length?{...plan,names}:plan,{
        scan:refresh,
        convert:async(root,name)=>{
          setActive(name)
          await convert(root,name)
        },
        install:async(root,names)=>{
          setInstalling(true)
          setActive("")
          return install(root,names,setInstallStage)
        },
        stopped:()=>stop.current,
      },names)
      setResult(prior?{...next,installed:prior.installed+next.installed,failed:[...prior.failed,...next.failed],
        remaining:prior.remaining-names.length+next.remaining}:next)
      setActive("")
      setInstalling(false)
    })
  }
  const summary=result&&<p role="status">{t("rebuildAll.summary", { installed: result.installed, failed: result.failed.length, skipped: plan?.skipped.length ?? 0, remaining: result.remaining })}</p>
  return <article>
    <h3>{t("rebuildAll.title")}</h3>
    <p>{blocked||t("rebuildAll.description")}</p>
    <button className="outline" disabled={busy||!!blocked} onClick={review}>
      <RefreshCw size={17}/>{t("rebuildAll.action")}
    </button>
    {summary}
    <dialog ref={dialog} className="rebuildDialog batchDialog" aria-labelledby="batchTitle"
      onCancel={e=>{if(busy)e.preventDefault()}}>
      <article>
        <h2 id="batchTitle">{result?result.remaining?t("rebuildAll.statusStopped"):t("rebuildAll.statusComplete"):
          installing?t("rebuildAll.statusInstalling"):active?t("rebuildAll.statusRunning"):total?t("rebuildAll.statusConfirm", { count: total }):t("rebuildAll.statusNone")}</h2>
        {result?<>{summary}
          {result.reason&&<p role="alert">{result.reason}</p>}
          {result.warning&&<p role="alert">{result.warning}</p>}
          {result.failed.length>0&&<><h3>{t("rebuildAll.failedHeading")}</h3><ul>{result.failed.map(v=><li key={v.name}><strong>{v.name}</strong> · {v.reason}</li>)}</ul></>}
        </>:installing?<div role="status">
          <p>{t("rebuildAll.installingDescription")}</p>
          <progress aria-label={t("rebuildAll.statusInstalling")}/>
          <p>{installStage||t("rebuildAll.checkingFiles")}</p>
        </div>:active?<div role="status">
          <p>{t("rebuildAll.progress", { current: index+1, total })}<strong>{active}</strong></p>
          <progress value={index} max={total} aria-label={t("rebuildAll.progressAria")}/>
          <p>{stages[active]||t("rebuildAll.checkingFiles")}</p>
        </div>:total>0&&<>
          <p>{t("rebuildAll.confirmDescription")}</p>
          <details><summary>{t("rebuildAll.vehiclesToRebuild", { count: total })}</summary><ul>{plan?.names.map(name=><li key={name}>{name}</li>)}</ul></details>
          <p className="saveRisk">{t("rebuildAll.saveRisk")}</p>
        </>}
        {!active&&!installing&&!!plan?.skipped.length&&<><p>{t("rebuildAll.skippedCount", { count: plan.skipped.length })}</p>
          <ul>{plan.skipped.map(v=><li key={v.name}><strong>{v.name}</strong> · {v.reason}</li>)}</ul></>}
        {active?<button className="outline" disabled={stopping||index===total-1}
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
