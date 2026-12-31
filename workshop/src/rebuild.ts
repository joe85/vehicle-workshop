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
  for(const car of state.cars){
    if(!car.installed)continue
    if(car.build?.status==="newer")skipped.push({name:car.name,reason:i18n.t("rebuildAll.plan.newerVersion")})
    else if(!car.sourceReady)skipped.push({name:car.name,reason:i18n.t("rebuildAll.plan.missingImport")})
    else names.push(car.name)
  }
  return {root:state.root,names,skipped}
}

export type Batch = {installed:string[]; failed:[string,string][]; stopped?:string|null; warning?:string|null}
type Steps = {
  scan:()=>Promise<Scan>
  convert:(root:string,name:string)=>Promise<void>
  install:(root:string,names:string[])=>Promise<Batch>
  stopped:()=>boolean
}

// Registration rewrites files that all vehicles share and takes longer with every
// vehicle, so convert them all first and then install and register them together.
// `converted` has vehicles that an earlier run converted but couldn't install.
// Never expand the confirmed list.
export async function rebuildAll(plan:ReturnType<typeof rebuildPlan>, {scan,convert,install,stopped}:Steps, converted:string[]=[]) {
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
      const names=rebuildPlan(current).names
      for(const name of plan.names){
        if(stopped())break
        if(!names.includes(name)){
          failed.push({name,reason:i18n.t("rebuildAll.plan.filesChanged")})
          continue
        }
        try{
          await convert(plan.root,name)
          ready.push(name)
        }catch(e){
          const message=String(e)
          if(message==="Close the game before continuing."){
            reason=message
            break
          }
          failed.push({name,reason:message})
        }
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
