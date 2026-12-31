import { useEffect, useLayoutEffect, useRef, useState, type ImgHTMLAttributes } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ChevronLeft, ChevronRight, LoaderCircle, Maximize2, X, ZoomIn, ZoomOut } from "lucide-react"
import { useTranslation } from "react-i18next"
import { displayAngle, views, type Angle, type Frames } from "./previewFrames"

type Car = {name:string; installed:boolean; image:string|null}

// Each mounted image owns its URL, even if the gallery and a card share a frame.
export function PreviewImage({frame,...attrs}: ImgHTMLAttributes<HTMLImageElement> & {frame:Blob|string}) {
  const ref = useRef<HTMLImageElement>(null)
  useLayoutEffect(() => {
    if (typeof frame === "string") {
      ref.current!.src = frame
      return
    }
    const url = URL.createObjectURL(frame)
    ref.current!.src = url
    return () => URL.revokeObjectURL(url)
  }, [frame])
  return <img {...attrs} ref={ref}/>
}

export function Gallery({car, title, preferred, pending, live}: {
  car:Car; title:string; preferred:Angle; pending:boolean; live?:Frames
}) {
  const { t } = useTranslation()
  const [saved, setSaved] = useState<Frames>({})
  const [chosen, setChosen] = useState<Angle>()
  const [zoom, setZoom] = useState(false)
  const [size, setSize] = useState("")
  const viewer = useRef<HTMLDialogElement>(null)
  const viewport = useRef<HTMLDivElement>(null)
  const {name,installed,image} = car
  const streamed = useRef<Frames | undefined>(undefined)
  useLayoutEffect(() => {
    if (pending) {
      streamed.current = live
      if (live) setSaved(live)
      return
    }
    // The completed stream is the saved gallery. Keep its images, selection
    // and full-screen viewer mounted across the dashboard refresh.
    const received = streamed.current
    streamed.current = undefined
    if (received && views.every(({view}) => received[view])) return
    let active = true
    for (const {view} of views) {
      if (received?.[view]) continue
      invoke<ArrayBuffer>("gallery_image", {name,installed,view}).then(bytes => {
        if (!active) return
        const frame = new Blob([bytes], {type:"image/png"})
        setSaved(prev => ({...prev, [view]:frame}))
      }).catch(() => {
        // Older imports can have only the original single image.
        if (active && view === "quarter" && image) setSaved(prev => ({...prev, quarter:image}))
      })
    }
    return () => {active = false}
  }, [name, installed, image, pending, live])

  const frames = live ?? saved
  const shots = views.filter(s => frames[s.view])
  const current = displayAngle(frames, preferred, chosen)
  const index = shots.findIndex(s => s.view === current)
  function choose(i:number) {
    setZoom(false)
    setChosen(shots[(i+shots.length)%shots.length].view)
  }
  useEffect(() => {
    function navigate(e:KeyboardEvent) {
      if(!shots.length || e.target instanceof HTMLInputElement) return
      if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        e.preventDefault()
        choose(index + (e.key === "ArrowLeft" ? -1 : 1))
      }
    }
    window.addEventListener("keydown",navigate)
    return () => window.removeEventListener("keydown",navigate)
  },[index,frames])
  useEffect(() => {
    const box = viewport.current
    if (box && zoom) box.scrollTo((box.scrollWidth-box.clientWidth)/2,(box.scrollHeight-box.clientHeight)/2)
  },[zoom])

  const shot = shots[index]
  if(!shot) return pending || image ? <div className="gallery" aria-busy="true">
    {pending ? <div className="stage rendering" role="status">
      <LoaderCircle className="spin" size={36}/>
      {live?t("vehicle.previewCard.rendering"):t("vehicle.previewCard.queued")}
    </div> : <div className="stage"><img src={image!} alt={title}/></div>}
    <div className="angles pending" aria-hidden="true"><div/><div/><div/></div>
  </div> : null
  const arrows = shots.length>1 && <>
    <button aria-label={t("gallery.prevView")} className="prev" onClick={()=>choose(index-1)}><ChevronLeft/></button>
    <button aria-label={t("gallery.nextView")} className="next" onClick={()=>choose(index+1)}><ChevronRight/></button>
  </>
  const shotLabel = t(shot.labelKey)
  return <>
    <div className={'gallery'+(!pending && shots.length===1?' single':'')}>
      <div className="stage">
        <button className="picture" aria-label={t("gallery.openFull")} onClick={()=>{
          setChosen(shot.view)
          viewer.current?.showModal()
        }}>
          <PreviewImage key={shot.view} alt={title+' '+shotLabel} frame={frames[shot.view]!}
            onLoad={e=>setSize(e.currentTarget.naturalWidth+' × '+e.currentTarget.naturalHeight)}/>
          <span>{shotLabel}</span><Maximize2 size={19}/>
        </button>
        {pending && <span className="frameProgress" role="status">
          <LoaderCircle className="spin" size={14}/>{t("vehicle.previewCard.rendering")} {shots.length}/{views.length}
        </span>}
        {arrows}
      </div>
      {(pending || shots.length>1)&&<div className="angles">{views.map(s=>{
        if(s.view===shot.view) return null
        const label = t(s.labelKey)
        const frame = frames[s.view]
        if(!frame) return pending ? <div className="waitingAngle" key={s.view}><span>{label}</span></div> : null
        return <button key={s.view} onClick={()=>{setChosen(s.view);setZoom(false)}} aria-label={t("gallery.showView", { label })}>
          <PreviewImage frame={frame} alt=""/><span>{label}</span>
        </button>
      })}</div>}
    </div>
    <dialog ref={viewer} className="viewer" aria-label={t("gallery.fullGallery")} onClose={e=>{e.stopPropagation();setZoom(false)}}>
      <header><strong>{title}</strong><span>{shotLabel} · {size}</span>
        <button onClick={()=>setZoom(!zoom)}>{zoom?<ZoomOut/>:<ZoomIn/>}{zoom?t("gallery.fit"):t("gallery.actual")}</button>
        <button aria-label={t("gallery.closeFull")} onClick={()=>viewer.current?.close()}><X/></button>
      </header>
      <div ref={viewport} className={'viewport'+(zoom?' actual':'')}>
        <PreviewImage frame={frames[shot.view]!} alt={title+' '+shotLabel} onClick={()=>setZoom(!zoom)}/>
      </div>
      {arrows}
    </dialog>
  </>
}
