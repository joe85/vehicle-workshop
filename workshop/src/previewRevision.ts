// One serialized worker per import. Multiple changes during a render coalesce
// into a single render of the latest saved design, even if the old one failed.
export class PreviewRevision {
  private current=0
  private updated=false
  invalidate(){this.current++;this.updated=true}
  get vehicleUpdated(){return this.updated}

  async render(worker:(isCurrent:()=>boolean)=>Promise<void>,publish:()=>Promise<void>){
    for(;;){
      const revision=this.current
      try{
        await worker(()=>revision===this.current)
        if(revision===this.current)await publish()
      }catch(error){
        if(revision===this.current)throw error
      }
      if(revision===this.current){this.updated=false;return}
    }
  }
}
