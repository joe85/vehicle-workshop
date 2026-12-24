import { useEffect, useLayoutEffect, useRef, useState } from "react"
import { createRoot } from "react-dom/client"
import { Channel, invoke } from "@tauri-apps/api/core"
import pictureNotices from "../src-tauri/vendor/vise/PREVIEW_NOTICES.md?raw"
import { getCurrentWebview } from "@tauri-apps/api/webview"
import { Camera, CarFront, CheckCheck, ChevronRight, Clock3, FolderOpen, LayoutGrid, Library, ListOrdered, LoaderCircle, Package, Pencil, RefreshCw, Search, Settings, Trash2, Upload, Wrench, X } from "lucide-react"
import { SlidersHorizontal } from "lucide-react"
import { PreviewRevision } from "./previewRevision"
import { VehicleQueue, type VehicleJob } from "./vehicleQueue"
import { TuneCar, type Changes } from "./TuneCar"
import { Stock, stockCategories } from "./Stock"
import { Updates, ViseUpdates, useUpdates, installedVersion } from "./Updates"
import { About } from "./About"
import { RebuildAll } from "./RebuildAll"
import "./style.css"
import { Gallery, views, type Angle } from "./Gallery"

type PackageBuild = {status:"unknown"} | {status:"older"|"current"|"newer";version:string}
type Vehicle = {name:string; imported_at:number; installed_at?:number; files:string[]; missing:string[]; image:string|null; folder:string; installed:boolean; package:boolean; build?:PackageBuild; source?:string; sourceReady?:boolean; usePackageGallery?:boolean; dimensions?:{kind:"aircraft"|"bike"|"boat";metres:[number,number,number]}|null}
type PluginState = "missing"|"installed"|"different"
type Dashboard = {vehicle_limit:number; limit_warning:string; browser:PluginState; vtol:PluginState; runner:string|null; vise_version:string|null; manual:boolean; launcher:string|null; root:string; library:string; online:boolean; cars:Vehicle[]; packaging:boolean; previews:boolean}
type Page = "Import vehicle"|"Installed vehicles"|"All Vehicles"|"Stock Vehicles"|"Settings"|"Queue"
type QueueItem = {name:string;kind:"Preview"|"Preparation"|VehicleJob<Changes>["kind"];running:boolean}
const defaultTitle = (car:Vehicle) => car.name.replace(/_gta5$/i,"").replaceAll("_"," ").toUpperCase()
const nameKey = (car:Vehicle) => "workshop.name."+(car.source?"import."+car.source:"package."+car.name)

const installKey=(root:string,name:string)=>"workshop.installed."+JSON.stringify([root,name])

function combineVehicles(rows:Vehicle[],root:string){
  const cars=new Map<string,Vehicle>()
  for(const row of rows.filter(c=>c.package)){
    // Package creation predates a reinstall because Workshop parks the same folder.
    if(row.installed){
      const saved=Number(localStorage.getItem(installKey(root,row.name)))
      cars.set(row.name,{...row,installed_at:Math.max(row.imported_at,Number.isFinite(saved)?saved:0)})
    }else if(!cars.has(row.name))cars.set(row.name,row)
  }
  for(const source of rows.filter(c=>!c.package)){
    const name=source.name+"_gta5"
    const pkg=cars.get(name)
    cars.set(name,{...(pkg??source),name,source:source.name,imported_at:source.imported_at||pkg?.imported_at||0,
      sourceReady:!source.missing.length&&["","_hi","_mid"].some(s=>source.files.includes(source.name+s+".yft")),
      image:source.image??pkg?.image??null,
      dimensions:source.dimensions,
      usePackageGallery:!source.image&&!!pkg?.image})
  }
  return [...cars.values()]
}

function PackageNotice({car,ready,busy,review}:{car:Vehicle;ready:boolean;busy:boolean;review:()=>void}){
  const build=car.build
  if(!build||build.status==="current")return null
  const subject=car.installed?"This installation":"This saved package"
  const newer=build.status==="newer"
  return <div className="packageNotice">
    <div>
      <strong>{build.status==="unknown"?subject+" may be from an older version of Workshop. Its version wasn’t recorded.":
        subject+" was made with "+(newer?"a newer":"an older")+" version of Workshop (v"+build.version+")."}</strong>
      <p>{newer?"Update Workshop before rebuilding this vehicle.":
        !car.sourceReady?(car.source?"Restore the missing files in your original import before rebuilding.":
          "Import the original vehicle archive to rebuild it with Workshop "+installedVersion+".")+(car.installed?"":" Install will use the saved package as it is."):
        !ready?"Check the game and VISE folders in Settings to enable rebuilding.":
        car.installed?"Rebuild and reinstall to apply the conversion fixes in Workshop "+installedVersion+".":
        "Install will rebuild this vehicle from your import using Workshop "+installedVersion+"."}</p>
    </div>
    {car.installed&&!newer&&car.sourceReady&&ready&&
      <button className="outline" disabled={busy} onClick={review}><RefreshCw size={16}/>Rebuild and reinstall</button>}
  </div>
}

type ArchiveChoice = {options:[string,boolean][]; finish:(names:string[])=>void}

function ImportChooser({options,finish}:ArchiveChoice){
  const dialog=useRef<HTMLDialogElement>(null)
  const available=options.filter(([,exists])=>!exists).map(([name])=>name)
  const [checked,setChecked]=useState(()=>new Set(available))
  const all=checked.size===available.length
  useLayoutEffect(()=>{dialog.current?.showModal()},[])
  return <dialog className="importChooser" ref={dialog} aria-labelledby="chooseVehicles"
    onCancel={e=>{e.preventDefault();finish([])}}>
    <article>
      <h2 id="chooseVehicles">Choose vehicles to import</h2>
      <div className="choiceSummary">
        <span>{checked.size} of {options.length} selected</span>
        {!!available.length&&<button onClick={()=>setChecked(new Set(all?[]:available))}>{all?"Clear all":"Select all"}</button>}
      </div>
      <div className="choiceRows">{options.map(([name,exists])=>
        <label key={name}>
          <input type="checkbox" disabled={exists} checked={checked.has(name)}
            onChange={e=>{
              const next=new Set(checked)
              if(e.target.checked)next.add(name);else next.delete(name)
              setChecked(next)
            }}/>
          <span>{name}</span>{exists&&<small>Already imported</small>}
        </label>)}</div>
      <div className="choiceActions">
        <button onClick={()=>finish([])}>Cancel</button>
        <button disabled={!checked.size} onClick={()=>finish(available.filter(n=>checked.has(n)))}><Upload size={17}/>Import</button>
      </div>
    </article>
  </dialog>
}

function preventPageSelection(event:KeyboardEvent){
  if(!(event.ctrlKey || event.metaKey) || event.key.toLowerCase()!=="a") return
  const target=event.target
  if(target instanceof HTMLElement && (target.isContentEditable || target.matches("input,textarea"))) return
  event.preventDefault()
}

// A temporary top-layer image can travel outside the dialog's scroll bounds.
function expandCard(source:HTMLImageElement, dialog:HTMLDialogElement){
  const stage=dialog.querySelector<HTMLElement>(".stage")
  if(!stage || !source.complete || !source.naturalWidth || !source.showPopover) return
  const start=source.getBoundingClientRect()
  const end=stage.getBoundingClientRect()
  if(!start.width || !end.width) return
  const flight=source.cloneNode(false) as HTMLImageElement
  flight.className="carFlight"
  flight.alt=""
  flight.popover="manual"
  Object.assign(flight.style,{left:end.left+"px",top:end.top+"px",width:end.width+"px",height:end.height+"px"})
  dialog.append(flight)
  flight.showPopover()
  const timing={duration:410,easing:"cubic-bezier(.2,.78,.18,1)"}
  const motion=flight.animate([
    {transform:`translate(${start.left-end.left}px,${start.top-end.top}px) scale(${start.width/end.width},${start.height/end.height})`,opacity:1},
    {transform:"none",opacity:1,offset:.84},
    {transform:"none",opacity:0}
  ],timing)
  const cleanup=()=>{flight.remove();motion.cancel()}
  motion.onfinish=cleanup
  return cleanup
}

const angleKey="workshop.gallery.angle"
const saveWarningKey="workshop.saveWarning.v1"
const rendererKey="workshop.gallery.renderer"
type Renderer="auto"|"cpu"|"rust"
function readRenderer():Renderer {
  const saved=localStorage.getItem(rendererKey)
  return saved==="cpu"||saved==="rust"?saved:"auto"
}
function RendererOptions(){
  const [renderer,setRenderer]=useState(readRenderer)
  const [failed,setFailed]=useState(false)
  const save=(choice:Renderer)=>{
    try{ localStorage.setItem(rendererKey,choice); setRenderer(choice); setFailed(false) }
    catch{ setFailed(true) }
  }
  return <article>
    <h3 id="rendererLabel">Preview renderer</h3>
    <p>Applies to new previews. Use Regenerate previews in a vehicle’s gallery to refresh existing images.</p>
    <div className="rendererChoices" role="radiogroup" aria-labelledby="rendererLabel">
      <label><input type="radio" name="renderer" checked={renderer!=="rust"} onChange={()=>save("auto")}/>
        <span>Cycles<small>Ray-traced lighting, reflections and shadows</small></span></label>
      <label><input type="radio" name="renderer" checked={renderer==="rust"} onChange={()=>save("rust")}/>
        <span>Rust<small>Lightweight previews with simpler lighting</small></span></label>
    </div>
    {renderer!=="rust"&&<label className="gpuChoice"><input type="checkbox" checked={renderer==="auto"}
      onChange={e=>save(e.target.checked?"auto":"cpu")}/>Use a compatible GPU when available
      <small>{renderer==="auto"?"Falls back to CPU automatically":"CPU only"}</small></label>}
    {failed&&<p role="alert">Workshop could not save your renderer preference.</p>}
  </article>
}
const readAngle=()=>views.find(v=>v.view===localStorage.getItem(angleKey))?.view??"quarter"

function PreviewOptions({sample,angle,onChange}:{sample?:Vehicle;angle:Angle;onChange:(a:Angle)=>void}){
  const [photos,setPhotos]=useState<Record<string,string>>({})
  const installed=!sample?.source||!!sample.usePackageGallery
  const name=installed?sample?.name:sample?.source
  useEffect(()=>{
    if(!name)return
    let active=true
    const urls:string[]=[]
    setPhotos({})
    for(const {view} of views){
      invoke<ArrayBuffer>("gallery_image",{name,installed,view}).then(bytes=>{
        if(!active)return
        const url=URL.createObjectURL(new Blob([bytes],{type:"image/png"}))
        urls.push(url)
        setPhotos(prev=>({...prev,[view]:url}))
      }).catch(()=>{}) // A single-image import still offers all four preferences.
    }
    return ()=>{active=false;urls.forEach(url=>URL.revokeObjectURL(url))}
  },[name,installed])
  return <article><h3 id="angleLabel">Gallery Preview</h3>
    <p>Choose the view shown on vehicle cards and when you open a gallery.</p>
    <div className="previewOptions" role="radiogroup" aria-labelledby="angleLabel">
      {views.map(({view,label})=><label key={view}>
        {photos[view]?<img src={photos[view]} alt=""/>:<div className="placeholder"><CarFront/></div>}
        <span><input type="radio" name="previewAngle" checked={angle===view} onChange={()=>onChange(view)}/>{label}</span>
      </label>)}
    </div>
  </article>
}

type LimitReason = "reached" | "blocked" | "collection"
function VehicleLimit({data,reason,dismiss}:{data:Dashboard;reason:LimitReason;dismiss:()=>void}){
  const dialog=useRef<HTMLDialogElement>(null)
  useLayoutEffect(()=>{dialog.current?.showModal()},[])
  return <dialog className="saveWarning" ref={dialog} aria-labelledby="limitTitle" aria-describedby="limitAdvice" onClose={dismiss}>
    <article>
      <h2 id="limitTitle">{reason==="collection"?"Collection exceeds the "+data.vehicle_limit+"-vehicle limit":data.vehicle_limit+"-vehicle limit reached"}</h2>
      <div id="limitAdvice">
        <p className="saveRisk"><strong>{reason==="reached"?"Installation complete. All slots are in use.":"Nothing was installed."}</strong>{data.limit_warning}</p>
        <p>{reason==="collection"?"Choose a collection with "+data.vehicle_limit+" vehicles or fewer.":
          "Uninstall a vehicle before installing another. You can still import, preview and rebuild vehicles."}</p>
      </div>
      <form method="dialog" className="choiceActions"><button>Got it</button></form>
    </article>
  </dialog>
}

function Workshop(){
  const [angle,setAngle]=useState<Angle>(readAngle)
  const [motion,setMotion]=useState(()=>localStorage.getItem("workshop.motion")!=="off")
  useLayoutEffect(()=>{
    document.body.classList.toggle("motion",motion)
  },[motion])
  const [page,setPage]=useState<Page>("Import vehicle")
  const updates=useUpdates()
  const [stockOpen,setStockOpen]=useState(false)
  const [category,setCategory]=useState("")
  function filterStock(value:string){
    setCategory(value)
    document.querySelector("main")?.scrollTo(0,0)
  }
  useLayoutEffect(()=>{
    if(page==="Stock Vehicles"&&stockOpen)
      document.querySelector('#stockCategories [aria-pressed="true"]')?.scrollIntoView({block:"nearest"})
  },[page,stockOpen,category])
  const [data,setData]=useState<Dashboard>()
  const [collection,setCollection]=useState("")
  const welcome=useRef<HTMLDialogElement>(null)
  const saveWarning=useRef<HTMLDialogElement>(null)
  function acknowledgeSaveWarning(){
    try{localStorage.setItem(saveWarningKey,"acknowledged")}catch{}
    saveWarning.current?.close()
  }
  const [setupError,setSetupError]=useState("")
  const [pluginWarning,setPluginWarning]=useState("")
  const [success,setSuccess]=useState("")
  useEffect(()=>{
    if(!success)return
    const timer=window.setTimeout(()=>setSuccess(""),7000)
    return ()=>window.clearTimeout(timer)
  },[success])
  function setupAction(label:string,command?:string,plugin?:"browser"|"vtol"){
    void run(label,async()=>{
      try{
        if(command)await invoke(command,{folder:data?.runner,plugin,replace:plugin&&data?.[plugin]==="different"})
        if(plugin==="vtol")setPluginWarning("")
      }finally{await refresh()}
    },setSetupError)
  }
  function finishWelcome(){
    if(busy)return
    try{localStorage.setItem("workshop.welcome.v1","done")}catch{}
    welcome.current?.close()
  }
  const [query,setQuery]=useState("")
  const [drag,setDrag]=useState(false)
  const [busy,setBusy]=useState("")
  const [choice,setChoice]=useState<ArchiveChoice>()
  const [error,setError]=useState("")
  const [importError,setImportError]=useState("")
  const [vehicleError,setVehicleError]=useState<{name:string;message:string}>()
  const [selection,select]=useState<string>()
  const [names,setNames]=useState<Record<string,string>>({})
  const [draft,setDraft]=useState<string|null>(null)
  const title=(car:Vehicle)=>names[nameKey(car)] || defaultTitle(car)
  function rename(car:Vehicle, value:string){
    const key=nameKey(car)
    const alias=value.trim()===defaultTitle(car)?"":value.trim()
    try{
      if(alias) localStorage.setItem(key,alias)
      else localStorage.removeItem(key)
      setNames(prev=>({...prev,[key]:alias}))
      setDraft(null)
      setVehicleError(undefined)
    }catch{
      setVehicleError({name:car.name,message:"Workshop could not save the display name on this device."})
    }
  }
  const lock=useRef(false)
  const cars=data?.cars??[]
  const installed=cars.filter(c=>c.installed)
  const [limitReason,setLimitReason]=useState<LimitReason>()
  const selected=cars.find(c=>c.name===selection)
  const [tuning,setTuning]=useState<"open"|"hidden"|false>(false)
  const [confirmRemoval,setConfirmRemoval]=useState(false)
  const deleteDialog=useRef<HTMLDialogElement>(null)
  const rebuildDialog=useRef<HTMLDialogElement>(null)
  const replaceGallery=useRef<HTMLDialogElement>(null)
  const [deleting,setDeleting]=useState(false)
  const [changing,setChanging]=useState("")
  const [stages,setStages]=useState<Record<string,string>>({})
  const [prepErrors,setPrepErrors]=useState<Record<string,string>>({})
  const preparations=useRef(new Map<string,Promise<string>>())
  const prepQueue=useRef(Promise.resolve())
  const activePrep=useRef<Promise<string>|null>(null)
  const cancelling=useRef<string|null>(null)
  const activePreview=useRef<string|null>(null)
  const deletionGate=useRef<Promise<void>|null>(null)
  const [queue,setQueue]=useState<QueueItem[]>([])
  const [packages]=useState(()=>new VehicleQueue<Changes>())
  const [jobErrors,setJobErrors]=useState<Record<string,string>>({})
  const [editVersions,setEditVersions]=useState<Record<string,number>>({})
  const writing=packages.items.length>0
  const exclusive=!!busy||writing
  function syncQueue(){
    const items:QueueItem[]=[]
    for(const [name,task] of preparations.current){
      items.push({name,kind:"Preparation",running:activePrep.current===task})
    }
    for(const source of pending.current.keys()){
      items.push({name:source+"_gta5",kind:"Preview",running:activePreview.current===source})
    }
    packages.items.forEach(({name,kind},i)=>items.push({name,kind,running:i===0}))
    setQueue(items)
  }
  function stage(name:string,text:string){
    setStages(prev=>({...prev,[name]:text}))
  }
  async function packageJob(root:string,name:string,action:"prepare"|"install"|"rebuild"|"uninstall"|"delete",change?:Changes){
    const progress=new Channel<string>()
    progress.onmessage=message=>{if(cancelling.current!==name)stage(name,message)}
    const warning=await invoke<string|null>("change_package",{root,name,action,progress,...change})
    if(warning)setPluginWarning(warning)
    if(action==="prepare")return
    try{
      if(action==="install"||action==="rebuild")localStorage.setItem(installKey(root,name),String(Date.now()))
      else localStorage.removeItem(installKey(root,name))
    }catch{ /* A successful install can still use the package folder date. */ }
  }
  function prepare(car:Vehicle,root:string){
    const name=car.name
    if(car.package||car.missing.length||preparations.current.has(name))return
    setPrepErrors(prev=>({...prev,[name]:""}))
    const task:Promise<string>=prepQueue.current.then(async()=>{
      while(deletionGate.current)await deletionGate.current
      if(preparations.current.get(name)!==task)return ""
      activePrep.current=task
      syncQueue()
      stage(name,"Preparing vehicle")
      try{
        await packageJob(root,name,"prepare")
        stage(name,"Ready to install")
        return ""
      }catch(e){
        if(cancelling.current===name)return ""
        stage(name,"Preparation failed")
        setPrepErrors(prev=>({...prev,[name]:String(e)}))
        return String(e)
      }finally{preparations.current.delete(name);activePrep.current=null;syncQueue()}
    })
    preparations.current.set(name,task)
    syncQueue()
    prepQueue.current=task.then(()=>{})
  }
  const revisions=useRef(new Map<string,PreviewRevision>())
  const [galleryKeys,setGalleryKeys]=useState<Record<string,number>>({})
  const previewQueue=useRef(Promise.resolve())
  const pending=useRef(new Map<string,Promise<void>>())
  const [rendering,setRendering]=useState("")
  const [previewErrors,setPreviewErrors]=useState<Record<string,string>>({})
  const matches=(c:Vehicle)=>(title(c)+" "+c.name).toLowerCase().includes(query.trim().toLowerCase())
  const scanRevision=useRef(0)
  async function refresh():Promise<Dashboard>{
    const request=++scanRevision.current
    const view=readAngle()
    const state=await invoke<Dashboard>("scan",{view})
    if(view!==readAngle())return refresh()
    state.cars=combineVehicles(state.cars,state.root)
    if(request!==scanRevision.current)return state
    setNames(Object.fromEntries(state.cars.map(c=>[nameKey(c),localStorage.getItem(nameKey(c))??localStorage.getItem("workshop.name.package."+c.name)??""])))
    if(state.vtol==="installed")setPluginWarning("")
    setData(state)
    return state
  }
  // Imports open immediately. Reopening an older import also fills in a missing preview.
  // Keep preview jobs serialized even when the dialog closes mid-render.
  const previewSource=data?.previews && selected && (!selected.image||!!selected.source&&pending.current.has(selected.source)) && !selected.missing.length ? selected.source : undefined
  function queuePreview(name:string,changed=false){
    let revision=revisions.current.get(name)
    if(!revision){
      revision=new PreviewRevision()
      revisions.current.set(name,revision)
    }
    if(changed)revision.invalidate()
    if(pending.current.has(name))return
    setPreviewErrors(prev=>({...prev,[name]:""}))
    const task:Promise<void>=previewQueue.current.then(async()=>{
      while(deletionGate.current)await deletionGate.current
      if(pending.current.get(name)!==task)return
      activePreview.current=name
      syncQueue()
      setRendering(name)
      try{
        await revision.render(async()=>{
          if(cancelling.current===name+"_gta5")throw new Error("Cancelled")
          await invoke("render_preview",{name,renderer:readRenderer()})
        },async()=>{await refresh()})
        setGalleryKeys(prev=>({...prev,[name]:(prev[name]??0)+1}))
      }catch(e){
        if(cancelling.current!==name+"_gta5")setPreviewErrors(prev=>({...prev,[name]:String(e)}))
      }finally{
        pending.current.delete(name)
        activePreview.current=null
        syncQueue()
        setRendering("")
      }
    })
    previewQueue.current=task
    pending.current.set(name,task)
    syncQueue()
  }
  useEffect(()=>{if(previewSource)queuePreview(previewSource)},[previewSource])
  async function run(label:string,action:()=>Promise<void>,report:(message:string)=>void=setError){
    if(lock.current)return
    lock.current=true;setBusy(label);report("")
    try{await action()}catch(e){report(String(e))}finally{lock.current=false;setBusy("")}
  }
  function navigate(p:Page){setPage(p);setQuery("");select(undefined);setError("");document.querySelector("main")?.scrollTo(0,0)}
  function enqueueVehicle(car:Vehicle,changes?:Changes){
    if(!data||lock.current)return
    const {root,vehicle_limit,limit_warning}=data
    const {name}=car
    const plateChanged=!!(changes?.plate||changes?.restorePlates)
    const kind=!changes?"Install":changes.tune?(plateChanged?"Handling and design":"Handling"):
      changes.restorePlates?"Restore plates":"Apply plate"
    const reserved=packages.items.filter(j=>j.kind==="Install"&&!installed.some(c=>c.name===j.name))
    if(kind==="Install"&&installed.length+reserved.length>=vehicle_limit){
      if(installed.length>=vehicle_limit)setLimitReason("blocked")
      else setVehicleError({name,message:"The remaining vehicle slots are reserved by queued installs."})
      return
    }
    setVehicleError(undefined)
    setJobErrors(prev=>({...prev,[name]:""}))
    const preparation=preparations.current.get(name)
    packages.enqueue({name,kind,changes,execute:async()=>{
      try{
        const failure=await preparation
        if(failure&&!changes)throw Error(failure)
        stage(name,"Checking vehicle files")
        // Earlier jobs can change installation state while this request waits.
        const before=await refresh()
        const current=before.cars.find(c=>c.name===name)
        if(before.root!==root||!current||current.source!==car.source)
          throw Error("Vehicle or folder changed. Refresh and try again.")
        if(!changes&&current.installed)return
        const action=!changes?"install":current.installed?"rebuild":"prepare"
        await packageJob(root,name,action,changes)
        setPrepErrors(prev=>({...prev,[name]:""}))
        if(plateChanged&&current.source)queuePreview(current.source,true)
        const after=await refresh()
        if(changes)setEditVersions(prev=>({...prev,[name]:(prev[name]??0)+1}))
        if(after.root!==root||action!=="prepare"&&!after.cars.some(c=>c.name===name&&c.installed&&(action==="install"||c.build?.status==="current")))
          throw Error("Workshop couldn't confirm the installation. Refresh Installed vehicles.")
        if(action==="install"){
          setSuccess(title(car)+" installed · Spawn as "+name)
          if(after.cars.filter(c=>c.installed).length===after.vehicle_limit)setLimitReason("reached")
        }else{
          setSuccess(title(car)+(kind==="Handling and design"?" tuned and plate updated":kind==="Handling"?" tuned":kind==="Restore plates"?" game plates restored":" plate applied")+(current.installed?" and reinstalled":" and ready to install"))
        }
      }finally{stage(name,"")}
    },failed:message=>{
      if(limit_warning&&message.includes(limit_warning))setLimitReason("blocked")
      setJobErrors(prev=>({...prev,[name]:kind+" failed · "+message}))
    }},syncQueue)
  }
  function changePackage(car:Vehicle,rebuild=false){
    if(!data)return
    if(!rebuild&&!car.installed){enqueueVehicle(car);return}
    if(writing)return
    if(!rebuild&&!confirmRemoval){setConfirmRemoval(true);return}
    const action=rebuild?"rebuild":"uninstall"
    void run(rebuild?"Rebuilding…":"Uninstalling…",async()=>{
      setConfirmRemoval(false)
      setSuccess("")
      setChanging(car.name)
      try{
        const failure=await preparations.current.get(car.name)
        if(failure)return
        setPrepErrors(prev=>({...prev,[car.name]:""}))
        stage(car.name,"Checking vehicle files")
        await packageJob(data.root,car.name,action)
        const current=await refresh()
        if(action!=="uninstall"){
          if(current.root!==data.root||!current.cars.some(c=>c.name===car.name&&c.installed&&(!rebuild||c.build?.status==="current")))
            throw new Error("Workshop couldn't confirm the installation. Refresh Installed vehicles.")
          setSuccess(title(car)+" rebuilt and reinstalled · Spawn as "+car.name)
        }
      }finally{setChanging("");stage(car.name,"")}
    },message=>{
      if(message.includes(data.limit_warning))setLimitReason("blocked")
      else setVehicleError({name:car.name,message})
    })
  }
  function deleteVehicle(car:Vehicle){
    if(!data)return
    void run("Deleting…",async()=>{
      setDeleting(true)
      cancelling.current=car.name
      let resume!:()=>void
      deletionGate.current=new Promise<void>(resolve=>{resume=resolve})
      try{
        await invoke("cancel_vehicle_jobs",{name:car.name})
        // Wait for cancelled workers to release files. Only an installed
        // vehicle can also appear in another preparation's fleet snapshot.
        const prep=activePrep.current
        await Promise.all([car.installed||prep===preparations.current.get(car.name)?prep:null,
          car.source&&activePreview.current===car.source&&pending.current.get(car.source)])
        if(data.packaging)await packageJob(data.root,car.name,"delete")
        else await invoke("remove_import",{name:car.source})
        preparations.current.delete(car.name)
        if(car.source){
          pending.current.delete(car.source)
          revisions.current.delete(car.source)
          setPreviewErrors(prev=>({...prev,[car.source!]:""}))
        }
        syncQueue()
        select(undefined)
        localStorage.removeItem("workshop.name.package."+car.name)
        if(car.source)localStorage.removeItem("workshop.name.import."+car.source)
        setJobErrors(prev=>{const next={...prev};delete next[car.name];return next})
        setStages(prev=>{const next={...prev};delete next[car.name];return next})
        setPrepErrors(prev=>{const next={...prev};delete next[car.name];return next})
        setPreviewErrors(prev=>{const next={...prev};if(car.source)delete next[car.source];return next})
        await refresh()
      }finally{
        cancelling.current=null
        deletionGate.current=null
        resume()
        setDeleting(false)
        deleteDialog.current?.close()
      }
    },message=>setVehicleError({name:car.name,message}))
  }
  function load(path?:string){
    void run("Opening archive",async()=>{
      const zip=path??await invoke<string|null>("choose",{folder:false})
      if(!zip)return
      navigate("Import vehicle")
      setBusy("Finding vehicles…")
      const options=await invoke<[string,boolean][]>("inspect_archive",{path:zip})
      const names=options.length===1?[options[0][0]]:await new Promise<string[]>(resolve=>{
        setChoice({options,finish:names=>{setChoice(undefined);resolve(names)}})
      })
      setBusy("Importing vehicles…")
      const added=await invoke<string[]>("import_selected",{names})
      if(!added.length)return
      const state=await refresh()
      for(const name of added){
        const imported=state.cars.find(c=>c.source===name)
        if(!imported)continue
        if(state.packaging)prepare(imported,state.root)
        if(state.previews&&!imported.missing.length)queuePreview(name)
        if(added.length===1)select(imported.name)
      }
    },setImportError)
  }
  useEffect(()=>{
    let firstLaunch=true
    try{firstLaunch=localStorage.getItem("workshop.welcome.v1")!=="done"}catch{}
    if(firstLaunch)welcome.current?.showModal()
    let showWarning=true
    try{showWarning=localStorage.getItem(saveWarningKey)!=="acknowledged"}catch{}
    if(showWarning)saveWarning.current?.showModal()
    void refresh().catch(e=>{setError(String(e));setSetupError(String(e))})
    window.addEventListener("keydown",preventPageSelection,true)
    const off=getCurrentWebview().onDragDropEvent(({payload})=>{
      if(welcome.current?.open||saveWarning.current?.open||document.querySelector(".updateDialog[open],.aboutDialog[open],.batchDialog[open]"))return
      setDrag(payload.type==="enter"||payload.type==="over")
      if(payload.type==="drop"){
        if(payload.paths.length===1)load(payload.paths[0])
        else if(!lock.current){
          navigate("Import vehicle")
          setImportError("Drop one ZIP, 7z or RAR archive at a time.")
        }
      }
    })
    return ()=>{
      window.removeEventListener("keydown",preventPageSelection,true)
      void off.then(fn=>fn())
    }
  },[])
  const dialog=useRef<HTMLDialogElement>(null)
  const origin=useRef<HTMLImageElement|null>(null)
  useLayoutEffect(()=>{
    setDraft(null)
    setConfirmRemoval(false)
    const source=origin.current
    origin.current=null
    setTuning(false)
    if(selection && dialog.current) {
      dialog.current.showModal()
      dialog.current.scrollTo(0,0)
      if(source && motion) return expandCard(source, dialog.current)
    } else dialog.current?.close()
  },[selection])
  const nav=[["Import vehicle",Upload],["All Vehicles",LayoutGrid],["Installed vehicles",CarFront],["Stock Vehicles",Library],["Settings",Settings]] as const
  const visible=(page==="All Vehicles"?cars:installed).filter(matches)
  const installJob=packages.items.find(j=>j.name===selection&&j.kind==="Install")
  const editJob=packages.items.find(j=>j.name===selection&&j.kind!=="Install")
  function jobStatus(name:string){
    const job=packages.items.find(j=>j.name===name)
    if(!job)return ""
    if(job!==packages.items[0])return job.kind+" queued"
    return stages[name]||(preparations.current.has(name)?"Waiting for preparation…":job.kind+"…")
  }
  const running=queue.filter(item=>item.running)
  const waiting=queue.filter(item=>!item.running)
  function taskList(label:string,items:QueueItem[]){
    if(!items.length)return null
    return <section className="taskGroup">
      <h3>{label} <span>{items.length}</span></h3>
      {items.map(({name,kind,running})=>{
        const car=cars.find(c=>c.name===name)
        const preview=kind==="Preview"
        const status=running?(preview?"Rendering previews…":stages[name]||(kind==="Preparation"?"Preparing vehicle…":jobStatus(name))):"Queued"
        return <button className="taskRow" key={kind+name} disabled={!car||!!busy}
          onClick={()=>select(name)}>
          <span className="taskIcon">{preview?<Camera size={21}/>:<Package size={21}/>}</span>
          <span className="taskName"><strong>{car?title(car):name}</strong><small>{kind} · {name}</small></span>
          <span className={running?"taskStatus working":"taskStatus"}>
            {running?<LoaderCircle className="spin" size={17}/>:<Clock3 size={16}/>}{status}
          </span>
          <ChevronRight size={17}/>
        </button>
      })}
    </section>
  }
  const dateKey=page==="All Vehicles"?"imported_at":"installed_at"
  visible.sort((a,b)=>(b[dateKey]??0)-(a[dateKey]??0)||a.name.localeCompare(b.name))
  function thumbnail(c:Vehicle){
    if(c.image&&(!c.source||!pending.current.has(c.source)))return <img src={c.image} alt=""/>
    if(!data?.previews||!c.source||c.missing.length)return <div className="placeholder"><CarFront size={60} strokeWidth={1.1}/></div>
    const active=rendering===c.source
    const queued=pending.current.has(c.source)
    return <span className="placeholder renderCard" role="status">
      {active||queued?<LoaderCircle className="spin" size={32}/>:<CarFront size={36}/>}
      {active?"Rendering previews…":queued?"Preview queued…":previewErrors[c.source]?"Preview failed · Open to retry":"Open to render previews"}
    </span>
  }
  const cards=(list:Vehicle[])=><div className="grid">{list.map(c=>
    <button className="card" key={c.folder} onClick={e=>{
      origin.current=e.currentTarget.querySelector("img")
      select(c.name)
    }}>
      {thumbnail(c)}
      <span className="info"><strong>{title(c)}</strong><ChevronRight size={18}/>
        <small><i className={c.missing.length||prepErrors[c.name]||jobErrors[c.name]?"warn":c.installed?"green":"gold"}/>{jobStatus(c.name)||stages[c.name]||(jobErrors[c.name]?"Task failed":changing===c.name?busy:c.missing.length?"Missing files":c.installed?"Installed":c.package?"Not installed":"Imported")}<em/>{c.name}</small></span>
    </button>)}</div>
  const notice=(message:string,dismiss:()=>void)=>message&&<div role="alert">{message}<button onClick={dismiss} aria-label="Dismiss"><X size={17}/></button></div>
  const preparing=running.some(item=>item.name===selection&&item.kind==="Preparation")
  const labOpen=tuning==="open"
  const canTune=selected?.sourceReady&&!selected.dimensions&&data?.packaging
  const tabs=canTune&&<div className="vehicleTabs" role="group" aria-label="Vehicle view">
    <button aria-pressed={!labOpen} disabled={!!busy} onClick={()=>{if(labOpen)setTuning("hidden")}}><CarFront size={17}/>Overview</button>
    <button aria-pressed={labOpen} disabled={!!busy||selected.build?.status==="newer"||(selected.installed&&!data.online)}
      onClick={()=>{setTuning("open")}}><SlidersHorizontal size={16}/>Tune Car</button>
  </div>
  const toast=success&&<div className="installedToast" role="status"><CheckCheck size={22}/><strong>{success}</strong>
    <button onClick={()=>setSuccess("")} aria-label="Dismiss installation notice"><X size={17}/></button></div>
  return <><aside>
    <div className="brand"><img src="/garage.svg" alt=""/><strong>Vehicle Workshop</strong><span>VI Vehicle Manager</span></div>
    <nav>{nav.map(([label,Icon])=>label==="Stock Vehicles"?
      <div key={label} className="stockNav">
        <button className={page===label?"active":""} aria-expanded={page===label&&stockOpen}
          aria-controls="stockCategories" onClick={()=>{
            if(page!==label){navigate(label);setStockOpen(true)}
            else setStockOpen(open=>!open)
          }}>
          <Icon size={21}/>{label}<ChevronRight className="stockArrow" size={18}/>
        </button>
        <div id="stockCategories" hidden={page!==label||!stockOpen}>
          {stockCategories.map(({value,label,count})=>
            <button key={value} aria-pressed={category===value} onClick={()=>filterStock(value)}>
              {label}<span>{count}</span>
            </button>)}
        </div>
      </div>:
      <button key={label} onClick={()=>navigate(label)} className={page===label?"active":""}>
        <Icon size={21}/>{label}{label==="All Vehicles"?<b>{cars.length}</b>:label==="Installed vehicles"&&<b>{installed.length}</b>}
      </button>)}</nav>
    <nav className="queueNav" aria-label="Background tasks">
      <button className={page==="Queue"?"active":""} aria-current={page==="Queue"?"page":undefined}
        onClick={()=>navigate("Queue")}>
        {running.length?<LoaderCircle className="spin" size={21}/>:<ListOrdered size={21}/>}
        Queue{!!queue.length&&<b>{queue.length}</b>}{Object.values(jobErrors).some(Boolean)&&<b title="Task failed">!</b>}
      </button>
    </nav>
    <About updates={updates} viewUpdates={()=>{
      navigate("Settings")
      updates.setReviewing(true)
    }}/>
  </aside>
  <main>
    {!selected&&notice(error,()=>setError(""))}
    {!selected&&notice(pluginWarning,()=>setPluginWarning(""))}
    {!selected&&page==="Import vehicle"&&notice(importError,()=>setImportError(""))}
    {page==="Queue"?<section className="queuePage">
      <h2>Queue</h2>
      <p role="status">{queue.length?running.length+" running · "+waiting.length+" waiting":"No background tasks"}</p>
      {taskList("In progress",running)}
      {taskList("Waiting",waiting)}
      {Object.entries(jobErrors).map(([name,message])=>message&&<div key={name}>
        {notice(name+" · "+message,()=>setJobErrors(prev=>({...prev,[name]:""})))}
      </div>)}
      {!queue.length&&!Object.values(jobErrors).some(Boolean)&&<article className="emptyQueue">
        <CheckCheck size={38} strokeWidth={1.6}/>
        <h3>Queue is empty</h3>
        <p>Installs, tuning, plate changes, vehicle preparation and previews appear here.</p>
        <button className="outline" onClick={()=>navigate("Import vehicle")}><Upload size={17}/>Import vehicle</button>
      </article>}
    </section>:page==="Stock Vehicles"?<Stock category={category} setCategory={filterStock} motion={motion} expand={expandCard}/>:page==="Settings"?<>
      <h2>Settings</h2>
      <Updates updates={updates} busy={exclusive} queued={queue.length>0} run={run}/>
      <ViseUpdates key={JSON.stringify([data?.runner,data?.launcher,data?.vise_version])}
        folder={data?.runner} detected={!!data?.launcher} current={data?.vise_version}
        busy={exclusive} queued={queue.length>0} run={run} refresh={refresh}
        openSetup={()=>{setSetupError("");welcome.current?.showModal()}}/>
      <article><h3>GTA VI game files</h3><p>Workshop reads local registration data from GTA VI 1.0.2.1.</p>
        <button className="outline" disabled={exclusive} onClick={()=>run("Choosing game",async()=>{if(await invoke<boolean>("stock_store",{choose:true}))await refresh()})}><FolderOpen size={18}/>Choose game folder</button></article>
      <article><h3>Conversion</h3><p>VISE packaging {data?.packaging?"available":"unavailable"} · Gallery rendering {data?.previews?"available":"unavailable"}</p></article>
      <RebuildAll data={data} busy={exclusive} queued={queue.length>0} run={run} refresh={refresh} stages={stages}
        rebuild={async(root,name)=>{
          setPrepErrors(prev=>({...prev,[name]:""}))
          try{await packageJob(root,name,"rebuild")}finally{stage(name,"")}
        }}/>
      <RendererOptions/>
      <PreviewOptions sample={cars.find(c=>c.image&&c.package)??cars.find(c=>c.image)} angle={angle} onChange={view=>{
        try{
          localStorage.setItem(angleKey,view)
          setAngle(view)
          void refresh().catch(e=>setError(String(e)))
        }catch{setError("Workshop could not save the gallery preference.")}
      }}/>
      <article><label className="motionSetting"><input type="checkbox" checked={motion}
        onChange={e=>{setMotion(e.target.checked);localStorage.setItem("workshop.motion",e.target.checked?"on":"off")}}/>
        Animate vehicle previews</label></article>
      <article><h3>VISE vehicles folder</h3><p>{data?.launcher===data?.root?data?.manual?"Using the selected runner folder.":"Using your launcher settings.":data?.launcher?"Custom folder active. Launcher vehicles folder is "+data.launcher:"Check the runner folder and make sure vise-vfs is installed and enabled in VISE."}</p>
        <code>{data?.root}</code><button className="outline" disabled={exclusive} onClick={()=>run("Choosing folder",async()=>{await invoke("choose",{folder:true});await refresh()})}><FolderOpen size={18}/>Choose folder</button>
        {data?.launcher && data.root!==data.launcher && <button className="outline" disabled={exclusive} onClick={()=>run("Detecting launcher",async()=>{await invoke("use_launcher");await refresh()})}>Use regular launcher</button>}
      </article>
      {data?.launcher && data.launcher===data.root && <article><h3>Install a prepared collection</h3>
        <p>Close the game. Choose a trusted Workshop mods folder with vehicles and registration. Requires an empty VISE stream folder.</p>
        <button className="outline" disabled={exclusive} onClick={()=>run("Installing collection...",async()=>{
          setSuccess("")
          setCollection("")
          const result=await invoke<[number,string|null]|null>("install_collection",{root:data.root})
          if(result!==null){
            const [count,warning]=result
            if(warning)setPluginWarning(warning)
            const current=await refresh()
            if(current.root!==data.root||current.cars.filter(c=>c.installed).length<count)throw new Error("Check Installed vehicles to confirm this collection.")
            setCollection("Installed "+count+" vehicles."+(warning?"":" Start the game normally."))
            setSuccess(count+" vehicles installed")
            if(count===current.vehicle_limit)setLimitReason("reached")
          }
        },message=>{
          if(message.includes(data.limit_warning))setLimitReason("collection")
          else setError(message)
        })}>Install collection</button>
        {collection&&<p role="status">{collection}</p>}
      </article>}
      <article><h3>Import library</h3><p>Extracted source files and previews stay separate from your game.</p><code>{data?.library}</code></article>
      <article><details><summary>Stock photo reader · Third-party notices</summary><pre style={{whiteSpace:"pre-wrap"}}>{pictureNotices}</pre></details></article>
    </>:<>
    {page==="Import vehicle"&&<section className="hero">
      <div className="drop">
        {busy?<LoaderCircle className="spin" size={54}/>:<Upload size={58} strokeWidth={1.65}/>}
        <h1>{busy||"Drop a ZIP, 7z or RAR here"}</h1>
        <button disabled={!!busy} className="outline" onClick={()=>load()}>Browse files</button>
        <p>GTA V add-on RPF or loose vehicle files.</p>
      </div>
      <div className="art"><div className="neon">Import A Vehicle</div>
        <div className="caption"><strong>READY TO IMPORT</strong><span>Local library · No game files changed</span></div>
      </div>
    </section>}
    {page==="Import vehicle"&&cars.some(c=>c.source&&!c.installed)&&<>
      <div className="bar"><h2>Imports</h2></div>{cards(cars.filter(c=>c.source&&!c.installed))}
    </>}
    <div className="bar"><h2>{page==="All Vehicles"?page:"Installed vehicles"}{page==="Installed vehicles"&&data&&<small className="fleetCount">{installed.length} / {data.vehicle_limit}</small>}</h2>
      <label><Search size={18}/><input aria-label={page==="All Vehicles"?"Search all vehicles":"Search installed vehicles"} placeholder="Search vehicles..." value={query} onChange={e=>setQuery(e.target.value)}/></label>
      <button className="refresh" title="Refresh from disk" aria-label="Refresh from disk" onClick={()=>run("Refreshing",async()=>{await refresh()})}><RefreshCw size={17}/></button>
      {page==="Import vehicle"&&<button className="outline" onClick={()=>{setPage("Installed vehicles");document.querySelector("main")?.scrollTo(0,0)}}>View all <ChevronRight size={16}/></button>}
    </div>
    {data&&!data.packaging&&<p>To install vehicles, go to Settings → GTA VI game files and choose your GTA VI 1.0.2.1 folder.</p>}
    {data?.packaging&&!data.online&&<p>Vehicles folder unavailable. Choose the VISE folder in Settings.</p>}
    {visible.length?cards(visible.slice(0,page==="Import vehicle"?3:undefined)):<p>{data?"No matching vehicles.":"Reading packages…"}</p>}
    </>}
  </main>
  {choice&&<ImportChooser {...choice}/>}
  {data&&limitReason&&<VehicleLimit data={data} reason={limitReason} dismiss={()=>setLimitReason(undefined)}/>}
  <dialog className={"details vehicleDetails"+(canTune?" hasTabs":"")} ref={dialog} aria-label={selected?title(selected):undefined}
    onCancel={e=>{if(deleting||(labOpen&&busy))e.preventDefault();else if(labOpen&&e.target===e.currentTarget){e.preventDefault();setTuning("hidden")}else if(draft!==null && e.target===e.currentTarget){e.preventDefault();setDraft(null)}}}
    onClose={e=>{if(e.target===e.currentTarget)select(undefined)}}>
    {selected&&<>
      {toast}
      <button className="close" aria-label="Close" disabled={labOpen&&!!busy} onClick={()=>select(undefined)}><X/></button>
      {draft===null?<div className="vehicleTitle">
        {canTune&&<div className="labPhoto">{selected.image?<img src={selected.image} alt=""/>:<CarFront size={32}/>}</div>}
        <div className="vehicleIdentity">
          <h2 title={title(selected)}>{title(selected)}</h2>
          <span>{!data?.packaging?selected.name:!data.online?"Select a VISE vehicles folder in Settings.":(selected.installed?"Installed":"Not installed")+" · "+selected.name}</span>
        </div>
        <button className="editName" title="Edit name" disabled={!!busy} onClick={()=>setDraft(title(selected))}><Pencil size={16}/>Edit name</button>
        {data?.previews&&selected.source&&selected.image&&!selected.missing.length&&!confirmRemoval&&
          <button className="editName" title="Regenerate previews" aria-label="Regenerate previews"
            disabled={!!busy||pending.current.has(selected.source)} onClick={()=>replaceGallery.current?.showModal()}>
            <RefreshCw size={16} className={pending.current.has(selected.source)?"spin":""}/>
          </button>}
        {!labOpen&&!confirmRemoval&&selected.installed&&selected.build?.status==="current"&&selected.sourceReady&&data?.online&&data.packaging&&
          <button className="editName" title="Rebuild and reinstall" aria-label="Rebuild and reinstall"
            disabled={exclusive} onClick={()=>rebuildDialog.current?.showModal()}><Wrench size={16}/>Rebuild</button>}
        {!confirmRemoval&&<button className="deleteVehicle" title="Delete" disabled={exclusive||(!!selected.package&&(!data?.online||!data?.packaging))}
          onClick={()=>deleteDialog.current?.showModal()}><Trash2 size={16}/>Delete</button>}
        {confirmRemoval&&<button className="cancelRemoval" onClick={()=>setConfirmRemoval(false)}>Cancel</button>}
        {data?.packaging&&<button className={selected.installed?"outline action remove":"action install"}
          disabled={!!busy||!!installJob||(selected.installed&&writing)||!data?.online||(!selected.installed&&!!selected.missing.length)}
          onClick={()=>{if(labOpen)setTuning("hidden");changePackage(selected)}}>
          {installJob?installJob===packages.items[0]?<><LoaderCircle className="spin" size={17}/>Installing…</>:<><Clock3 size={17}/>Queued</>:changing===selected.name?<><LoaderCircle className="spin" size={17}/>{busy}</>:selected.installed?confirmRemoval?"Confirm uninstall":"Uninstall":"Install"}
        </button>}
        {!confirmRemoval&&tabs}
      </div>:<form className="vehicleTitle" onSubmit={e=>{e.preventDefault();rename(selected,draft)}}>
        <input aria-label="Display name" autoFocus onFocus={e=>e.target.select()} maxLength={80}
          value={draft} onChange={e=>setDraft(e.target.value)}/>
        <button className="outline" disabled={!draft.trim()}>Save</button>
        <button type="button" onClick={()=>setDraft(null)}>Cancel</button>
        {names[nameKey(selected)]&&<button type="button" onClick={()=>rename(selected,"")}>Reset name</button>}
      </form>}
      {jobErrors[selected.name]&&notice(jobErrors[selected.name],()=>setJobErrors(prev=>({...prev,[selected.name]:""})))}
      {labOpen&&selected.source&&previewErrors[selected.source]&&<div role="alert" className="plateRetry">
        {revisions.current.get(selected.source)?.vehicleUpdated?"Vehicle updated. ":""}Gallery render failed. {previewErrors[selected.source]}
        <button className="outline" onClick={()=>queuePreview(selected.source!)}>Retry gallery</button>
      </div>}
      {!labOpen&&<article>
        {confirmRemoval&&<p>Remove from VISE? The package will be saved for reinstall.</p>}
        {confirmRemoval&&<p className="saveRisk" role="alert">If you registered this vehicle in-game, uninstalling it can corrupt your save and prevent it from loading. Cancel if it’s registered.</p>}
        {!confirmRemoval&&changing!==selected.name&&<PackageNotice car={selected}
          ready={!!data?.online&&data.packaging} busy={exclusive} review={()=>rebuildDialog.current?.showModal()}/>}
        {(preparing||installJob||editJob||changing===selected.name)&&<div className="packageStage" role="status">
          <LoaderCircle className="spin" size={16}/>
          {jobStatus(selected.name)||stages[selected.name]||"Waiting to install…"}
        </div>}
        {prepErrors[selected.name]&&<div role="alert">{prepErrors[selected.name]}</div>}
        {selected.image&&selected.source&&previewErrors[selected.source]&&<div role="alert">{previewErrors[selected.source]}
          <button className="outline" onClick={()=>queuePreview(selected.source!)}>Retry gallery</button></div>}
        {vehicleError?.name===selected.name&&notice(vehicleError.message,()=>setVehicleError(undefined))}
        {notice(pluginWarning,()=>setPluginWarning(""))}
        {previewSource ? previewErrors[previewSource]
          ? <div role="alert">{previewErrors[previewSource]} Reopen this vehicle to retry.</div>
          : <div className="gallery">
              <div className="stage rendering" role="status"><LoaderCircle className="spin" size={36}/>
                {rendering===previewSource?"Rendering previews…":"Preview queued…"}
              </div>
              <div className="angles pending" aria-hidden="true"><div/><div/><div/></div>
            </div>
          : !selected.image&&!data?.previews?null:<Gallery key={selected.name+":"+galleryKeys[selected.source??""]} preferred={angle} car={{name:selected.usePackageGallery?selected.name:selected.source??selected.name,
              installed:!selected.source||!!selected.usePackageGallery,image:selected.image}} title={title(selected)}/>}
        {selected.dimensions && <p className="measurements" title="Approximate dimensions of the visible model">
          Length {selected.dimensions.metres[1].toFixed(2)} m · {selected.dimensions.kind==="aircraft"?"Span":"Width"} {selected.dimensions.metres[0].toFixed(2)} m · Height {selected.dimensions.metres[2].toFixed(2)} m
        </p>}
        <h2 className="fileHeader">{selected.installed?"Installed files":selected.package?"Saved package":"Source files"}</h2>
        {selected.missing.length>0&&<p className="missing">Missing {selected.missing.join(", ")}</p>}
        <code>{selected.folder}</code>
        <ul>{selected.files.map(file=><li key={file}>{file}</li>)}</ul>
      </article>}
      {tuning&&<div hidden={!labOpen} className="labView">
        <TuneCar key={selected.name+":"+(editVersions[selected.name]??0)} name={selected.name} visible={labOpen} installed={selected.installed}
          opponents={cars.filter(c=>c.sourceReady&&!c.dimensions&&c.name!==selected.name).map(c=>({name:c.name,title:title(c)}))}
          busy={!!busy||!!editJob} queued={editJob?.changes}
          stage={editJob&&editJob!==packages.items[0]?editJob.kind+" queued":jobStatus(selected.name)||stages[selected.name]}
          apply={changes=>enqueueVehicle(selected,changes)}/>
      </div>}
      <dialog className="rebuildDialog" ref={rebuildDialog} aria-labelledby="rebuildTitle" aria-describedby="rebuildRisk">
        <article>
          <h2 id="rebuildTitle">Rebuild {title(selected)}?</h2>
          <p>Close the game first. Workshop will convert the original import again and replace the installed package. Your spawn ID and gallery will stay the same.</p>
          <p className="saveRisk" id="rebuildRisk">Back up your saves. Replacing a registered vehicle can prevent a save from loading. Cancel if you registered it or you’re unsure.</p>
          <div className="choiceActions">
            <button onClick={()=>rebuildDialog.current?.close()}>Cancel</button>
            <button disabled={!!busy} onClick={()=>{rebuildDialog.current?.close();changePackage(selected,true)}}>Rebuild and reinstall</button>
          </div>
        </article>
      </dialog>
      <dialog className="deleteDialog" ref={replaceGallery} aria-labelledby="replaceTitle">
        <article>
          <h2 id="replaceTitle">Regenerate previews?</h2>
          <p>Workshop will replace all four gallery views for {title(selected)}. This includes any saved Blender renders. Your installed vehicle will stay unchanged.</p>
          <div className="choiceActions">
            <button onClick={()=>replaceGallery.current?.close()}>Cancel</button>
            <button onClick={()=>{replaceGallery.current?.close();if(selected.source)queuePreview(selected.source)}}>Regenerate</button>
          </div>
        </article>
      </dialog>
      <dialog className="deleteDialog" ref={deleteDialog} aria-labelledby="deleteTitle" aria-describedby="deleteRisk"
        onCancel={e=>{if(deleting)e.preventDefault()}}>
        <article>
          <h2 id="deleteTitle">Delete {title(selected)}?</h2>
          <p id="deleteRisk" className="saveRisk"><strong>Did you register this vehicle in-game?</strong> Deleting a registered vehicle can corrupt your save and prevent it from loading. Choose Cancel if you registered it or you’re unsure.</p>
          <p>{selected.installed?"Workshop will uninstall "+selected.name+" from VISE. ":""}This permanently removes the imported files, previews, converted package and saved name. Your original archive will stay untouched.</p>
          <p>This cannot be undone.</p>
          {deleting&&<p role="status">{activePrep.current===preparations.current.get(selected.name)||activePreview.current===selected.source?"Stopping vehicle jobs…":"Removing vehicle…"}</p>}
          <div className="choiceActions">
            <button disabled={deleting} onClick={()=>deleteDialog.current?.close()}>Cancel</button>
            <button disabled={deleting} onClick={()=>deleteVehicle(selected)}>
              {deleting?<LoaderCircle className="spin" size={17}/>:<Trash2 size={17}/>}
              {deleting?"Deleting…":"Delete permanently"}
            </button>
          </div>
        </article>
      </dialog>
    </>}
  </dialog>
  {!selected&&toast}
  <dialog className="saveWarning" ref={saveWarning} aria-labelledby="saveTitle" aria-describedby="saveAdvice"
    onCancel={e=>e.preventDefault()}>
    <article>
      <h2 id="saveTitle">Protect your game save</h2>
      <div id="saveAdvice">
        <p className="saveRisk"><strong>Do not register Workshop vehicles as your own in GTA VI.</strong> Deleting or uninstalling a registered vehicle can corrupt your save and prevent it from loading.</p>
        <p>Future Workshop updates could also cause problems with your save. Back up your saves before using or updating Workshop.</p>
      </div>
      <div className="choiceActions"><button onClick={acknowledgeSaveWarning}>I understand</button></div>
    </article>
  </dialog>
  <dialog className="welcome" ref={welcome} aria-labelledby="welcomeTitle" onCancel={e=>{e.preventDefault();finishWelcome()}}>
    <header><img src="/garage.svg" alt=""/><h1 id="welcomeTitle">Welcome to Vehicle Workshop</h1>
      <p>Get ready to bring your vehicles into GTA VI.</p></header>
    <article>
      {!data?<p>Checking your installation…</p>:<>
        <div className="setupLine"><strong>VODKA, VIctory Suspect or Darner</strong><span>{data.runner?data.manual?"Selected":"Detected":"Folder needed"}</span></div>
        {data.runner?<code>{data.runner}</code>:<p>Choose the installation folder containing vodka.exe, victory-suspect.exe or darner.exe.</p>}
        <div className="setupActions">
          <button className="outline" disabled={!!busy} onClick={()=>setupAction("Choosing folder…","choose_runner")}><FolderOpen size={17}/>{data.runner?"Change folder":"Locate runner"}</button>
          {data.manual&&<button disabled={!!busy} onClick={()=>setupAction("Detecting…","use_launcher")}>Use launcher settings</button>}
        </div>
        {data.manual&&<p>Workshop will use this folder. Select the same runner in your launcher.</p>}
        {data.runner&&<>
          <div className="setupLine"><strong>VISE</strong><span>{data.launcher?data.vise_version?"v"+data.vise_version:"Detected":"Setup needed"}</span></div>
          <p><strong>Required for vehicle streaming</strong> · Enable <strong>vise-vfs</strong> in VISE and keep it enabled when you play. Without it, GTA VI won't load your installed vehicles.</p>
          {data.launcher?<><p>{data.root===data.launcher?"Workshop found the VISE streaming plugin.":"A custom vehicles folder is active. Review it in Settings."}</p>
            <p>Close the game before installing or updating plugins.</p>
            {(["browser","vtol"] as const).map(plugin=>{
              const state=data[plugin]
              const label=plugin==="browser"?"Workshop menu":"VTOL switch"
              const action=state==="different"?"Update":"Install"
              return <div key={plugin}>
                <div className="setupLine"><strong>{label}</strong><span>{state==="installed"?"Installed":state==="different"?"Different version":"Not installed"}</span></div>
                <p>{plugin==="browser"?"Browse vehicles and use Spawn inside from the VISE menu.":
                  "Switch flight modes with E or hold L3 for 0.65 seconds. Workshop installs this plugin automatically with supported aircraft."}</p>
                {state!=="installed"&&<button className="outline" disabled={!!busy}
                  onClick={()=>setupAction(action==="Update"?"Updating plugin…":"Installing plugin…","install_plugin",plugin)}>{action} {label}</button>}
              </div>
            })}
          </>:<>
            <p>Close the game. Workshop will download the latest stable VISE release from GitHub, verify it and run its installer with the VISE menu in the folder above. Workshop will also install the VTOL switch.</p>
            <button className="setupPrimary" disabled={!!busy} onClick={()=>setupAction("Installing VISE…","install_vise")}>Download &amp; install VISE</button>
          </>}
        </>}
      </>}
      {busy&&<p role="status"><LoaderCircle className="spin" size={16}/> {busy}</p>}
      {notice(setupError,()=>setSetupError(""))}
      <footer><button disabled={!!busy} onClick={()=>setupAction("Checking…")}><RefreshCw size={16}/>Check again</button>
        <button className={data?.launcher?"setupPrimary":"outline"} disabled={!!busy} onClick={finishWelcome}>{data?.launcher?"Open Workshop":"Skip for now"}<ChevronRight size={16}/></button>
      </footer>
    </article>
  </dialog>
  {drag&&<div className="overlay"><Upload size={60}/>Drop a ZIP, 7z or RAR here</div>}
  </>
}

createRoot(document.getElementById("root")!).render(<Workshop/>)
