import type {Batch,RebuildProgress,Scan} from "../src/rebuild"

// The translations set the page language as soon as they load.
Object.assign(globalThis,{document:{documentElement:{}}})
const rebuild=import("../src/rebuild")

function assert(ok:unknown,text:string){if(!ok)throw Error(text)}
const fleet=(names:string[],status="older"):Scan=>({root:"R",online:true,packaging:true,
  cars:names.map(name=>({name,installed:true,sourceReady:true,build:{status}}))})

type Options={names?:string[]; convert?:(name:string)=>void|Promise<void>; install?:(names:string[])=>Batch; stopAfter?:number; after?:Scan; ready?:string[]; threads?:number; progress?:(state:RebuildProgress)=>void}
async function run({names=["A","B","C"],convert,install,stopAfter=Infinity,after=fleet(names,"current"),ready,threads,progress}:Options){
  const {rebuildAll,rebuildPlan}=await rebuild
  const log:string[]=[]
  const result=await rebuildAll(rebuildPlan(fleet(names)),{
    scan:async()=>log.some(s=>s.startsWith("install"))?after:fleet(names),
    threads,progress,
    convert:async(_,name)=>{log.push(name);await convert?.(name)},
    install:async(_,list)=>{log.push("install "+list.join("+"));return install?.(list)??{installed:list,failed:[]}},
    stopped:()=>log.length>=stopAfter,
  },ready)
  return {...result,log:log.join()}
}

function gate(){
  let open!:()=>void
  const wait=new Promise<void>(resolve=>{open=resolve})
  return {open,wait}
}

async function checkWorkers(){
  const first=gate(),second=gate(),last=gate()
  const state:RebuildProgress[]=[]
  const runTwo=run({threads:2,progress:p=>state.push(p),convert:name=>
    (name==="A"?first:name==="B"?second:last).wait})
  // Resolve B before A. Its worker should start C without waiting for A.
  const tick=()=>new Promise<void>(resolve=>setTimeout(resolve,0))
  await tick()
  assert(state.at(-1)?.active.join()==="A,B","Two vehicles must start together")
  second.open()
  await tick()
  assert(state.at(-1)?.active.join()==="A,C"&&state.at(-1)?.processed===1,"Freed slots must be reused")
  last.open()
  await tick()
  assert(state.at(-1)?.active.join()==="A"&&state.at(-1)?.processed===2,"Count completions, not queue positions")
  first.open()
  const r=await runTwo
  assert(state.at(-1)?.processed===3&&!state.at(-1)?.active.length,"Progress must finish after every worker")
  assert(r.log==="A,B,C,install A+B+C"&&r.installed===3,"Install once in plan order after all workers finish")

  const stopped=await run({threads:2,stopAfter:2})
  assert(stopped.log==="A,B,install A+B"&&stopped.remaining===1,"Stop drains active conversions without starting another")
  const failure=await run({threads:2,convert:name=>{if(name==="A")throw Error("Bad model")}})
  assert(failure.log==="A,B,C,install B+C"&&failure.failed[0]?.name==="A","One failed worker must not block the fleet")
  const game=await run({threads:2,convert:async name=>{
    if(name==="A")throw Error("Close the game before continuing.")
    await tick()
  }})
  assert(game.log==="A,B"&&game.converted.join()==="B"&&!!game.reason,"A game launch must drain workers and defer installation")
  const retry=await run({threads:2,ready:game.converted})
  assert(retry.log==="install B","Retry installs the completed packages without another conversion")
  const duplicate=await run({names:["A","A","a","B"],threads:4})
  assert(duplicate.log==="A,B,install A+B","Do not start concurrent writes to the same package")
  const many=Array.from({length:20},(_,i)=>String(i))
  const {maxRebuildThreads}=await rebuild
  for(const [threads,limit] of [[0,1],[NaN,1],[1,1],[99,maxRebuildThreads]]){
    let peak=0
    await run({names:many,threads,progress:p=>{peak=Math.max(peak,p.active.length)}})
    assert(peak===limit,"Respect the worker limit even with an invalid setting")
  }
}

async function check(){
  await checkWorkers()
  let r=await run({})
  assert(r.log==="A,B,C,install A+B+C","The fleet must be installed once, after all conversions")
  assert(r.installed===3&&!r.failed.length&&!r.remaining&&!r.reason&&!r.converted.length,"All vehicles should be installed")

  r=await run({convert:name=>{if(name==="B")throw "Bad model"}})
  assert(r.log==="A,B,C,install A+C"&&r.installed===2&&r.failed[0].name==="B"&&!r.remaining,"A failed conversion must not stop the others")

  r=await run({stopAfter:2})
  assert(r.log==="A,B,install A+B"&&r.installed===2&&r.remaining===1,"Stopping must install what is converted")

  r=await run({stopAfter:0})
  assert(r.log===""&&r.remaining===3,"Nothing to install")

  r=await run({convert:name=>{if(name==="C")throw "Close the game before continuing."}})
  assert(r.log==="A,B,C"&&r.converted.join()==="A,B"&&r.remaining===3&&!!r.reason,"Converted vehicles must be kept for later")
  r=await run({ready:r.converted})
  assert(r.log==="install A+B"&&r.installed===2&&!r.converted.length,"Only converted vehicles should be installed on a retry")

  r=await run({install:()=>{throw "Another Workshop installation is running"}})
  assert(r.converted.length===3&&r.remaining===3&&r.reason==="Another Workshop installation is running","A failed install must be retryable")

  r=await run({install:()=>({installed:["A"],failed:[["B","Bad package"]],stopped:"Disk"})})
  assert(r.installed===1&&r.failed.length===1&&r.converted.join()==="C"&&r.remaining===1&&r.reason==="Disk","A stopped batch must report each vehicle")

  r=await run({after:fleet(["A","B","C"])})
  assert(r.installed===0&&r.failed.length===3&&!r.remaining,"Unconfirmed vehicles must not count as installed")
  console.log("Rebuild tests passed")
}
void check()
