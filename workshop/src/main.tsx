import { useEffect, useLayoutEffect, useRef, useState } from "react"
import { createRoot } from "react-dom/client"
import { Channel, invoke } from "@tauri-apps/api/core"
import pictureNotices from "../src-tauri/vendor/vise/PREVIEW_NOTICES.md?raw"
import { getCurrentWebview } from "@tauri-apps/api/webview"
import { Camera, CarFront, CheckCheck, ChevronRight, Clock3, FolderOpen, LayoutGrid, Library, ListOrdered, LoaderCircle, Package, Pencil, RefreshCw, RotateCcw, Search, Settings, Trash2, Upload, Wrench, X } from "lucide-react"
import { Check, Disc3, Download, ListChecks, SlidersHorizontal } from "lucide-react"
import { PreviewRevision } from "./previewRevision"
import { VehicleQueue, type VehicleJob } from "./vehicleQueue"
import { TuneCar, type Changes } from "./TuneCar"
import { useTranslation } from "react-i18next"
import { supportedLanguages, type SupportedLanguage } from "./i18n"
import { Stock, stockCategories, stockCategoryLabel } from "./Stock"
import { Updates, ViseUpdates, useUpdates, installedVersion } from "./Updates"
import { About } from "./About"
import { Wheels } from "./Wheels"
import { RebuildAll } from "./RebuildAll"
import type { Batch } from "./rebuild"
import "./style.css"
import { Gallery, PreviewImage } from "./Gallery"
import { Features, useFeatures } from "./Features"
import { displayAngle, receiveFrame, views, type Angle, type Frames } from "./previewFrames"

type PackageBuild = {status:"unknown"} | {status:"older"|"current"|"newer";version:string}
type Vehicle = {name:string; imported_at:number; installed_at?:number; files:string[]; missing:string[]; image:string|null; folder:string; installed:boolean; package:boolean; build?:PackageBuild; source?:string; sourceReady?:boolean; usePackageGallery?:boolean; dimensions?:{kind:"aircraft"|"bike"|"boat";metres:[number,number,number]}|null}
type PluginState = "missing"|"installed"|"different"
type Gameconfig = {status:"missing"|"unreadable"|"browser"}|{status:"override";pool:number}
type ProxyMode = "system"|"custom"|"none"
type ProxySettings = {mode:ProxyMode; custom_url:string}
type Dashboard = {gameconfig:Gameconfig; current_limit:number; vehicle_limit:number; expanded_limit:number; limit_warning:string; browser:PluginState; vtol:PluginState; runner:string|null; bogdy:boolean; vise_version:string|null; manual:boolean; launcher:string|null; root:string; library:string; shared_textures:string; shared_texture_files:number; proxy:ProxySettings; online:boolean; cars:Vehicle[]; packaging:boolean; previews:boolean}
type Page = "Import vehicle"|"Installed vehicles"|"All Vehicles"|"Wheels"|"Stock Vehicles"|"Settings"|"Queue"
type VehicleList = "imports"|"installed"|"all"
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
  const { t } = useTranslation()
  const build=car.build
  if(!build||build.status==="current")return null
  const subject=car.installed?t("vehicle.packageNotice.thisInstallation"):t("vehicle.packageNotice.thisPackage")
  const newer=build.status==="newer"
  return <div className="packageNotice">
    <div>
      <strong>{build.status==="unknown"?t("vehicle.packageNotice.unknownVersion", { subject }):
        newer?t("vehicle.packageNotice.newerVersion", { subject, version: build.version }):t("vehicle.packageNotice.olderVersion", { subject, version: build.version })}</strong>
      <p>{newer?t("vehicle.packageNotice.updateWorkshop"):
        !car.sourceReady?(car.source?t("vehicle.packageNotice.restoreMissing"):
          t("vehicle.packageNotice.importOriginal", { version: installedVersion }))+(car.installed?"":t("vehicle.packageNotice.useSavedAsIs")):
        !ready?t("vehicle.packageNotice.checkSettings"):
        car.installed?t("vehicle.packageNotice.rebuildToFix", { version: installedVersion }):
        t("vehicle.packageNotice.installWillRebuild", { version: installedVersion })}</p>
    </div>
    {car.installed&&!newer&&car.sourceReady&&ready&&
      <button className="outline" disabled={busy} onClick={review}><RefreshCw size={16}/>{t("common.rebuildAndReinstall")}</button>}
  </div>
}

type ArchiveChoice = {options:[string,boolean][]; finish:(names:string[])=>void}

function ImportChooser({options,finish}:ArchiveChoice){
  const { t } = useTranslation()
  const dialog=useRef<HTMLDialogElement>(null)
  const available=options.filter(([,exists])=>!exists).map(([name])=>name)
  const [checked,setChecked]=useState(()=>new Set(available))
  const all=checked.size===available.length
  useLayoutEffect(()=>{dialog.current?.showModal()},[])
  return <dialog className="importChooser" ref={dialog} aria-labelledby="chooseVehicles"
    onCancel={e=>{e.preventDefault();finish([])}}>
    <article>
      <h2 id="chooseVehicles">{t("import.chooserTitle")}</h2>
      <div className="choiceSummary">
        <span>{t("import.chooserSummary", { selected: checked.size, total: options.length })}</span>
        {!!available.length&&<button onClick={()=>setChecked(new Set(all?[]:available))}>{all?t("import.clearAll"):t("import.selectAll")}</button>}
      </div>
      <div className="choiceRows">{options.map(([name,exists])=>
        <label key={name}>
          <input type="checkbox" disabled={exists} checked={checked.has(name)}
            onChange={e=>{
              const next=new Set(checked)
              if(e.target.checked)next.add(name);else next.delete(name)
              setChecked(next)
            }}/>
          <span>{name}</span>{exists&&<small>{t("import.alreadyImported")}</small>}
        </label>)}</div>
      <div className="choiceActions">
        <button onClick={()=>finish([])}>{t("common.cancel")}</button>
        <button disabled={!checked.size} onClick={()=>finish(available.filter(n=>checked.has(n)))}><Upload size={17}/>{t("import.importButton")}</button>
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
const wheelWidthKey="workshop.wheelWidthPct"
const modRenderThreadsKey="workshop.modRenderThreads"
function readModRenderThreads():number {
  const saved=Number(localStorage.getItem(modRenderThreadsKey))
  return Number.isInteger(saved)&&saved>=1&&saved<=16?saved:4
}
function ModRenderThreadsOptions(){
  const { t } = useTranslation()
  const [threads,setThreads]=useState(readModRenderThreads)
  const [failed,setFailed]=useState(false)
  const save=(value:number)=>{
    const next=Math.min(16,Math.max(1,Math.round(value)))
    if(!Number.isFinite(next))return
    try{ localStorage.setItem(modRenderThreadsKey,String(next)); setThreads(next); setFailed(false) }
    catch{ setFailed(true) }
  }
  return <article>
    <h3 id="modRenderThreadsLabel">{t("settings.modRenderThreads.title")}</h3>
    <p>{t("settings.modRenderThreads.description")}</p>
    <div className="wheelWidthRow">
      <input type="range" min={1} max={16} step={1} value={threads}
        aria-labelledby="modRenderThreadsLabel" onChange={e=>save(Number(e.target.value))}/>
      <label className="wheelWidthInput">
        <input type="number" min={1} max={16} step={1} value={threads}
          aria-label={t("settings.modRenderThreads.ariaLabel")}
          onChange={e=>{const n=Number(e.target.value);if(n>=1&&n<=16)save(n)}}/>
      </label>
      <button className="outline" disabled={threads===4} title={t("settings.modRenderThreads.reset")}
        onClick={()=>save(4)}><RotateCcw size={16}/>{t("settings.modRenderThreads.reset")}</button>
    </div>
    {failed&&<p role="alert">{t("settings.modRenderThreads.saveFailed")}</p>}
  </article>
}
function readWheelWidthPct():number {
  const saved=Number(localStorage.getItem(wheelWidthKey))
  return Number.isInteger(saved)&&saved>=50&&saved<=150?saved:100
}
function WheelWidthOptions(){
  const { t } = useTranslation()
  const [pct,setPct]=useState(readWheelWidthPct)
  const [failed,setFailed]=useState(false)
  const save=(value:number)=>{
    const next=Math.min(150,Math.max(50,Math.round(value)))
    if(!Number.isFinite(next))return
    try{ localStorage.setItem(wheelWidthKey,String(next)); setPct(next); setFailed(false) }
    catch{ setFailed(true) }
  }
  return <article>
    <h3 id="wheelWidthLabel">{t("settings.wheelWidth.title")}</h3>
    <p>{t("settings.wheelWidth.description")}</p>
    <div className="wheelWidthRow">
      <input type="range" min={50} max={150} step={1} value={pct}
        aria-labelledby="wheelWidthLabel" onChange={e=>save(Number(e.target.value))}/>
      <label className="wheelWidthInput">
        <input type="number" min={50} max={150} step={1} value={pct}
          aria-label={t("settings.wheelWidth.ariaLabel")}
          onChange={e=>{const n=Number(e.target.value);if(n>=50&&n<=150)save(n)}}/>
        <span>%</span>
      </label>
      <button className="outline" disabled={pct===100} title={t("settings.wheelWidth.reset")}
        onClick={()=>save(100)}><RotateCcw size={16}/>{t("settings.wheelWidth.reset")}</button>
    </div>
    {failed&&<p role="alert">{t("settings.wheelWidth.saveFailed")}</p>}
  </article>
}
type Renderer="auto"|"cpu"|"rust"
function readRenderer():Renderer {
  const saved=localStorage.getItem(rendererKey)
  return saved==="cpu"||saved==="rust"?saved:"auto"
}
function LanguageOptions(){
  const { t, i18n } = useTranslation()
  return <article>
    <h3 id="languageLabel">{t("settings.language.title")}</h3>
    <p>{t("settings.language.description")}</p>
    <div className="rendererChoices" role="radiogroup" aria-labelledby="languageLabel">
      {supportedLanguages.map(({code,label})=>
        <label key={code} lang={code}>
          <input type="radio" name="language" checked={i18n.language===code} onChange={()=>void i18n.changeLanguage(code as SupportedLanguage)}/>
          <span>{label}</span>
        </label>)}
    </div>
  </article>
}

function RendererOptions(){
  const { t } = useTranslation()
  const [renderer,setRenderer]=useState(readRenderer)
  const [failed,setFailed]=useState(false)
  const save=(choice:Renderer)=>{
    try{ localStorage.setItem(rendererKey,choice); setRenderer(choice); setFailed(false) }
    catch{ setFailed(true) }
  }
  return <article>
    <h3 id="rendererLabel">{t("settings.renderer.title")}</h3>
    <p>{t("settings.renderer.description")}</p>
    <div className="rendererChoices" role="radiogroup" aria-labelledby="rendererLabel">
      <label><input type="radio" name="renderer" checked={renderer!=="rust"} onChange={()=>save("auto")}/>
        <span>{t("settings.renderer.cycles")}<small>{t("settings.renderer.cyclesDesc")}</small></span></label>
      <label><input type="radio" name="renderer" checked={renderer==="rust"} onChange={()=>save("rust")}/>
        <span>{t("settings.renderer.rust")}<small>{t("settings.renderer.rustDesc")}</small></span></label>
    </div>
    {renderer!=="rust"&&<label className="gpuChoice"><input type="checkbox" checked={renderer==="auto"}
      onChange={e=>save(e.target.checked?"auto":"cpu")}/>{t("settings.renderer.useGpu")}
      <small>{renderer==="auto"?t("settings.renderer.gpuAuto"):t("settings.renderer.gpuCpuOnly")}</small></label>}
    {failed&&<p role="alert">{t("settings.renderer.saveFailed")}</p>}
  </article>
}
const readAngle=()=>views.find(v=>v.view===localStorage.getItem(angleKey))?.view??"quarter"

function PreviewOptions({sample,angle,onChange}:{sample?:Vehicle;angle:Angle;onChange:(a:Angle)=>void}){
  const { t } = useTranslation()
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
  return <article><h3 id="angleLabel">{t("settings.galleryPreview.title")}</h3>
    <p>{t("settings.galleryPreview.description")}</p>
    <div className="previewOptions" role="radiogroup" aria-labelledby="angleLabel">
      {views.map(({view,labelKey})=><label key={view}>
        {photos[view]?<img src={photos[view]} alt=""/>:<div className="placeholder"><CarFront/></div>}
        <span><input type="radio" name="previewAngle" checked={angle===view} onChange={()=>onChange(view)}/>{t(labelKey)}</span>
      </label>)}
    </div>
  </article>
}

type LimitReason = "reached" | "blocked" | "collection"
function GameconfigStatus({data}:{data:Dashboard}){
  const { t } = useTranslation()
  const config=data.gameconfig
  if(config.status==="browser")return <>
    <p>{t("settings.gameconfig.browser",{limit:data.vehicle_limit})}</p>
    {data.current_limit<data.vehicle_limit&&<p>{t("settings.gameconfig.pending")}</p>}
  </>
  if(config.status==="override")return <p>{t("settings.gameconfig.active",{pool:config.pool,limit:data.vehicle_limit})}</p>
  if(config.status==="unreadable")return <p role="alert">{t("settings.gameconfig.unreadable",{limit:data.vehicle_limit})}</p>
  return <p>{t("settings.gameconfig.description",{stock:data.vehicle_limit,limit:data.expanded_limit})}</p>
}

function VehicleLimit({data,reason,dismiss,expand}:{data:Dashboard;reason:LimitReason;dismiss:()=>void;expand?:()=>void}){
  const { t } = useTranslation()
  const dialog=useRef<HTMLDialogElement>(null)
  useLayoutEffect(()=>{dialog.current?.showModal()},[])
  return <dialog className="saveWarning" ref={dialog} aria-labelledby="limitTitle" aria-describedby="limitAdvice" onClose={dismiss}>
    <article>
      <h2 id="limitTitle">{reason==="collection"?t("dialogs.limit.collectionTitle", { limit: data.vehicle_limit }):reason==="blocked"?t("settings.gameconfig.title"):t("dialogs.limit.reachedTitle", { limit: data.vehicle_limit })}</h2>
      <div id="limitAdvice">
        <p className="saveRisk"><strong>{reason==="reached"?t("dialogs.limit.reachedStrong"):t("dialogs.limit.blockedStrong")}</strong></p>
        <GameconfigStatus data={data}/>
        {(data.gameconfig.status==="override"||data.gameconfig.status==="browser")&&<p>{reason==="collection"?t("dialogs.limit.collectionAdvice", { limit: data.vehicle_limit }):
          t("dialogs.limit.reachedAdvice")}</p>}
      </div>
      <form method="dialog" className="choiceActions">
        <button>{t("common.gotIt")}</button>
        {expand&&data.gameconfig.status==="missing"&&<button type="button" onClick={()=>{dismiss();expand()}}>{t("settings.gameconfig.choose")}</button>}
      </form>
    </article>
  </dialog>
}

function Workshop(){
  const { t } = useTranslation()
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
  const [vehicleWarnings,setVehicleWarnings]=useState<Record<string,string>>({})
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
        if(plugin) setPluginWarning("")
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
  // The Wheels page takes dropped files while it is open.
  const wheelDrop=useRef<((paths:string[])=>void)|null>(null)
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
      setVehicleError({name:car.name,message:t("vehicle.renameFailed")})
    }
  }
  const lock=useRef(false)
  const cars=data?.cars??[]
  const installed=cars.filter(c=>c.installed)
  const [limitReason,setLimitReason]=useState<LimitReason>()
  const selected=cars.find(c=>c.name===selection)
  // Counts the finished package changes of each vehicle.
  const [packageRevisions,setPackageRevisions]=useState<Record<string,number>>({})
  const features=useFeatures(selected&&data&&{name:selected.name,root:data.root,wheelWidthPct:readWheelWidthPct(),
    imported:selected.imported_at+":"+(selected.source??""),
    state:[selected.installed,selected.package,packageRevisions[selected.name]??0].join()})
  const [tuning,setTuning]=useState<"open"|"hidden"|false>(false)
  const [confirmRemoval,setConfirmRemoval]=useState(false)
  const deleteDialog=useRef<HTMLDialogElement>(null)
  const rebuildDialog=useRef<HTMLDialogElement>(null)
  const replaceGallery=useRef<HTMLDialogElement>(null)
  const [deleting,setDeleting]=useState(false)
  const [picking,setPicking]=useState<VehicleList>()
  const [picked,setPicked]=useState<Set<string>>(()=>new Set())
  const [bulkProgress,setBulkProgress]=useState("")
  const bulkDialog=useRef<HTMLDialogElement>(null)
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
  function packageProgress(message:string){
    // Native workers emit English progress lines. Keep unknown diagnostics intact.
    if(message==="Checking local GTA VI resources")return t("queue.checking")
    if(message==="Converting vehicle detail levels"||message==="Converting all three levels")return t("queue.convert")
    if(message==="Ready to install")return t("vehicle.readyToInstall")
    if(message==="Publishing verified files")return t("queue.publish")
    if(message==="Keeping native wheel models from previous installation")return t("queue.wheels")
    const native=message.match(/^Using native (.+) registration$/)
    if(native)return t("queue.native",{model:native[1]})
    if(message==="Verifying rebuilt vehicle")return t("rebuildAll.checkingFiles")
    const checking=message.match(/^Checking vehicle ([0-9]+) of ([0-9]+)$/)
    if(checking)return t("queue.checkVehicle",{current:checking[1],total:checking[2]})
    const register=message.match(/^Registering ([0-9]+) vehicles$/)
    if(register)return t("queue.register",{count:Number(register[1])})
    const materials=message.match(/^Review ([0-9]+) material bindings(?: across three levels)? in rvr-materials[.]json$/)
    if(materials)return t("queue.materials",{count:Number(materials[1])})
    const collision=message.match(/^Review collision for ([0-9]+) bones in rvr-collision[.]json$/)
    if(collision)return t("queue.collisions",{count:Number(collision[1])})
    const identity=message.match(/^(.+) also publishes stock identity ([a-f0-9]+)$/)
    if(identity)return t("queue.identity",{model:identity[1],id:identity[2]})
    const wheels=message.match(/^Keeping native wheels [(](.+)[)]$/)
    if(wheels)return t("queue.nativeWheels",{reason:wheels[1]})
    return message
  }
  async function packageJob(root:string,name:string,action:"prepare"|"reconvert"|"install"|"rebuild"|"uninstall"|"delete",change?:Changes,rebuildId?:string){
    const progress=new Channel<string>()
    progress.onmessage=message=>{if(cancelling.current!==name)stage(name,packageProgress(message))}
    const {donor,tune,...other}=change??{}
    const warning=await invoke<string|null>("change_package",{root,name,action,progress,rebuildId,...other,
      tune:tune?{...tune,donor:donor??undefined}:undefined,wheelWidthPct:readWheelWidthPct()})
    // Bulk rebuilds keep using the old package until installation succeeds.
    if(action==="reconvert")return
    setPackageRevisions(prev=>({...prev,[name]:(prev[name]??0)+1}))
    if(action==="prepare")return
    // Queued installs can finish while a different vehicle is open.
    setVehicleWarnings(prev=>({...prev,[name]:warning??""}))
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
      stage(name,t("vehicle.preparing"))
      try{
        await packageJob(root,name,"prepare")
        stage(name,t("vehicle.readyToInstall"))
        return ""
      }catch(e){
        if(cancelling.current===name)return ""
        stage(name,t("vehicle.prepFailed"))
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
  const [liveFrames,setLiveFrames]=useState<Frames>({})
  const [previewErrors,setPreviewErrors]=useState<Record<string,string>>({})
  const matches=(c:Vehicle,text:string)=>(title(c)+" "+c.name).toLowerCase().includes(text.trim().toLowerCase())
  const [proxyMode,setProxyMode]=useState<ProxyMode>("system")
  const [proxyUrl,setProxyUrl]=useState("")
  const scanRevision=useRef(0)
  async function refresh():Promise<Dashboard>{
    const request=++scanRevision.current
    const view=readAngle()
    const state=await invoke<Dashboard>("scan",{view})
    if(view!==readAngle())return refresh()
    state.cars=combineVehicles(state.cars,state.root)
    if(request!==scanRevision.current)return state
    setNames(Object.fromEntries(state.cars.map(c=>[nameKey(c),localStorage.getItem(nameKey(c))??localStorage.getItem("workshop.name.package."+c.name)??""])))
    setProxyMode(state.proxy.mode)
    setProxyUrl(state.proxy.custom_url)
    setData(state)
    return state
  }
  async function saveProxy(mode:ProxyMode,custom_url:string){
    const saved=await invoke<ProxySettings>("save_proxy_settings",{proxy:{mode,custom_url}})
    setProxyMode(saved.mode)
    setProxyUrl(saved.custom_url)
    setData(prev=>prev?{...prev,proxy:saved}:prev)
    setSuccess(t("settings.proxy.saved"))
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
    if(changed){
      revision.invalidate()
      if(activePreview.current===name)setLiveFrames({})
    }
    if(pending.current.has(name))return
    setPreviewErrors(prev=>({...prev,[name]:""}))
    const task:Promise<void>=previewQueue.current.then(async()=>{
      while(deletionGate.current)await deletionGate.current
      if(pending.current.get(name)!==task)return
      activePreview.current=name
      syncQueue()
      setRendering(name)
      try{
        await revision.render(async isCurrent=>{
          if(cancelling.current===name+"_gta5")throw new Error("Cancelled")
          setLiveFrames({})
          const frames=new Channel<ArrayBuffer>()
          frames.onmessage=bytes=>{
            if(isCurrent()&&cancelling.current!==name+"_gta5")setLiveFrames(prev=>receiveFrame(prev,bytes))
          }
          try{
            await invoke("render_preview",{name,renderer:readRenderer(),frames})
          }finally{frames.onmessage=()=>{}}
        },async()=>{await refresh()})
      }catch(e){
        // Discard partial views and reopen the last successfully saved gallery.
        setGalleryKeys(prev=>({...prev,[name]:(prev[name]??0)+1}))
        if(cancelling.current!==name+"_gta5")setPreviewErrors(prev=>({...prev,[name]:String(e)}))
      }finally{
        pending.current.delete(name)
        activePreview.current=null
        syncQueue()
        setRendering("")
        setLiveFrames({})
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
  function installGameconfig(){
    if(!data||exclusive)return
    void run(t("settings.gameconfig.choose"),async()=>{
      setSuccess("")
      if(!await invoke<boolean>("install_gameconfig",{root:data.root}))return
      const current=await refresh()
      if(current.root!==data.root||current.gameconfig.status!=="override"||current.vehicle_limit!==current.expanded_limit)throw Error(t("settings.gameconfig.verifyError"))
      setSuccess(t("settings.gameconfig.active",{pool:current.gameconfig.pool,limit:current.vehicle_limit}))
    },message=>{
      if(selected)setVehicleError(message?{name:selected.name,message}:undefined)
      else setError(message)
    })
  }
  function stopPicking(){setPicking(undefined);setPicked(new Set())}
  useEffect(()=>{
    if(!picking)return
    function exit(e:KeyboardEvent){
      if(e.key==="Escape"&&!e.defaultPrevented&&!document.querySelector("dialog[open]"))stopPicking()
    }
    window.addEventListener("keydown",exit)
    return ()=>window.removeEventListener("keydown",exit)
  },[picking])
  function navigate(p:Page){stopPicking();setPage(p);setQuery("");select(undefined);setError("");document.querySelector("main")?.scrollTo(0,0)}
  function enqueueVehicle(car:Vehicle,changes?:Changes){
    if(!data||lock.current)return
    const {root,vehicle_limit,limit_warning}=data
    const {name}=car
    const plateChanged=!!(changes?.plate||changes?.restorePlates)
    const modsChanged=!!(changes?.mods||changes?.wheels)
    const kind=!changes?"Install":changes.tune?(plateChanged||changes.identifier||changes.paint||modsChanged||changes.lights||changes.materials?"Handling and design":"Handling"):
      modsChanged&&!plateChanged&&!changes.identifier&&!changes.paint&&!changes.lights&&!changes.materials?"Apply mods":
      changes.identifier||changes.paint||modsChanged||changes.lights||changes.materials?"Apply design":changes.restorePlates?"Restore plates":"Apply plate"
    const reserved=packages.items.filter(j=>j.kind==="Install"&&!installed.some(c=>c.name===j.name))
    if(kind==="Install"&&installed.length+reserved.length>=vehicle_limit){
      if(installed.length>=vehicle_limit)setLimitReason("blocked")
      else setVehicleError({name,message:t("queue.reserved")})
      return
    }
    setVehicleError(undefined)
    setJobErrors(prev=>({...prev,[name]:""}))
    const preparation=preparations.current.get(name)
    packages.enqueue({name,kind,changes,execute:async()=>{
      try{
        const failure=await preparation
        if(failure&&!changes)throw Error(failure)
        stage(name,t("vehicle.checkingFiles"))
        // Earlier jobs can change installation state while this request waits.
        const before=await refresh()
        const current=before.cars.find(c=>c.name===name)
        if(before.root!==root||!current||current.source!==car.source)
          throw Error(t("queue.changed"))
        if(!changes&&current.installed)return
        const action=!changes?"install":current.installed?"rebuild":"prepare"
        await packageJob(root,name,action,changes)
        setPrepErrors(prev=>({...prev,[name]:""}))
        if((plateChanged||changes?.mods||changes?.paint)&&current.source)queuePreview(current.source,true)
        const after=await refresh()
        if(changes)setEditVersions(prev=>({...prev,[name]:(prev[name]??0)+1}))
        if(after.root!==root||action!=="prepare"&&!after.cars.some(c=>c.name===name&&c.installed&&(action==="install"||c.build?.status==="current")))
          throw Error(t("vehicle.installConfirmError"))
        if(action==="install"){
          setSuccess(t("vehicle.installedSpawnAs",{title:title(car),name}))
          if(after.cars.filter(c=>c.installed).length===after.vehicle_limit)setLimitReason("reached")
        }else{
          setSuccess(t(current.installed?"queue.reinstalled":"queue.done",{title:title(car),kind:t(`queue.kind.${kind}`)}))
        }
      }finally{stage(name,"")}
    },failed:(message,skipped)=>{
      if(limit_warning&&message.includes(limit_warning))setLimitReason("blocked")
      if(message==="This model has no supported plate surface.")message=t("plate.unsupported")
      const failure=t("queue.failure",{kind:t(`queue.kind.${kind}`),message})
      const suffix=skipped?" "+t("queue.skipped",{kind:t(`queue.kind.${skipped}`)}):""
      setJobErrors(prev=>({...prev,[name]:failure+suffix}))
    }},syncQueue)
  }
  function changePackage(car:Vehicle,rebuild=false){
    if(!data)return
    if(!rebuild&&!car.installed){enqueueVehicle(car);return}
    if(writing)return
    if(!rebuild&&!confirmRemoval){setConfirmRemoval(true);return}
    const action=rebuild?"rebuild":"uninstall"
    void run(t(rebuild?"vehicle.busy.rebuilding":"vehicle.busy.uninstalling"),async()=>{
      setConfirmRemoval(false)
      setSuccess("")
      setChanging(car.name)
      try{
        const failure=await preparations.current.get(car.name)
        if(failure)return
        setPrepErrors(prev=>({...prev,[car.name]:""}))
        stage(car.name,t("vehicle.checkingFiles"))
        await packageJob(data.root,car.name,action)
        const current=await refresh()
        if(action!=="uninstall"){
          if(current.root!==data.root||!current.cars.some(c=>c.name===car.name&&c.installed&&(!rebuild||c.build?.status==="current")))
            throw new Error(t("vehicle.installConfirmError"))
          setSuccess(t(rebuild?"vehicle.rebuiltReinstalled":"vehicle.installedSpawnAs", { title: title(car), name: car.name }))
        }
      }finally{setChanging("");stage(car.name,"")}
    },message=>{
      if(message.includes(data.limit_warning))setLimitReason("blocked")
      else setVehicleError({name:car.name,message})
    })
  }
  // Callers hold the run() lock, so only one vehicle is removed at a time.
  async function removeVehicle(car:Vehicle){
    if(!data)return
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
      }finally{
        cancelling.current=null
        deletionGate.current=null
        resume()
      }
  }
  function deleteVehicle(car:Vehicle){
    void run(t("vehicle.busy.deleting"),async()=>{
      setDeleting(true)
      try{await removeVehicle(car);await refresh()}
      finally{setDeleting(false);deleteDialog.current?.close()}
    },message=>setVehicleError({name:car.name,message}))
  }
  // The Import page has two independent lists. Only displayed cards in the
  // active list can be selected, even after a rescan or a search change.
  const imports=page==="Import vehicle"?cars.filter(c=>c.source&&!c.installed):[]
  const dateKey=page==="All Vehicles"?"imported_at":"installed_at"
  const visible=(page==="All Vehicles"?cars:installed).filter(c=>matches(c,query))
  visible.sort((a,b)=>(b[dateKey]??0)-(a[dateKey]??0)||a.name.localeCompare(b.name))
  const shown=page==="Import vehicle"?visible.slice(0,3):visible
  const chosen=(picking==="imports"?imports:shown).filter(c=>picked.has(c.name))
  function searchVehicles(text:string){
    if(picking&&picking!=="imports")setPicked(new Set(chosen.filter(c=>matches(c,text)).map(c=>c.name)))
    setQuery(text)
  }
  const installable=chosen.filter(c=>!c.installed&&!c.missing.length&&!!data?.packaging&&!!data.online&&
    !packages.items.some(j=>j.name===c.name&&j.kind==="Install"))
  const deleteBlocked=chosen.some(c=>!!c.package&&(!data?.online||!data?.packaging))
  function togglePicked(name:string){
    setPicked(prev=>{const next=new Set(prev);if(!next.delete(name))next.add(name);return next})
  }
  function installPicked(){
    if(!data||lock.current)return
    const reserved=packages.items.filter(j=>j.kind==="Install"&&!installed.some(c=>c.name===j.name)).length
    const free=Math.max(0,data.vehicle_limit-installed.length-reserved)
    if(installable.length>free){
      setError(t("bulk.limit",{free}))
      if(data.gameconfig.status!=="override")setLimitReason("blocked")
      return
    }
    navigate("Queue")
    installable.forEach(car=>enqueueVehicle(car))
  }
  function deletePicked(){
    const list=chosen
    void run(t("vehicle.busy.deleting"),async()=>{
      setDeleting(true)
      const failures:string[]=[]
      try{
        for(const [i,car] of list.entries()){
          setBulkProgress(t("bulk.progress",{current:i+1,total:list.length,title:title(car)}))
          try{await removeVehicle(car)}catch(e){failures.push(title(car)+": "+String(e))}
        }
        // Keep the confirmed list stable and scan the library once per batch.
        await refresh()
      }finally{
        setDeleting(false);setBulkProgress("");stopPicking();bulkDialog.current?.close()
      }
      if(failures.length)setError(t("bulk.failed",{count:failures.length,details:failures.join(" · ")}))
    })
  }
  function load(paths?:string[]){
    void run(t("import.openingArchive"),async()=>{
      const picked=paths??await invoke<string[]|null>("choose_import_files")
      if(!picked?.length)return
      navigate("Import vehicle")
      setBusy(t("import.findingVehicles"))
      const options=await invoke<[string,boolean][]>("inspect_import",{paths:picked})
      const names=options.length===1?[options[0][0]]:await new Promise<string[]>(resolve=>{
        setChoice({options,finish:names=>{setChoice(undefined);resolve(names)}})
      })
      setBusy(t("import.importingVehicles"))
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
        if(payload.paths.length>=1)(wheelDrop.current??load)(payload.paths)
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
  const nav=[
    ["Import vehicle",t("nav.importVehicle"),Upload],
    ["All Vehicles",t("nav.allVehicles"),LayoutGrid],
    ["Installed vehicles",t("nav.installedVehicles"),CarFront],
    ["Wheels",t("nav.wheels"),Disc3],
    ["Stock Vehicles",t("nav.stockVehicles"),Library],
    ["Settings",t("nav.settings"),Settings],
  ] as const
  const installJob=packages.items.find(j=>j.name===selection&&j.kind==="Install")
  const editJob=packages.items.find(j=>j.name===selection&&j.kind!=="Install")
  function jobStatus(name:string){
    const job=packages.items.find(j=>j.name===name)
    if(!job)return ""
    const kind=t(`queue.kind.${job.kind}`)
    if(job!==packages.items[0])return t("queue.waitingKind",{kind})
    return stages[name]||(preparations.current.has(name)?t("queue.waitPrep"):kind+"…")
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
        const status=running?(preview?t("queue.rendering"):stages[name]||(kind==="Preparation"?t("queue.preparing"):jobStatus(name))):t("queue.queued")
        return <button className="taskRow" key={kind+name} disabled={!car||!!busy}
          onClick={()=>select(name)}>
          <span className="taskIcon">{preview?<Camera size={21}/>:<Package size={21}/>}</span>
          <span className="taskName"><strong>{car?title(car):name}</strong><small>{t(`queue.kind.${kind}`)} · {name}</small></span>
          <span className={running?"taskStatus working":"taskStatus"}>
            {running?<LoaderCircle className="spin" size={17}/>:<Clock3 size={16}/>}{status}
          </span>
          <ChevronRight size={17}/>
        </button>
      })}
    </section>
  }
  function thumbnail(c:Vehicle){
    const current=rendering===c.source&&displayAngle(liveFrames,angle)
    if(current)return <PreviewImage frame={liveFrames[current]!} alt=""/>
    if(c.image)return <img src={c.image} alt=""/>
    if(!data?.previews||!c.source||c.missing.length)return <div className="placeholder"><CarFront size={60} strokeWidth={1.1}/></div>
    const active=rendering===c.source
    const queued=pending.current.has(c.source)
    return <span className="placeholder renderCard" role="status">
      {active||queued?<LoaderCircle className="spin" size={32}/>:<CarFront size={36}/>}
      {active?t("vehicle.previewCard.rendering"):queued?t("vehicle.previewCard.queued"):previewErrors[c.source]?t("vehicle.previewCard.failed"):t("vehicle.previewCard.openToRender")}
    </span>
  }
  function vehicleList(group:VehicleList,list:Vehicle[],heading:string){
    const selecting=picking===group
    const all=list.length>0&&chosen.length===list.length
    const toggleLabel=selecting?t("bulk.exit"):t("bulk.select",{list:heading})
    return <section className="vehicleList" aria-label={heading}>
      <div className={"bar vehicleBar"+(selecting?" selecting":"")}>
        {selecting?<div className="selectionActions">
          <h2 aria-live="polite">{t("bulk.count",{count:chosen.length})}</h2>
          <button className="pickAll" disabled={!list.length} onClick={()=>setPicked(new Set(all?[]:list.map(c=>c.name)))}>
            {all?t("import.clearAll"):t("bulk.selectAll")}
          </button>
          {group!=="installed"&&<button className="installPicked" disabled={!!busy||!installable.length} onClick={installPicked}>
            <Download size={16}/>{t("bulk.install",{count:installable.length})}
          </button>}
          <button className="deletePicked" disabled={exclusive||!chosen.length||deleteBlocked} onClick={()=>bulkDialog.current?.showModal()}>
            <Trash2 size={16}/>{t("bulk.delete",{count:chosen.length})}
          </button>
        </div>:<h2>{heading}{page==="Installed vehicles"&&data&&<small className="fleetCount">{installed.length} / {data.vehicle_limit}</small>}</h2>}
        {group!=="imports"&&<label>
          <Search size={18}/><input aria-label={group==="all"?t("vehicle.searchAll"):t("vehicle.searchInstalled")}
            placeholder={t("vehicle.searchPlaceholder")} value={query} onChange={e=>searchVehicles(e.target.value)}/>
        </label>}
        <button className="pickToggle" title={toggleLabel} aria-label={toggleLabel} aria-pressed={selecting}
          disabled={!selecting&&!list.length} onClick={()=>{setPicked(new Set());setPicking(selecting?undefined:group)}}>
          <ListChecks size={20}/>
        </button>
        {group!=="imports"&&<button className="refresh" title={t("vehicle.refreshFromDisk")} aria-label={t("vehicle.refreshFromDisk")}
          onClick={()=>run(t("vehicle.refreshing"),async()=>{await refresh()})}><RefreshCw size={17}/></button>}
        {page==="Import vehicle"&&group==="installed"&&<button className="outline" onClick={()=>navigate("Installed vehicles")}>{t("vehicle.viewAll")} <ChevronRight size={16}/></button>}
      </div>
      {group!=="imports"&&data&&!data.packaging&&<p>{t("vehicle.needGameFolder")}</p>}
      {group!=="imports"&&data?.packaging&&!data.online&&<p>{t("vehicle.needViseFolder")}</p>}
      {list.length?<div className="grid">
        {list.map(c=>
          <button className={"card"+(selecting&&picked.has(c.name)?" picked":"")} key={c.folder}
            aria-pressed={selecting?picked.has(c.name):undefined} disabled={selecting&&deleting} onClick={e=>{
            if(selecting){togglePicked(c.name);return}
            origin.current=e.currentTarget.querySelector("img")
            select(c.name)
          }}>
            {thumbnail(c)}
            <span className="info"><strong>{title(c)}</strong>
              {selecting?<span aria-hidden="true" className="cardCheck">{picked.has(c.name)&&<Check size={14} strokeWidth={3}/>}</span>:<ChevronRight size={18}/>}
              <small><i className={c.missing.length||prepErrors[c.name]||jobErrors[c.name]?"warn":c.installed?"green":"gold"}/>{jobStatus(c.name)||stages[c.name]||(jobErrors[c.name]?t("queue.failed"):changing===c.name?busy:c.missing.length?t("vehicle.status.missingFiles"):c.installed?t("vehicle.status.installed"):c.package?t("vehicle.status.notInstalled"):t("vehicle.status.imported"))}<em/>{c.name}</small></span>
          </button>
        )}
      </div>:<p>{data?t("vehicle.noMatching"):t("vehicle.readingPackages")}</p>}
    </section>
  }
  const notice=(message:string,dismiss:()=>void)=>message&&<div role="alert">{message}<button onClick={dismiss} aria-label={t("common.dismiss")}><X size={17}/></button></div>
  const preparing=running.some(item=>item.name===selection&&item.kind==="Preparation")
  const labOpen=tuning==="open"
  const canTune=selected?.sourceReady&&data?.packaging
  const tabs=canTune&&<div className="vehicleTabs" role="group" aria-label={t("vehicle.tabsLabel")}>
    <button aria-pressed={!labOpen} disabled={!!busy} onClick={()=>{if(labOpen)setTuning("hidden")}}><CarFront size={17}/>{t("vehicle.overview")}</button>
    <button aria-pressed={labOpen} disabled={!!busy||selected.build?.status==="newer"||(selected.installed&&!data.online)}
      onClick={()=>setTuning("open")}><SlidersHorizontal size={16}/>{t("vehicle.tuning")}</button>
  </div>
  const toast=success&&<div className="installedToast" role="status"><CheckCheck size={22}/><strong>{success}</strong>
    <button onClick={()=>setSuccess("")} aria-label={t("vehicle.dismissInstallNotice")}><X size={17}/></button></div>
  return <><aside>
    <div className="brand"><img src="/garage.svg" alt=""/><strong>{t("nav.brand")}</strong><span>{t("nav.tagline")}</span></div>
    <nav>{nav.map(([key,label,Icon])=>key==="Stock Vehicles"?
      <div key={key} className="stockNav">
        <button className={page===key?"active":""} aria-expanded={page===key&&stockOpen}
          aria-controls="stockCategories" onClick={()=>{
            if(page!==key){navigate(key);setStockOpen(true)}
            else setStockOpen(open=>!open)
          }}>
          <Icon size={21}/>{label}<ChevronRight className="stockArrow" size={18}/>
        </button>
        <div id="stockCategories" hidden={page!==key||!stockOpen}>
          {stockCategories.map(({value,count})=>
            <button key={value} aria-pressed={category===value} onClick={()=>filterStock(value)}>
              {stockCategoryLabel(t,value)}<span>{count}</span>
            </button>)}
        </div>
      </div>:
      <button key={key} onClick={()=>navigate(key)} className={page===key?"active":""}>
        <Icon size={21}/>{label}{key==="All Vehicles"?<b>{cars.length}</b>:key==="Installed vehicles"&&<b>{installed.length}</b>}
      </button>)}</nav>
    <nav className="queueNav" aria-label={t("nav.backgroundTasks")}>
      <button className={page==="Queue"?"active":""} aria-current={page==="Queue"?"page":undefined}
        onClick={()=>navigate("Queue")}>
        {running.length?<LoaderCircle className="spin" size={21}/>:<ListOrdered size={21}/>}
        {t("nav.queue")}{!!queue.length&&<b>{queue.length}</b>}{Object.values(jobErrors).some(Boolean)&&<b title={t("queue.failed")}>!</b>}
      </button>
    </nav>
    <About updates={updates} viewUpdates={()=>{
      navigate("Settings")
      updates.setReviewing(true)
    }}/>
  </aside>
  <main>
    {data&&installed.length>data.current_limit&&
      <div role="alert">{t("settings.gameconfig.restore",{limit:data.current_limit})}</div>}
    {!selected&&notice(error,()=>setError(""))}
    {!selected&&notice(pluginWarning,()=>setPluginWarning(""))}
    {!selected&&page==="Import vehicle"&&notice(importError,()=>setImportError(""))}
    {page==="Queue"?<section className="queuePage">
      <h2>{t("queue.title")}</h2>
      <p role="status">{queue.length?t("queue.summary", { running: running.length, waiting: waiting.length }):t("queue.noTasks")}</p>
      {taskList(t("queue.inProgress"),running)}
      {taskList(t("queue.waiting"),waiting)}
      {Object.entries(jobErrors).map(([name,message])=>message&&<div key={name}>
        {notice(name+" · "+message,()=>setJobErrors(prev=>({...prev,[name]:""})))}
      </div>)}
      {!queue.length&&!Object.values(jobErrors).some(Boolean)&&<article className="emptyQueue">
        <CheckCheck size={38} strokeWidth={1.6}/>
        <h3>{t("queue.emptyTitle")}</h3>
        <p>{t("queue.emptyDescription")}</p>
        <button className="outline" onClick={()=>navigate("Import vehicle")}><Upload size={17}/>{t("nav.importVehicle")}</button>
      </article>}
    </section>:page==="Wheels"?<Wheels root={data?.online&&data.packaging?data.root:undefined} busy={exclusive||queue.length>0} run={run} done={setSuccess} drop={wheelDrop}/>
    :page==="Stock Vehicles"?<Stock category={category} setCategory={filterStock} motion={motion} expand={expandCard}/>:page==="Settings"?<>
      <h2>{t("settings.title")}</h2>
      <Updates updates={updates} busy={exclusive} queued={queue.length>0} run={run}/>
      <LanguageOptions/>
      <ViseUpdates key={JSON.stringify([data?.runner,data?.launcher,data?.vise_version])}
        folder={data?.runner} detected={!!data?.launcher} current={data?.vise_version}
        busy={exclusive} queued={queue.length>0} run={run} refresh={refresh}
        openSetup={()=>{setSetupError("");welcome.current?.showModal()}}/>
      <article><h3>{t("settings.gameFiles.title")}</h3><p>{t("settings.gameFiles.description")}</p>
        <button className="outline" disabled={exclusive} onClick={()=>run(t("settings.gameFiles.choosing"),async()=>{if(await invoke<boolean>("stock_store",{choose:true}))await refresh()})}><FolderOpen size={18}/>{t("settings.gameFiles.choose")}</button></article>
      {data&&<article><h3>{t("settings.gameconfig.title")}</h3>
        <GameconfigStatus data={data}/>
        {data.gameconfig.status==="missing"&&<button className="outline" disabled={exclusive||!data.online} onClick={installGameconfig}><FolderOpen size={18}/>{t("settings.gameconfig.choose")}</button>}
      </article>}
      <article><h3>{t("settings.conversion.title")}</h3><p>{t("settings.conversion.status", { packaging: data?.packaging?t("common.available"):t("common.unavailable"), previews: data?.previews?t("common.available"):t("common.unavailable") })}</p></article>
      <RebuildAll data={data} busy={exclusive} queued={queue.length>0} run={run} refresh={refresh} stages={stages}
        discard={rebuildId=>{void invoke("discard_rebuilt",{rebuildId}).catch(e=>setError(String(e)))}}
        convert={async(root,name,rebuildId)=>{
          setPrepErrors(prev=>({...prev,[name]:""}))
          try{await packageJob(root,name,"reconvert",undefined,rebuildId)}finally{stage(name,"")}
        }}
        install={async(root,names,show,rebuildId)=>{
          const progress=new Channel<string>()
          progress.onmessage=message=>show(packageProgress(message))
          const batch=await invoke<Batch>("install_rebuilt",{root,names,progress,rebuildId,wheelWidthPct:readWheelWidthPct()})
          setPackageRevisions(prev=>{
            const next={...prev}
            for(const name of batch.installed)next[name]=(prev[name]??0)+1
            return next
          })
          setVehicleWarnings(prev=>({...prev,...Object.fromEntries(batch.installed.map(name=>[name,""]))}))
          try{
            for(const name of batch.installed)localStorage.setItem(installKey(root,name),String(Date.now()))
          }catch{ /* A successful install can still use the package folder date. */ }
          return batch
        }}/>
      <RendererOptions/>
      <WheelWidthOptions/>
      <ModRenderThreadsOptions/>
      <PreviewOptions sample={cars.find(c=>c.image&&c.package)??cars.find(c=>c.image)} angle={angle} onChange={view=>{
        try{
          localStorage.setItem(angleKey,view)
          setAngle(view)
          void refresh().catch(e=>setError(String(e)))
        }catch{setError(t("settings.galleryPreview.saveFailed"))}
      }}/>
      <article><label className="motionSetting"><input type="checkbox" checked={motion}
        onChange={e=>{setMotion(e.target.checked);localStorage.setItem("workshop.motion",e.target.checked?"on":"off")}}/>
        {t("settings.motion.animatePreviews")}</label></article>
      <article><h3>{t("settings.viseFolder.title")}</h3><p>{data?.launcher===data?.root?data?.manual?t("settings.viseFolder.usingManual"):t("settings.viseFolder.usingLauncher"):data?.launcher?t("settings.viseFolder.customActive", { path: data.launcher }):t("settings.viseFolder.checkRunner")}</p>
        <code>{data?.root}</code><button className="outline" disabled={exclusive} onClick={()=>run(t("settings.viseFolder.choosingFolder"),async()=>{await invoke("choose",{folder:true});await refresh()})}><FolderOpen size={18}/>{t("settings.viseFolder.chooseFolder")}</button>
        {data?.launcher && data.root!==data.launcher && <button className="outline" disabled={exclusive} onClick={()=>run(t("settings.viseFolder.detectingLauncher"),async()=>{await invoke("use_launcher");await refresh()})}>{t("settings.viseFolder.useLauncher")}</button>}
      </article>
      {data?.launcher && data.launcher===data.root && <article><h3>{t("settings.collection.title")}</h3>
        <p>{t("settings.collection.description")}</p>
        <button className="outline" disabled={exclusive} onClick={()=>run(t("settings.collection.installing"),async()=>{
          setSuccess("")
          setCollection("")
          const result=await invoke<[number,string|null]|null>("install_collection",{root:data.root})
          if(result!==null){
            const [count,warning]=result
            setPluginWarning(warning??"")
            const current=await refresh()
            if(current.root!==data.root||current.cars.filter(c=>c.installed).length<count)throw new Error(t("settings.collection.verifyError"))
            setCollection(t("settings.collection.installedResult", { count, suffix: warning?"":t("settings.collection.startNormally") }))
            setSuccess(t("settings.collection.successToast", { count }))
            if(count===current.vehicle_limit)setLimitReason("reached")
          }
        },message=>{
          if(message.includes(data.limit_warning))setLimitReason("collection")
          else setError(message)
        })}>{t("settings.collection.action")}</button>
        {collection&&<p role="status">{collection}</p>}
      </article>}
      <article><h3>{t("settings.library.title")}</h3><p>{t("settings.library.description")}</p><code>{data?.library}</code></article>
      <article><h3 id="proxyLabel">{t("settings.proxy.title")}</h3><p>{t("settings.proxy.description")}</p>
        <div className="rendererChoices" role="radiogroup" aria-labelledby="proxyLabel">
          {(["system","custom","none"] as const).map(mode=><label key={mode}>
            <input type="radio" name="proxyMode" checked={proxyMode===mode} disabled={exclusive} onChange={()=>{
              setProxyMode(mode)
              if(mode!=="custom")void run(t("settings.proxy.saving"),()=>saveProxy(mode,proxyUrl))
            }}/>
            <span>{t(`settings.proxy.modes.${mode}`)}</span>
          </label>)}
        </div>
        {proxyMode==="custom"&&<form className="proxyInputRow" onSubmit={e=>{
          e.preventDefault()
          void run(t("settings.proxy.saving"),()=>saveProxy("custom",proxyUrl))
        }}>
          <input type="text" value={proxyUrl} disabled={exclusive} onChange={e=>setProxyUrl(e.target.value)}
            placeholder={t("settings.proxy.placeholder")} aria-label={t("settings.proxy.placeholder")}/>
          <button type="submit" className="outline" disabled={exclusive}>{t("settings.proxy.save")}</button>
        </form>}
      </article>
      <article><h3>{t("settings.sharedTextures.title")}</h3><p>{t("settings.sharedTextures.description")}</p>
        <p><small>{(data?.shared_texture_files??0)>0?t("settings.sharedTextures.count", { count: data?.shared_texture_files??0 }):t("settings.sharedTextures.empty")}</small></p>
        <code>{data?.shared_textures}</code>
        <button className="outline" disabled={exclusive} onClick={()=>run(t("settings.sharedTextures.opening"),async()=>{
          await invoke<string>("open_shared_textures")
          await refresh()
          setSuccess(t("settings.sharedTextures.openedPrompt"))
        })}><FolderOpen size={18}/>{t("settings.sharedTextures.open")}</button></article>
      <article><details><summary>{t("settings.notices.summary")}</summary><pre style={{whiteSpace:"pre-wrap"}}>{pictureNotices}</pre></details></article>
    </>:<>
    {page==="Import vehicle"&&<section className="hero">
      <div className="drop">
        {busy?<LoaderCircle className="spin" size={54}/>:<Upload size={58} strokeWidth={1.65}/>}
        <h1>{busy||t("import.dropPrompt")}</h1>
        <button disabled={!!busy} className="outline" onClick={()=>load()}>{t("import.browseFiles")}</button>
        <p>{t("import.supportedFormats")}</p>
      </div>
      <div className="art"><div className="neon">{t("import.heroTitle")}</div>
        <div className="caption"><strong>{t("import.readyToImport")}</strong><span>{t("import.heroCaption")}</span></div>
      </div>
    </section>}
    {imports.length>0&&vehicleList("imports",imports,t("import.importsHeading"))}
    {page==="All Vehicles"?vehicleList("all",shown,t("vehicle.allHeading")):vehicleList("installed",shown,t("vehicle.installedHeading"))}
    </>}
  </main>
  <dialog className="deleteDialog" ref={bulkDialog} aria-labelledby="bulkDeleteTitle" aria-describedby="bulkDeleteRisk"
    onCancel={e=>{if(deleting)e.preventDefault()}}>
    <article>
      <h2 id="bulkDeleteTitle">{t("bulk.deleteTitle",{count:chosen.length})}</h2>
      <p id="bulkDeleteRisk" className="saveRisk">{t("bulk.deleteRisk")}</p>
      <ul className="bulkList">{chosen.map(c=><li key={c.name}>
        {c.image&&<img src={c.image} alt=""/>}
        <div><strong>{title(c)}</strong><small>{c.name}</small></div>
        <span>{c.installed?t("vehicle.status.installed"):t("vehicle.status.notInstalled")}</span>
      </li>)}</ul>
      <p>{t("bulk.deleteDescription")}</p>
      {deleting&&<p role="status">{bulkProgress}</p>}
      <div className="choiceActions">
        <button disabled={deleting} onClick={()=>bulkDialog.current?.close()}>{t("common.cancel")}</button>
        <button disabled={deleting||exclusive||!chosen.length} onClick={deletePicked}>
          {deleting?<LoaderCircle className="spin" size={17}/>:<Trash2 size={17}/>}
          {deleting?t("vehicle.busy.deleting"):t("vehicle.deleteDialog.confirm")}
        </button>
      </div>
    </article>
  </dialog>
  {choice&&<ImportChooser {...choice}/>}
  {data&&limitReason&&<VehicleLimit data={data} reason={limitReason} dismiss={()=>setLimitReason(undefined)} expand={data.online&&!exclusive?installGameconfig:undefined}/>}
  <dialog className={"details vehicleDetails"+(canTune?" hasTabs":"")} ref={dialog} aria-label={selected?title(selected):undefined}
    onCancel={e=>{
      if(e.target!==e.currentTarget)return
      // Selection owns the dialog. A delayed native close event can race a
      // vehicle being reopened while its preview is still rendering.
      e.preventDefault()
      if(deleting||(labOpen&&busy))return
      if(labOpen)setTuning("hidden")
      else if(draft!==null)setDraft(null)
      else select(undefined)
    }}>
    {selected&&<>
      {toast}
      <button className="close" aria-label={t("common.close")} disabled={labOpen&&!!busy} onClick={()=>select(undefined)}><X/></button>
      {draft===null?<div className="vehicleTitle">
        {canTune&&<div className="labPhoto">{selected.image?<img src={selected.image} alt=""/>:<CarFront size={32}/>}</div>}
        <div className="vehicleIdentity">
          <h2 title={title(selected)}>{title(selected)}</h2>
          <span>{!data?.packaging?selected.name:!data.online?t("vehicle.selectViseInSettings"):(selected.installed?t("vehicle.status.installed"):t("vehicle.status.notInstalled"))+" · "+selected.name}</span>
        </div>
        <button className="editName" title={t("vehicle.editName")} disabled={!!busy} onClick={()=>setDraft(title(selected))}><Pencil size={16}/>{t("vehicle.editName")}</button>
        {data?.previews&&selected.source&&selected.image&&!selected.missing.length&&!confirmRemoval&&
          <button className="editName" title={t("vehicle.regeneratePreviews")} aria-label={t("vehicle.regeneratePreviews")}
            disabled={!!busy||pending.current.has(selected.source)} onClick={()=>replaceGallery.current?.showModal()}>
            <RefreshCw size={16} className={pending.current.has(selected.source)?"spin":""}/>
          </button>}
        {!labOpen&&!confirmRemoval&&selected.installed&&selected.build?.status==="current"&&selected.sourceReady&&data?.online&&data.packaging&&
          <button className="editName" title={t("common.rebuildAndReinstall")} aria-label={t("common.rebuildAndReinstall")}
            disabled={exclusive} onClick={()=>rebuildDialog.current?.showModal()}><Wrench size={16}/>{t("common.rebuild")}</button>}
        {!confirmRemoval&&<button className="deleteVehicle" title={t("common.delete")} disabled={exclusive||(!!selected.package&&(!data?.online||!data?.packaging))}
          onClick={()=>deleteDialog.current?.showModal()}><Trash2 size={16}/>{t("common.delete")}</button>}
        {confirmRemoval&&<button className="cancelRemoval" onClick={()=>setConfirmRemoval(false)}>{t("common.cancel")}</button>}
        {data?.packaging&&<button className={selected.installed?"outline action remove":"action install"}
          disabled={!!busy||!!installJob||(selected.installed&&writing)||!data?.online||(!selected.installed&&!!selected.missing.length)}
          onClick={()=>{if(labOpen)setTuning("hidden");changePackage(selected)}}>
          {installJob?installJob===packages.items[0]?<><LoaderCircle className="spin" size={17}/>{t("vehicle.busy.installing")}</>:<><Clock3 size={17}/>{t("queue.queued")}</>:changing===selected.name?<><LoaderCircle className="spin" size={17}/>{busy}</>:selected.installed?confirmRemoval?t("common.confirmUninstall"):t("common.uninstall"):t("common.install")}
        </button>}
        {!confirmRemoval&&tabs}
      </div>:<form className="vehicleTitle" onSubmit={e=>{e.preventDefault();rename(selected,draft)}}>
        <input aria-label={t("vehicle.displayName")} autoFocus onFocus={e=>e.target.select()} maxLength={80}
          value={draft} onChange={e=>setDraft(e.target.value)}/>
        <button className="outline" disabled={!draft.trim()}>{t("common.save")}</button>
        <button type="button" onClick={()=>setDraft(null)}>{t("common.cancel")}</button>
        {names[nameKey(selected)]&&<button type="button" onClick={()=>rename(selected,"")}>{t("vehicle.resetName")}</button>}
      </form>}
      {jobErrors[selected.name]&&notice(jobErrors[selected.name],()=>setJobErrors(prev=>({...prev,[selected.name]:""})))}
      {labOpen&&selected.source&&previewErrors[selected.source]&&<div role="alert" className="plateRetry">
        {t(revisions.current.get(selected.source)?.vehicleUpdated?"plate.galleryUpdated":"plate.galleryError",{error:previewErrors[selected.source]})}
        <button className="outline" onClick={()=>queuePreview(selected.source!)}>{t("plate.galleryRetry")}</button>
      </div>}
      {!labOpen&&<article>
        {confirmRemoval&&<p>{t("vehicle.removeFromVisePrompt")}</p>}
        {confirmRemoval&&<p className="saveRisk" role="alert">{t("vehicle.uninstallSaveRisk")}</p>}
        {!confirmRemoval&&changing!==selected.name&&<PackageNotice car={selected}
          ready={!!data?.online&&data.packaging} busy={exclusive} review={()=>rebuildDialog.current?.showModal()}/>}
        {(preparing||installJob||editJob||changing===selected.name)&&<div className="packageStage" role="status">
          <LoaderCircle className="spin" size={16}/>
          {jobStatus(selected.name)||stages[selected.name]||t("vehicle.waitingToInstall")}
        </div>}
        {prepErrors[selected.name]&&<div role="alert">{prepErrors[selected.name]}</div>}
        {selected.image&&selected.source&&previewErrors[selected.source]&&<div role="alert">{previewErrors[selected.source]}
          <button className="outline" onClick={()=>queuePreview(selected.source!)}>{t("plate.galleryRetry")}</button></div>}
        {vehicleError?.name===selected.name&&notice(vehicleError.message,()=>setVehicleError(undefined))}
        {vehicleWarnings[selected.name]&&notice(vehicleWarnings[selected.name],()=>setVehicleWarnings(prev=>({...prev,[selected.name]:""})))}
        {previewSource && previewErrors[previewSource]
          ? <div role="alert">{t("vehicle.previewFailedRetry", { error: previewErrors[previewSource] })}</div>
          : !selected.image&&!data?.previews?null:<Gallery key={selected.name+":"+galleryKeys[selected.source??""]} preferred={angle}
              pending={!!previewSource} live={previewSource&&rendering===previewSource?liveFrames:undefined}
              car={{name:selected.usePackageGallery?selected.name:selected.source??selected.name,
              installed:!selected.source||!!selected.usePackageGallery,image:selected.image}} title={title(selected)}/>}
        {selected.dimensions && <p className="measurements" title={t("vehicle.dimensionsTooltip")}>
          {t(selected.dimensions.kind==="aircraft"?"vehicle.dimensionsAircraft":"vehicle.dimensionsVehicle", {
            length: selected.dimensions.metres[1].toFixed(2),
            width: selected.dimensions.metres[0].toFixed(2),
            height: selected.dimensions.metres[2].toFixed(2),
          })}
        </p>}
        <Features features={features}>
          <h2 className="fileHeader">{selected.installed?t("vehicle.filesHeader.installed"):selected.package?t("vehicle.filesHeader.package"):t("vehicle.filesHeader.source")}</h2>
          {selected.missing.length>0&&<p className="missing">{t("vehicle.missingList", { files: selected.missing.join(", ") })}</p>}
          <code>{selected.folder}</code>
          <ul>{selected.files.map(file=><li key={file}>{file}</li>)}</ul>
        </Features>
      </article>}
      {tuning&&<div hidden={!labOpen} className="labView">
        <TuneCar key={selected.name+":"+(editVersions[selected.name]??0)} name={selected.name} visible={labOpen} installed={selected.installed}
          handlingSupported={!selected.dimensions}
          opponents={cars.filter(c=>c.sourceReady&&!c.dimensions&&c.name!==selected.name).map(c=>({name:c.name,title:title(c)}))}
          busy={!!busy||!!editJob} queued={editJob?.changes}
          stage={editJob&&editJob!==packages.items[0]?t("queue.waitingKind",{kind:t(`queue.kind.${editJob.kind}`)}):jobStatus(selected.name)||stages[selected.name]}
          apply={changes=>enqueueVehicle(selected,changes)}/>
      </div>}
      <dialog className="rebuildDialog" ref={rebuildDialog} aria-labelledby="rebuildTitle" aria-describedby="rebuildRisk">
        <article>
          <h2 id="rebuildTitle">{t("vehicle.rebuildDialog.title", { title: title(selected) })}</h2>
          <p>{t("vehicle.rebuildDialog.description")}</p>
          <p className="saveRisk" id="rebuildRisk">{t("vehicle.rebuildDialog.risk")}</p>
          <div className="choiceActions">
            <button onClick={()=>rebuildDialog.current?.close()}>{t("common.cancel")}</button>
            <button disabled={!!busy} onClick={()=>{rebuildDialog.current?.close();changePackage(selected,true)}}>{t("common.rebuildAndReinstall")}</button>
          </div>
        </article>
      </dialog>
      <dialog className="deleteDialog" ref={replaceGallery} aria-labelledby="replaceTitle">
        <article>
          <h2 id="replaceTitle">{t("vehicle.replaceGalleryDialog.title")}</h2>
          <p>{t("vehicle.replaceGalleryDialog.description", { title: title(selected) })}</p>
          <div className="choiceActions">
            <button onClick={()=>replaceGallery.current?.close()}>{t("common.cancel")}</button>
            <button onClick={()=>{replaceGallery.current?.close();if(selected.source)queuePreview(selected.source)}}>{t("vehicle.replaceGalleryDialog.action")}</button>
          </div>
        </article>
      </dialog>
      <dialog className="deleteDialog" ref={deleteDialog} aria-labelledby="deleteTitle" aria-describedby="deleteRisk"
        onCancel={e=>{if(deleting)e.preventDefault()}}>
        <article>
          <h2 id="deleteTitle">{t("vehicle.deleteDialog.title", { title: title(selected) })}</h2>
          <p id="deleteRisk" className="saveRisk"><strong>{t("vehicle.deleteDialog.riskPrefix")}</strong> {t("vehicle.deleteDialog.riskBody")}</p>
          <p>{t("vehicle.deleteDialog.description", { prefix: selected.installed?t("vehicle.deleteDialog.uninstallPrefix", { name: selected.name }):"" })}</p>
          <p>{t("vehicle.deleteDialog.irreversible")}</p>
          {deleting&&<p role="status">{activePrep.current===preparations.current.get(selected.name)||activePreview.current===selected.source?t("vehicle.deleteDialog.stoppingJobs"):t("vehicle.deleteDialog.removing")}</p>}
          <div className="choiceActions">
            <button disabled={deleting} onClick={()=>deleteDialog.current?.close()}>{t("common.cancel")}</button>
            <button disabled={deleting} onClick={()=>deleteVehicle(selected)}>
              {deleting?<LoaderCircle className="spin" size={17}/>:<Trash2 size={17}/>}
              {deleting?t("vehicle.busy.deleting"):t("vehicle.deleteDialog.confirm")}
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
      <h2 id="saveTitle">{t("dialogs.saveWarning.title")}</h2>
      <div id="saveAdvice">
        <p className="saveRisk"><strong>{t("dialogs.saveWarning.strong")}</strong> {t("dialogs.saveWarning.riskBody")}</p>
        <p>{t("dialogs.saveWarning.futureBody")}</p>
      </div>
      <div className="choiceActions"><button onClick={acknowledgeSaveWarning}>{t("dialogs.saveWarning.acknowledge")}</button></div>
    </article>
  </dialog>
  <dialog className="welcome" ref={welcome} aria-labelledby="welcomeTitle" onCancel={e=>{e.preventDefault();finishWelcome()}}>
    <header><img src="/garage.svg" alt=""/><h1 id="welcomeTitle">{t("dialogs.welcome.title")}</h1>
      <p>{t("dialogs.welcome.subtitle")}</p></header>
    <article>
      {!data?<p>{t("dialogs.welcome.checking")}</p>:<>
        <div className="setupLine"><strong>{t("dialogs.welcome.runnerName")}</strong><span>{data.runner?data.manual?t("dialogs.welcome.selected"):t("dialogs.welcome.detected"):t("dialogs.welcome.folderNeeded")}</span></div>
        {data.bogdy&&<p>{t("dialogs.welcome.bogdyMenu")}</p>}
        {data.runner?<code>{data.runner}</code>:<p>{t("dialogs.welcome.locatePrompt")}</p>}
        <div className="setupActions">
          <button className="outline" disabled={!!busy} onClick={()=>setupAction(t("dialogs.welcome.choosingFolder"),"choose_runner")}><FolderOpen size={17}/>{data.runner?t("dialogs.welcome.changeFolder"):t("dialogs.welcome.locateRunner")}</button>
          {data.manual&&<button disabled={!!busy} onClick={()=>setupAction(t("dialogs.welcome.detecting"),"use_launcher")}>{t("dialogs.welcome.useLauncher")}</button>}
        </div>
        {data.manual&&<p>{t("dialogs.welcome.manualNote")}</p>}
        {data.runner&&<>
          <div className="setupLine"><strong>{t("dialogs.welcome.viseName")}</strong><span>{data.launcher?data.vise_version?"v"+data.vise_version:t("dialogs.welcome.detected"):t("dialogs.welcome.setupNeeded")}</span></div>
          <p><strong>{t("dialogs.welcome.streamingStrong")}</strong> · {t("dialogs.welcome.streamingBody")}</p>
          {data.launcher?<><p>{data.root===data.launcher?t("dialogs.welcome.foundPlugin"):t("dialogs.welcome.customFolder")}</p>
            <p>{t("dialogs.welcome.closeGamePlugins")}</p>
            {(["browser","vtol"] as const).map(plugin=>{
              const state=data[plugin]
              const label=plugin==="browser"?t("dialogs.welcome.browserLabel"):t("dialogs.welcome.vtolLabel")
              const action=state==="different"?t("dialogs.welcome.updateAction"):t("dialogs.welcome.installAction")
              return <div key={plugin}>
                <div className="setupLine"><strong>{label}</strong><span>{state==="installed"?t("dialogs.welcome.stateInstalled"):state==="different"?t("dialogs.welcome.stateDifferent"):t("dialogs.welcome.stateNotInstalled")}</span></div>
                <p>{plugin==="browser"?t("dialogs.welcome.browserDesc"):t("dialogs.welcome.vtolDesc")}</p>
                {state!=="installed"&&<button className="outline" disabled={!!busy}
                  onClick={()=>setupAction(state==="different"?t("dialogs.welcome.updatingPlugin"):t("dialogs.welcome.installingPlugin"),"install_plugin",plugin)}>{action} {label}</button>}
              </div>
            })}
          </>:<>
            <p>{t("dialogs.welcome.installVisePrompt")}</p>
            <button className="setupPrimary" disabled={!!busy} onClick={()=>setupAction(t("dialogs.welcome.installingVise"),"install_vise")}>{t("dialogs.welcome.installViseButton")}</button>
          </>}
        </>}
      </>}
      {busy&&<p role="status"><LoaderCircle className="spin" size={16}/> {busy}</p>}
      {notice(setupError,()=>setSetupError(""))}
      <footer><button disabled={!!busy} onClick={()=>setupAction(t("dialogs.welcome.checkingShort"))}><RefreshCw size={16}/>{t("dialogs.welcome.checkAgain")}</button>
        <button className={data?.launcher?"setupPrimary":"outline"} disabled={!!busy} onClick={finishWelcome}>{data?.launcher?t("dialogs.welcome.openWorkshop"):t("dialogs.welcome.skipForNow")}<ChevronRight size={16}/></button>
      </footer>
    </article>
  </dialog>
  {drag&&<div className="overlay"><Upload size={60}/>{t(page==="Wheels"?"wheels.dropPrompt":"import.dropPrompt")}</div>}
  </>
}

createRoot(document.getElementById("root")!).render(<Workshop/>)
