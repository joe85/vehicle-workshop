import { useRef, useState } from "react"
import { RefreshCw } from "lucide-react"
import { rebuildAll, rebuildPlan, type Scan } from "./rebuild"

type Props = {
  data?:Scan
  busy:boolean
  queued:boolean
  run:(label:string,action:()=>Promise<void>)=>Promise<void>
  refresh:()=>Promise<Scan>
  rebuild:(root:string,name:string)=>Promise<void>
  stages:Record<string,string>
}

export function RebuildAll({data,busy,queued,run,refresh,rebuild,stages}:Props) {
  const dialog=useRef<HTMLDialogElement>(null)
  const [plan,setPlan]=useState<ReturnType<typeof rebuildPlan>>()
  const [result,setResult]=useState<Awaited<ReturnType<typeof rebuildAll>>>()
  const [active,setActive]=useState("")
  const stop=useRef(false)
  const [stopping,setStopping]=useState(false)
  const total=plan?.names.length??0
  const index=plan?.names.indexOf(active)??-1
  const blocked=!data?.online||!data.packaging?"Check the VISE and game folders to enable rebuilding.":
    queued?"Wait for the queue to finish before rebuilding.":
    !data.cars.some(c=>c.installed)?"No Workshop vehicles are installed.":""

  function review(){
    void run("Checking installed vehicles…",async()=>{
      const current=await refresh()
      if(!current.online||!current.packaging)throw new Error("Check the VISE and game folders.")
      setPlan(rebuildPlan(current))
      setResult(undefined)
      setStopping(false)
      stop.current=false
      dialog.current?.showModal()
    })
  }
  function start(){
    if(!plan||blocked||busy||!total)return
    void run("Rebuilding vehicles…",async()=>{
      setResult(await rebuildAll(plan,refresh,async(root,name)=>{
        setActive(name)
        await rebuild(root,name)
      },()=>stop.current))
      setActive("")
    })
  }
  const summary=result&&<p role="status">{result.installed} reinstalled · {result.failed.length} failed · {plan?.skipped.length} skipped · {result.remaining} remaining</p>
  return <article>
    <h3>Debug</h3>
    <p>{blocked||"Rebuild every installed vehicle from its original import, including vehicles already on this version. Uninstalled vehicles stay uninstalled."}</p>
    <button className="outline" disabled={busy||!!blocked} onClick={review}>
      <RefreshCw size={17}/>Rebuild and reinstall all vehicles
    </button>
    {summary}
    <dialog ref={dialog} className="rebuildDialog batchDialog" aria-labelledby="batchTitle"
      onCancel={e=>{if(busy)e.preventDefault()}}>
      <article>
        <h2 id="batchTitle">{result?result.remaining?"Rebuild stopped":"Rebuild complete":
          active?"Rebuilding vehicles":total?"Rebuild "+total+" installed vehicle"+(total===1?"?":"s?"):"No vehicles ready to rebuild"}</h2>
        {result?<>{summary}
          {result.reason&&<p role="alert">{result.reason}</p>}
          {result.failed.length>0&&<><h3>Failed</h3><ul>{result.failed.map(v=><li key={v.name}><strong>{v.name}</strong> · {v.reason}</li>)}</ul></>}
        </>:active?<div role="status">
          <p>Vehicle {index+1} of {total} · <strong>{active}</strong></p>
          <progress value={index} max={total} aria-label="Vehicles processed"/>
          <p>{stages[active]||"Checking vehicle files…"}</p>
        </div>:total>0&&<>
          <p>Close the game and VODKA launcher first. Workshop will replace these installations one at a time. Donor selection runs again. Spawn IDs and galleries stay the same.</p>
          <details><summary>Vehicles to rebuild ({total})</summary><ul>{plan?.names.map(name=><li key={name}>{name}</li>)}</ul></details>
          <p className="saveRisk">Back up your saves. Replacing a registered vehicle can prevent a save from loading. Cancel if you registered any of these vehicles or you’re unsure.</p>
        </>}
        {!active&&!!plan?.skipped.length&&<><p>Skipped ({plan.skipped.length})</p>
          <ul>{plan.skipped.map(v=><li key={v.name}><strong>{v.name}</strong> · {v.reason}</li>)}</ul></>}
        {active?<button className="outline" disabled={stopping||index===total-1}
          onClick={()=>{stop.current=true;setStopping(true)}}>{stopping?"Stopping after this vehicle…":"Stop after current vehicle"}</button>:
          <div className="choiceActions">
            <button onClick={()=>dialog.current?.close()}>{result||!total?"Done":"Cancel"}</button>
            {!result&&total>0&&<button disabled={busy||!!blocked} onClick={start}>Rebuild and reinstall</button>}
          </div>}
      </article>
    </dialog>
  </article>
}
