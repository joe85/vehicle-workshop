import type {Batch,Scan} from "../src/rebuild"

// The translations set the page language as soon as they load.
Object.assign(globalThis,{document:{documentElement:{}}})
const rebuild=import("../src/rebuild")

function assert(ok:unknown,text:string){if(!ok)throw Error(text)}
const fleet=(names:string[],status="older"):Scan=>({root:"R",online:true,packaging:true,
  cars:names.map(name=>({name,installed:true,sourceReady:true,build:{status}}))})

type Options={names?:string[]; convert?:(name:string)=>void; install?:(names:string[])=>Batch; stopAfter?:number; after?:Scan; ready?:string[]}
async function run({names=["A","B","C"],convert,install,stopAfter=Infinity,after=fleet(names,"current"),ready}:Options){
  const {rebuildAll,rebuildPlan}=await rebuild
  const log:string[]=[]
  const result=await rebuildAll(rebuildPlan(fleet(names)),{
    scan:async()=>log.some(s=>s.startsWith("install"))?after:fleet(names),
    convert:async(_,name)=>{log.push(name);convert?.(name)},
    install:async(_,list)=>{log.push("install "+list.join("+"));return install?.(list)??{installed:list,failed:[]}},
    stopped:()=>log.length>=stopAfter,
  },ready)
  return {...result,log:log.join()}
}

async function check(){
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
