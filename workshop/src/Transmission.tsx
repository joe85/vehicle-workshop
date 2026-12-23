import { RotateCcw } from "lucide-react"
import { useTranslation } from "react-i18next"
import i18n from "./i18n"
import { ratioSettings, stockGears, type Setup, type Transmission } from "./simulation"

type Props={
  box:Transmission
  donor:string
  ratios:string[]
  setRatios:(values:string[])=>void
}

const fmt=(ratio:number)=>String(Number(ratio.toFixed(5)))
const gearName=(i:number)=>i===0?i18n.t("transmission.reverse"):i18n.t("transmission.gear", { num: i })

export function savedRatios(box:Transmission,overrides:Setup){
  if(!overrides.gearCount)return box.ratios.map(fmt)
  return Array.from({length:overrides.gearCount+1},(_,i)=>String(overrides["gearRatio."+i]))
}

function ratioError(values:string[],i:number){
  const v=Number(values[i])
  if(!Number.isFinite(v))return i18n.t("transmission.errors.enterNumber")
  if(i===0)return v>=-10&&v<=-0.1?"":i18n.t("transmission.errors.reverseRange")
  if(v<0.1||v>10)return i18n.t("transmission.errors.forwardRange")
  if(i>1&&Math.fround(v)>=Math.fround(Number(values[i-1])))return i18n.t("transmission.errors.mustDecrease", { gear: gearName(i), prev: i-1 })
  return ""
}

export function transmissionEdits(box:Transmission,overrides:Setup,ratios:string[]){
  const stock=box.ratios.map(fmt)
  const saved=savedRatios(box,overrides)
  const numeric=ratios.map(Number)
  const modified=numeric.length!==stock.length||numeric.some((v,i)=>v!==Number(stock[i]))
  const edits=modified?ratioSettings(numeric):{}
  const changes=[]
  if(saved.length!==ratios.length)changes.push({label:i18n.t("transmission.forwardGears"),from:saved.length-1,to:ratios.length-1})
  for(let i=0;i<Math.max(saved.length,ratios.length);i++){
    if(Number(saved[i])!==numeric[i])changes.push({label:gearName(i),from:saved[i]??"—",to:ratios[i]??"—"})
  }
  const error=ratios.map((_,i)=>ratioError(ratios,i)).find(Boolean)
  return {edits,changes,error,modified}
}

export function TransmissionEditor({box,donor,ratios,setRatios}:Props){
  const { t } = useTranslation()
  const stock=box.ratios.map(fmt)
  const scale=stockGears(box).gearSpeedScale*3.6
  const speeds=ratios.map(r=>Number(r)>=0.1?Math.round(scale/Number(r)):0)
  const peak=Math.max(1,...speeds)
  const reset=stock.length!==ratios.length||stock.some((v,i)=>Number(v)!==Number(ratios[i]))
  function resize(count:number){
    const next=ratios.slice(0,count+1)
    while(next.length<=count){
      const previous=Number(next[next.length-1])
      // Prefer the donor gear when restoring a shorter transmission.
      const original=stock[next.length]
      next.push(Number(original)<previous?original:String(Math.max(0.1,Math.round(previous*820)/1000)))
    }
    setRatios(next)
  }
  return <div className="gearEditor">
    <div className="gearHeader">
      <label htmlFor="gearCount">{t("transmission.forwardGears")}</label>
      <select id="gearCount" value={ratios.length-1} onChange={e=>resize(Number(e.target.value))}>
        {Array.from({length:10},(_,i)=><option key={i} value={i+1}>{i+1}</option>)}
      </select>
      <button disabled={!reset} onClick={()=>setRatios(stock)}><RotateCcw size={14}/>{t("transmission.resetToDonor")}</button>
    </div>
    <p>{t("transmission.summary", { donor, count: stock.length-1 })}</p>
    <div className="gearGrid gearHead"><span>{t("transmission.colGear")}</span><span>{t("transmission.colRatio")}</span><span>{t("transmission.colRedline")}</span></div>
    {ratios.map((v,i)=>{
      const error=ratioError(ratios,i)
      const change=(value:string)=>setRatios(ratios.map((r,index)=>index===i?value:r))
      const gName=gearName(i)
      return <div key={i} className="gearEntry">
        <div className="gearGrid">
          <label htmlFor={"gearRatio."+i}>{gName}<small>{stock[i]??t("transmission.added")}</small></label>
          <input id={"gearRatio."+i} type="number" min={i?0.1:-10} max={i?10:-0.1} step="0.001"
            aria-invalid={!!error} value={v} onChange={e=>change(e.target.value)}/>
          {i===0?<span className="gearReverse">{t("transmission.reverse")}</span>:<span className="gearSpeed">
            {error?"—":speeds[i]+" km/h"}<i style={{width:error?0:(100*speeds[i]/peak)+"%"}}/>
          </span>}
          {stock[i]!==undefined&&<button aria-label={t("transmission.resetGearAria", { gear: gName })} title={t("transmission.donorRatioTitle", { ratio: stock[i] })}
            disabled={Number(stock[i])===Number(v)} onClick={()=>change(stock[i])}><RotateCcw size={15}/></button>}
        </div>
        {error&&<p role="alert">{error}</p>}
      </div>
    })}
    <p>{t("transmission.footerNote")}</p>
  </div>
}
