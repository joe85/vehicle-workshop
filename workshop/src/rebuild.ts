import i18n from "./i18n"

type Candidate = {
  name:string
  installed:boolean
  sourceReady?:boolean
  build?:{status:string}
}
export type Scan = {root:string; online:boolean; packaging:boolean; cars:Candidate[]}
type Issue = {name:string; reason:string}

export function rebuildPlan(state:Scan) {
  const names:string[]=[]
  const skipped:Issue[]=[]
  const seen=new Set<string>()
  for(const car of state.cars){
    if(!car.installed)continue
    // The same Windows package folder must never have two writers.
    const key=car.name.toLowerCase()
    if(seen.has(key))continue
    seen.add(key)
    if(car.build?.status==="newer")skipped.push({name:car.name,reason:i18n.t("rebuildAll.plan.newerVersion")})
    else if(!car.sourceReady)skipped.push({name:car.name,reason:i18n.t("rebuildAll.plan.missingImport")})
    else names.push(car.name)
  }
  return {root:state.root,names,skipped}
}

export type Batch = {installed:string[]; failed:[string,string][]; stopped?:string|null; warning?:string|null}
export type RebuildProgress = {processed:number; active:string[]}
export const maxRebuildThreads=16
type Steps = {
  scan:()=>Promise<Scan>
  convert:(root:string,name:string)=>Promise<void>
  install:(root:string,names:string[])=>Promise<Batch>
  stopped:()=>boolean
  threads?:number
  progress?:(state:RebuildProgress)=>void
}

// Registration rewrites files that all vehicles share and takes longer with every
// vehicle, so convert them all first and then install and register them together.
// `converted` has vehicles that an earlier run converted but couldn't install.
// Never expand the confirmed list.
export async function rebuildAll(plan:ReturnType<typeof rebuildPlan>, {scan,convert,install,stopped,threads=1,progress}:Steps, converted:string[]=[]) {
  const failed:Issue[]=[]
  let installed=0
  let reason=""
  let warning=""
  let ready=[...converted]
  const changedFolders=(state:Scan)=>state.root!==plan.root||!state.online||!state.packaging
  try{
    const current=await scan()
    if(changedFolders(current))reason=i18n.t("rebuildAll.plan.checkFolders")
    else if(!converted.length){
      const eligible=new Set(rebuildPlan(current).names)
      const active=new Set<string>()
      const built=new Set<string>()
      const issues=new Map<string,string>()
      let next=0
      const report=()=>progress?.({processed:next-active.size,active:[...active]})
      // Each conversion starts its own converter process. Claim the next vehicle
      // before awaiting it, then let that worker pick up another as soon as it finishes.
      async function worker(){
        while(next<plan.names.length&&!reason&&!stopped()){
          const name=plan.names[next++]
          if(!eligible.has(name)){
            issues.set(name,i18n.t("rebuildAll.plan.filesChanged"))
            report()
            continue
          }
          active.add(name)
          report()
          try{
            await convert(plan.root,name)
            built.add(name)
          }catch(e){
            const message=e instanceof Error?e.message:String(e)
            if(message==="Close the game before continuing.")reason=message
            else issues.set(name,message)
          }finally{
            active.delete(name)
            report()
          }
        }
      }
      const limit=Number.isInteger(threads)?Math.max(1,Math.min(threads,maxRebuildThreads)):1
      await Promise.all(Array.from({length:Math.min(limit,plan.names.length)},worker))
      // Even after Stop, drain all active conversions before publishing in plan order.
      for(const name of plan.names){
        if(built.has(name))ready.push(name)
        else if(issues.has(name))failed.push({name,reason:issues.get(name)!})
      }
    }
  }catch(e){reason=i18n.t("rebuildAll.plan.scanFailed", { error: String(e) })}
  if(ready.length&&!reason){
    try{
      const batch=await install(plan.root,ready)
      reason=batch.stopped??""
      warning=batch.warning??""
      failed.push(...batch.failed.map(([name,reason])=>({name,reason})))
      ready=ready.filter(name=>!batch.installed.includes(name)&&!batch.failed.some(([n])=>n===name))
      if(batch.installed.length)try{
        const current=await scan()
        for(const name of batch.installed){
          if(!changedFolders(current)&&current.cars.some(c=>c.name===name&&c.installed&&c.build?.status==="current"))installed++
          else failed.push({name,reason:i18n.t("rebuildAll.plan.confirmFailed")})
        }
      }catch(e){
        const text=i18n.t("rebuildAll.plan.verifyFailed", { error: String(e) })
        failed.push(...batch.installed.map(name=>({name,reason:text})))
        reason=reason||i18n.t("rebuildAll.plan.checkInstalled")
      }
    }catch(e){reason=String(e)}
  }
  return {installed,failed,reason,warning,converted:ready,remaining:plan.names.length-installed-failed.length}
}
