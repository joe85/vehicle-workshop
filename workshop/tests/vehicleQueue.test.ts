import {VehicleQueue,type VehicleJob} from "../src/vehicleQueue"

async function check(){
  const queue=new VehicleQueue<string>()
  const starts:string[]=[],failures:string[]=[]
  let resume!:()=>void
  const gate=new Promise<void>(resolve=>{resume=resolve})
  let finish!:()=>void
  const done=new Promise<void>(resolve=>{finish=resolve})
  function add(name:string,kind:VehicleJob<string>["kind"]="Install"){
    queue.enqueue({name,kind,execute:async()=>{
      starts.push(name+":"+kind)
      await gate
      if(name==="B")throw Error("Conversion failed")
    },failed:(message,skipped)=>failures.push(message+" "+skipped)},()=>{if(!queue.items.length)finish()})
  }
  add("A");add("A");add("B","Apply plate");add("C");add("B");add("D");add("E");add("A","Handling and design");add("A","Restore plates");add("A","Handling")
  if(queue.items.length!==7||starts.join()!=="A:Install")throw Error("Jobs overlapped or duplicate accepted")
  resume()
  await done
  if(starts.join()!=="A:Install,B:Apply plate,C:Install,D:Install,E:Install,A:Handling and design")throw Error("Incorrect queue order")
  if(failures.length!==1||!failures[0].includes("Conversion failed")||!failures[0].includes("Install"))throw Error("Lost queue failure")
}
void check()
