import {useTranslation} from "react-i18next"
import {useRef,type PointerEvent} from "react"
import {Crosshair,Minus,Plus,RotateCcw} from "lucide-react"
import {layout,maxSize,minSize,original,sameLayout,type Layout} from "./plate"

type Geometry=ReturnType<typeof layout>
type Props={geometry:Geometry,locked:boolean,change:(value:Layout)=>void}

export function LayoutControls({geometry,locked,change}:Props){
  const {t}=useTranslation()
  const {value,maxX,maxY}=geometry
  function slider(key:keyof Layout,label:string,min:number,max:number){
    return <div className="plateSetting">
      <span>{label}</span>
      <div>
        {key==="size"&&<>
          <button aria-label={t("plate.decrease")} disabled={value.size<=min} onClick={()=>change({...value,size:value.size-5})}><Minus size={17}/></button>
          <output>{value.size}%</output>
          <button aria-label={t("plate.increase")} disabled={value.size>=max} onClick={()=>change({...value,size:value.size+5})}><Plus size={17}/></button>
        </>}
        <input type="range" min={min} max={max} value={value[key]} aria-label={label}
          aria-valuetext={value[key]+"%"} onChange={e=>change({...value,[key]:e.currentTarget.valueAsNumber})}/>
        {key!=="size"&&<output>{value[key]}%</output>}
      </div>
    </div>
  }
  return <fieldset className="plateControls" disabled={locked} aria-label={t("plate.layout")}>
    {slider("size",t("plate.size"),minSize,maxSize)}
    {slider("x",t("plate.horizontal"),-maxX,maxX)}
    {slider("y",t("plate.vertical"),-maxY,maxY)}
    <button className="plateCenter" onClick={()=>change({...value,x:0,y:0})}><Crosshair size={18}/>{t("plate.center")}</button>
    <button className="plateDefault" disabled={sameLayout(value)} onClick={()=>change(original)}><RotateCcw size={16}/>{t("plate.resetLayout")}</button>
  </fieldset>
}

export function LetterBox({geometry,locked,change,children}:Props&{children:React.ReactNode}){
  const {value,cx,cy,w,h}=geometry
  const drag=useRef<{
    id:number,left:number,top:number,ratio:number,start:Layout,
    corner?:string,w:number,h:number,moved:boolean
  }|null>(null)

  function begin(e:PointerEvent<HTMLDivElement>){
    if(locked||!e.isPrimary||e.button!==0)return
    const box=e.currentTarget
    const target=e.target as HTMLElement
    // Leave Shift-selection to the native field. A plain click still places the caret.
    if(target instanceof HTMLInputElement&&e.shiftKey)return
    const corner=target.dataset.corner
    if(corner||target===box)e.preventDefault()
    box.setPointerCapture(e.pointerId)
    drag.current={id:e.pointerId,left:e.clientX,top:e.clientY,ratio:1024/box.parentElement!.getBoundingClientRect().width,
      start:value,corner,w,h,moved:false}
  }
  function move(e:PointerEvent<HTMLDivElement>){
    const d=drag.current
    if(!d||d.id!==e.pointerId||locked)return
    const dx=e.clientX-d.left,dy=e.clientY-d.top
    if(!d.moved){
      if(Math.hypot(dx,dy)<3)return
      d.moved=true
      e.currentTarget.querySelector("input")?.blur()
      e.currentTarget.dataset.dragging="true"
    }
    if(d.corner){
      // Project movement onto the corner diagonal, scaling about the center.
      const u=d.corner.endsWith("e")?d.w:-d.w
      const v=d.corner.startsWith("s")?d.h:-d.h
      const factor=1+2*d.ratio*(dx*u+dy*v)/(u*u+v*v)
      change({...d.start,size:d.start.size*factor})
    }else{
      change({...d.start,x:d.start.x+dx*d.ratio/10.24,y:d.start.y+dy*d.ratio/5.12})
    }
  }
  return <div className="letterBox" style={{left:cx/10.24+"%",top:cy/5.12+"%",width:w/10.24+"%",height:h/5.12+"%"}}
    onPointerDown={begin} onPointerMove={move}
    onLostPointerCapture={e=>{drag.current=null;delete e.currentTarget.dataset.dragging}}>
    {children}
    {!locked&&["nw","ne","sw","se"].map(c=><span key={c} data-corner={c} aria-hidden="true"/>)}
  </div>
}
