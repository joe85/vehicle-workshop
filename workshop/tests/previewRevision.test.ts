import {PreviewRevision} from "../src/previewRevision"

async function check(staleFailure:boolean){
  const revision=new PreviewRevision()
  let attempts=0
  const published:number[]=[]
  await revision.render(async()=>{
    if(++attempts===1){
      revision.invalidate()
      revision.invalidate()
      if(staleFailure)throw new Error("Stale")
    }
  },async()=>{published.push(attempts)})
  if(attempts!==2||published.join()!=="2")throw new Error("Lost latest render or displayed stale artwork")
  let failed=false
  await revision.render(async()=>{throw new Error("Current")},async()=>{}).catch(()=>{failed=true})
  if(!failed)throw new Error("Current render failure must offer a retry")
}

void Promise.all([check(true),check(false)])
