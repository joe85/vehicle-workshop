export type VehicleJob<T> = {
  name:string
  kind:"Install"|"Handling"|"Handling and design"|"Apply plate"|"Restore plates"
  changes?:T
  execute:()=>Promise<void>
  failed:(message:string)=>void
}

// One writer for the shared vehicle registry. Jobs for the same car may depend
// on each other (e.g. install the package produced by the preceding plate job).
export class VehicleQueue<T>{
  private jobs:VehicleJob<T>[]=[]
  get items():readonly VehicleJob<T>[]{return this.jobs}

  enqueue(job:VehicleJob<T>,changed:()=>void){
    const install=job.kind==="Install"
    if(this.jobs.some(item=>item.name===job.name&&(item.kind==="Install")===install))return
    this.jobs.push(job)
    changed()
    if(this.jobs.length===1)void this.drain(changed)
  }

  private async drain(changed:()=>void){
    while(this.jobs.length){
      const job=this.jobs[0]
      try{
        await job.execute()
        this.jobs.shift()
      }catch(error){
        const skipped=this.jobs.slice(1).filter(item=>item.name===job.name)
        this.jobs=this.jobs.filter(item=>item.name!==job.name)
        job.failed(String(error)+(skipped.length?" Skipped the dependent "+skipped[0].kind.toLowerCase()+" job.":""))
      }
      changed()
    }
  }
}
