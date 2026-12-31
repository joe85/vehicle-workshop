import {PreviewRevision} from "../src/previewRevision"
import {displayAngle, receiveFrame, type Frames} from "../src/previewFrames"

async function check(staleFailure:boolean){
  const revision=new PreviewRevision()
  let attempts=0
  let acceptedStaleFrame=false
  const published:number[]=[]
  await revision.render(async isCurrent=>{
    if(!isCurrent())throw new Error("New render already stale")
    if(++attempts===1){
      revision.invalidate()
      revision.invalidate()
      acceptedStaleFrame=isCurrent()
      if(staleFailure)throw new Error("Stale")
    }
  },async()=>{published.push(attempts)})
  if(acceptedStaleFrame)throw new Error("Outdated preview can still send frames")
  if(attempts!==2||published.join()!=="2")throw new Error("Lost latest render or displayed stale artwork")
  let failed=false
  await revision.render(async()=>{throw new Error("Current")},async()=>{}).catch(()=>{failed=true})
  if(!failed)throw new Error("Current render failure must offer a retry")
}

function frame(name:string){
  const header=new TextEncoder().encode(name+"\n")
  return new Uint8Array([...header,137,80,78,71,13,10,26,10]).buffer
}
let frames:Frames=receiveFrame({},frame("quarter"))
if(displayAngle(frames,"front")!=="quarter")throw new Error("First view not shown")
frames=receiveFrame(frames,frame("side"))
frames=receiveFrame(frames,frame("front"))
if(displayAngle(frames,"front")!=="front")throw new Error("Lost preferred angle")
if(displayAngle(frames,"front","side")!=="side")throw new Error("Overrode user's choice")
if(receiveFrame(frames,frame("other"))!==frames)throw new Error("Unknown view accepted")
if(receiveFrame(frames,frame("rear").slice(0,7))!==frames)throw new Error("Partial header accepted")
if(Object.keys(receiveFrame(frames,new TextEncoder().encode("reset\n").buffer)).length)throw new Error("Retry mixed attempts")

void Promise.all([check(true),check(false)])
