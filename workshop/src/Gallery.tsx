import { useEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ChevronLeft, ChevronRight, Maximize2, X, ZoomIn, ZoomOut } from "lucide-react"

export const views = [
  { view: "quarter", label: "Front ¾" },
  { view: "front", label: "Front" },
  { view: "side", label: "Side" },
  { view: "rear", label: "Rear ¾" },
] as const
export type Angle = typeof views[number]["view"]
type Shot = typeof views[number] & { url: string }
type Car = {name:string; installed:boolean; image:string|null}

export function Gallery({car, title, preferred}: {car:Car; title:string; preferred:Angle}) {
  const [shots, setShots] = useState<Shot[]>([])
  const [index, setIndex] = useState(0)
  const [zoom, setZoom] = useState(false)
  const [size, setSize] = useState("")
  const viewer = useRef<HTMLDialogElement>(null)
  const viewport = useRef<HTMLDivElement>(null)
  const {name,installed,image} = car
  useEffect(() => {
    let active = true
    const urls: string[] = []
    setShots([])
    setIndex(0)
    Promise.all(views.map(async item => {
      try {
        const bytes = await invoke<ArrayBuffer>("gallery_image", {name,installed,view:item.view})
        if (!active) return
        const url = URL.createObjectURL(new Blob([bytes], {type:"image/png"}))
        urls.push(url)
        const preload = new Image()
        preload.src = url
        await preload.decode()
        return {...item, url}
      } catch {
        // Older imports only have the original single image.
        if (item.view === "quarter" && image) return {...item,url:image}
      }
    })).then(results => {
      if(active) {
        const available=results.filter((s):s is Shot => !!s)
        setIndex(Math.max(0,available.findIndex(s=>s.view===preferred)))
        setShots(available)
      }
    })
    return () => {active = false; urls.forEach(url => URL.revokeObjectURL(url))}
  }, [name, installed, image, preferred])

  function choose(i:number) {
    setZoom(false)
    setIndex((i+shots.length)%shots.length)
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
  },[index,shots.length])
  useEffect(() => {
    const box = viewport.current
    if (box && zoom) box.scrollTo((box.scrollWidth-box.clientWidth)/2,(box.scrollHeight-box.clientHeight)/2)
  },[zoom])

  const shot = shots[index]
  if(!shot) return image ? <div className="gallery" aria-busy="true">
    <div className="stage"><img src={image} alt={title}/></div>
    <div className="angles pending" aria-hidden="true"><div/><div/><div/></div>
  </div> : null
  const arrows = shots.length>1 && <>
    <button aria-label="Previous view" className="prev" onClick={()=>choose(index-1)}><ChevronLeft/></button>
    <button aria-label="Next view" className="next" onClick={()=>choose(index+1)}><ChevronRight/></button>
  </>
  return <>
    <div className={'gallery'+(shots.length===1?' single':'')}>
      <div className="stage">
        <button className="picture" aria-label="Open full resolution" onClick={()=>viewer.current?.showModal()}>
          <img key={shot.view} alt={title+' '+shot.label} src={shot.url} onLoad={e=>setSize(e.currentTarget.naturalWidth+' × '+e.currentTarget.naturalHeight)}/>
          <span>{shot.label}</span><Maximize2 size={19}/>
        </button>
        {arrows}
      </div>
      {shots.length>1&&<div className="angles">{shots.map((s,i)=>i!==index&&
        <button key={s.view} onClick={()=>choose(i)} aria-label={'Show '+s.label}>
          <img src={s.url} alt=""/><span>{s.label}</span>
        </button>)}</div>}
    </div>
    <dialog ref={viewer} className="viewer" aria-label="Full resolution gallery" onClose={e=>{e.stopPropagation();setZoom(false)}}>
      <header><strong>{title}</strong><span>{shot.label} · {size}</span>
        <button onClick={()=>setZoom(!zoom)}>{zoom?<ZoomOut/>:<ZoomIn/>}{zoom?'Fit':'100%'}</button>
        <button aria-label="Close full resolution" onClick={()=>viewer.current?.close()}><X/></button>
      </header>
      <div ref={viewport} className={'viewport'+(zoom?' actual':'')}>
        <img src={shot.url} alt={title+' '+shot.label} onClick={()=>setZoom(!zoom)}/>
      </div>
      {arrows}
    </dialog>
  </>
}
