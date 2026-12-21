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
    if(car.build?.status==="newer")skipped.push({name:car.name,reason:"Built with a newer Workshop version"})
    else if(!car.sourceReady)skipped.push({name:car.name,reason:"Original import missing or incomplete"})
    else names.push(car.name)
  }
  return {root:state.root,names,skipped}
}

// Every rebuild replaces shared VISE registration files. Finish and verify one
// package before touching the next, and never expand the confirmed list.
export async function rebuildAll(plan:ReturnType<typeof rebuildPlan>, scan:()=>Promise<Scan>,
  rebuild:(root:string,name:string)=>Promise<void>, stopped:()=>boolean) {
  const failed:Issue[]=[]
  let installed=0
  let reason=""
  try{
    let current=await scan()
    for(const name of plan.names){
      if(stopped())break
      if(current.root!==plan.root||!current.online||!current.packaging){
        reason="Check the VISE and game folders before continuing."
        break
      }
      if(!rebuildPlan(current).names.includes(name)){
        failed.push({name,reason:"Installation or source files changed. Check the vehicle before retrying."})
        continue
      }
      try{
        await rebuild(plan.root,name)
      }catch(e){
        const message=String(e)
        if(message==="Close the game and launcher before installing."||message==="Another Workshop installation is running"){
          reason=message
          break
        }
        failed.push({name,reason:message})
        current=await scan()
        continue
      }
      try{current=await scan()}catch(e){
        failed.push({name,reason:"Couldn’t verify the installation. "+String(e)})
        reason="Check Installed vehicles before retrying."
        break
      }
      if(current.root!==plan.root||!current.cars.some(c=>c.name===name&&c.installed&&c.build?.status==="current")){
        failed.push({name,reason:"Workshop couldn’t confirm the installation."})
        reason="Check Installed vehicles before retrying."
        break
      }
      installed++
    }
  }catch(e){reason="Workshop couldn’t check the installations. "+String(e)}
  return {installed,failed,reason,remaining:plan.names.length-installed-failed.length}
}
