import { useEffect, useId, useMemo, useState } from "react"
import { Info, Play, RotateCcw, Square } from "lucide-react"
import { useTranslation } from "react-i18next"
import { atTime, raceProgress, simulate, type Run, type Setup } from "./simulation"

type Rival={name:string; title:string}
type Props={setup:Setup; rival:Setup; opponents:Rival[]; against:string; choose:(id:string)=>void; loading:boolean; error:string}
const gold="#ffbc60", blue="#95b4d6", mint="#58ddaf"
const seconds=(t:number|undefined|null)=>t==null?"—":t.toFixed(2)
const kmh=(v:number)=>Math.round(v*3.6)
const lapTime=(t:number|null)=>t===null?"—":Math.floor(t/60)+":"+(t%60).toFixed(2).padStart(5,"0")
const coords=(angle:number,r:number)=>[62+Math.cos(angle)*r,61+Math.sin(angle)*r]
const angle=(f:number)=>Math.PI*(0.75+1.5*f)
function Gauge({value,max,unit}:{value:number;max:number;unit:string}){
  const f=Math.min(1,value/max)
  const arc="M "+coords(angle(0),48)+" A 48 48 0 1 1 "+coords(angle(1),48)
  return <svg viewBox="0 0 124 108" className="dynGauge" role="img" aria-label={value+" "+unit}>
    <path d={arc} stroke="#3a393d" strokeWidth="5" fill="none"/>
    <path d={arc} pathLength="100" stroke={gold} strokeWidth="5" strokeDasharray={100*f+" 100"} fill="none"/>
    {Array.from({length:31},(_,i)=>{
      const [x,y]=coords(angle(i/30),40),[x2,y2]=coords(angle(i/30),i%5?43:46)
      return <line key={i} x1={x} x2={x2} y1={y} y2={y2} stroke={i/30<=f?gold:"#696970"}/>
    })}
    <circle cx={coords(angle(f),48)[0]} cy={coords(angle(f),48)[1]} r="3.1" fill="#fff"/>
    <text x="62" y="65" textAnchor="middle" fontSize="28" fontWeight="650" fill="white">{value}</text>
    <text x="62" y="80" textAnchor="middle" fontSize="10" letterSpacing="1" fill="#b7b5be">{unit}</text>
    <text x="25" y="106" fontSize="9" fill="#aaa">0</text>
    <text x="99" y="106" textAnchor="end" fontSize="9" fill="#aaa">{max}</text>
  </svg>
}

function useReplay(duration:number){
  const [time,setTime]=useState<number|null>(null)
  const running=time!==null
  useEffect(()=>{
    if(!running)return
    const start=performance.now()
    let id:number
    function tick(now:number){
      const t=(now-start)/1000
      if(t>=duration){setTime(null);return}
      setTime(t)
      id=requestAnimationFrame(tick)
    }
    id=requestAnimationFrame(tick)
    return ()=>cancelAnimationFrame(id)
  },[running,duration])
  return {time:time??duration,running,toggle:()=>setTime(running?null:0)}
}
function Gauges({run}:{run:Run}){
  const { t } = useTranslation()
  const {time,running,toggle}=useReplay(run.end.time)
  const p=atTime(run.points,time)
  return <div className="dynPanel">
    <div className="dynTitle"><h4>{t("performance.fullThrottleRun")}</h4><span>{Math.round(p.distance)} m · {seconds(time)} s</span></div>
    <div className="dynDials">
      <Gauge value={kmh(p.speed)} max={Math.max(100,Math.ceil(kmh(run.top)/50)*50)} unit="KM/H"/>
      <Gauge value={Math.round(p.rpm*100)} max={100} unit="RPM %"/>
      <div><small>{t("performance.gear")}</small><strong>{p.gear+1}</strong><span>{t("performance.ofGears", { count: run.gears.length })}</span></div>
    </div>
    <div className="dynBottom"><span>{run.finish?t("performance.to1km", { seconds: seconds(run.finish) }):t("performance.incomplete1km")} · {t("performance.shifts", { count: run.shifts.length })}</span>
      <button onClick={toggle} disabled={!run.end.time}>{running?<Square size={12}/>:<RotateCcw size={13}/>}{running?t("performance.stop"):t("performance.replay")}</button>
    </div>
  </div>
}

function Key({color,label,dash=false}:{color:string;label:string;dash?:boolean}){
  return <span className="dynKey" title={label}><i style={{borderColor:color,borderStyle:dash?"dashed":"solid"}}/><span style={{overflow:"hidden",textOverflow:"ellipsis"}}>{label}</span></span>
}
const steps=[0,1,2,3,4]
function Graph({run,rival,label}:{run:Run;rival?:Run;label:string}){
  const { t } = useTranslation()
  const id=useId(), gears=run.gears
  const xMax=rival?1000:Math.max(100,Math.ceil((kmh(run.top)+16)/40)*40)
  const yMax=rival?Math.max(40,Math.ceil(kmh(Math.max(run.end.speed,rival.end.speed))/40)*40):
    Math.max(4,Math.ceil(Math.max(run.wheel(gears[0]*0.69,0),run.drag(xMax/3.6))/4)*4)
  const x=(n:number)=>37+334*n/xMax, y=(n:number)=>143-117*n/yMax
  const samples=(a:number,b:number,fn:(n:number)=>number)=>Array.from({length:64},(_,i)=>{
    const v=a+(b-a)*i/63
    return x(v)+","+y(fn(v/3.6))
  }).join(" ")
  function line(r:Run){
    const stride=Math.ceil(r.points.length/170)
    return r.points.filter((p,i)=>i%stride===0||p===r.end).map(p=>x(p.distance)+","+y(p.speed*3.6)).join(" ")
  }
  const topX=x(run.top*3.6)
  return <div className="dynPanel">
    <div className="dynTitle"><h4>{rival?t("performance.speedOverDistance"):t("performance.wheelForceVsDrag")}</h4><span>{rival?"1,000 m":t("performance.byGear")}</span></div>
    <svg className="dynPlot" viewBox="0 0 390 169" role="img" aria-label={rival?t("performance.speedGraphAria"):t("performance.forceGraphAria")}>
      <defs><linearGradient id={id} x2="0" y2="1"><stop stopColor={gold} stopOpacity=".16"/><stop offset="100%" stopColor={gold} stopOpacity="0"/></linearGradient></defs>
      <g stroke="#37373d" strokeWidth=".8">{steps.map(i=><path key={i} d={"M37 "+y(i*yMax/4)+"H371 M"+x(i*xMax/4)+" 26V143"}/>)}</g>
      <g fontSize="10" fill="#aaaab5">
        {steps.map(i=><g key={i}><text x={x(i*xMax/4)} y="158" textAnchor="middle">{i*xMax/4}</text>
          <text x="30" y={y(i*yMax/4)+3} textAnchor="end">{i*yMax/4}</text></g>)}
        <text x="10" y="13">{rival?"km/h":"m/s²"}</text>
        <text x="371" y="13" textAnchor="end">{rival?"m":"km/h"}</text>
      </g>
      {rival?<>
        <polygon points={line(run)+" "+x(run.end.distance)+",143 37,143"} fill={"url(#"+id+")"}/>
        <polyline points={line(rival)} stroke={blue} strokeDasharray="5 4" fill="none" strokeWidth="2"/>
        <polyline points={line(run)} stroke={gold} fill="none" strokeWidth="2.2"/>
        {run.shifts.map((p,i)=><circle key={i} cx={x(p.distance)} cy={y(p.speed*3.6)} r="2.8" fill="#fff" stroke="#161619"/>)}
      </>:<>
        {gears.map((max,i)=>{
          const start=i?gears[i-1]*3.6:0, end=Math.min(max*3.6,xMax)
          if(start>=end||i>run.topGear)return null
          return <g key={i}>
            <polyline stroke={gold} fill="none" strokeWidth="2.2" points={samples(start,end,v=>run.wheel(v,i))}/>
            {i>0&&<line x1={x(start)} x2={x(start)} y1={y(run.wheel(start/3.6,i-1))} y2={y(run.wheel(start/3.6,i))} stroke="#86828a" strokeDasharray="2 3"/>}
            <text x={x((start+end)/2)} y={y(run.wheel((start+end)/7.2,i))-7} fill="#eee" textAnchor="middle" fontSize="10">{i+1}</text>
          </g>
        })}
        <polyline points={samples(0,xMax,run.drag)} stroke={blue} strokeWidth="2" fill="none" strokeDasharray="5 4"/>
        {run.top>0&&<>
          <line x1={topX} y1="25" x2={topX} y2="143" stroke={mint} opacity=".65"/>
          <circle cx={topX} cy={y(run.drag(run.top))} r="3.8" fill={mint} stroke="#121216"/>
          <text x={Math.min(322,Math.max(118,topX))} y="14" textAnchor="end" fontSize="10" fill={mint}>{kmh(run.top)} km/h</text>
        </>}
      </>}
    </svg>
    <div className="dynBottom">
      <Key color={gold} label={rival?t("performance.yourTune"):t("performance.wheelForceVsDrag").split(" vs")[0]}/>
      <Key color={blue} label={rival?label:t("performance.dragRolling")} dash/>
      <span className="dynDot" style={{color:rival?"white":mint}}>● {rival?t("performance.shift"):t("performance.topSpeedLabel")}</span>
    </div>
  </div>
}
function RaceCar({color,progress}:{color:string;progress:number}){
  const offset=progress*100+"%"
  return <svg className="dynCar" viewBox="0 0 62 28" style={{left:offset,transform:"translateX(-"+offset+")",color}} aria-hidden="true">
    <path fill="#08090b" d="M7 2h12v24H7zm36 0h12v24H43z"/>
    <path fill="currentColor" d="M3 6Q4 2 12 2L44 2Q59 3 60 9V19Q59 25 44 26H12Q4 26 3 22Z"/>
    <path fill="#1d222a" d="M15 6L22 5V23L15 22Q12 14 15 6M36 5L44 6Q48 14 44 22L36 23Q40 14 36 5M19 4H38L34 6H23ZM19 24H38L34 22H23Z"/>
    <path fill="#ffffff55" d="M24 7H34L35 10H24ZM47 6L56 8L49 9ZM47 22L56 20L49 19Z"/>
    <path stroke="#ff6b4b" strokeWidth="2" d="M5 5V11M5 17V23"/>
    <path stroke="white" strokeWidth="2" d="M57 6L59 11M57 22L59 17"/>
  </svg>
}
function Race({run,rival,label,children,disabled}:{run:Run;rival:Run;label:string;children:React.ReactNode;disabled:boolean}){
  const { t } = useTranslation()
  const raceEnd=(r:Run)=>(r.quarter??r.end).time
  const duration=Math.max(raceEnd(run),raceEnd(rival))
  const {time,running,toggle}=useReplay(duration)
  const [started,start]=useState(false)
  const tVal=started?time:0
  const gap=run.quarter&&rival.quarter?rival.quarter.time-run.quarter.time:null
  const verdict=gap===null?t("performance.incomplete"):Math.abs(gap)<0.005?t("performance.tie"):gap>0?t("performance.ahead", { seconds: seconds(Math.abs(gap)) }):t("performance.behind", { seconds: seconds(Math.abs(gap)) })
  const result=(r:Run)=>seconds(running&&time<raceEnd(r)?time:r.quarter?.time)
  return <div className="dynPanel dynRace">
    <div className="dynTitle"><h4>{t("performance.dragRaceTitle")}</h4><span>{running?seconds(tVal)+" s":started?t("performance.finished"):t("performance.standingStart")}</span></div>
    <div className="dynRivals">{children}
      <button disabled={disabled||!duration} onClick={()=>{start(!running);toggle()}}>
        {running?<Square size={12}/>:<Play size={12} fill="currentColor"/>}{running?t("performance.stop"):t("performance.race")}
      </button>
    </div>
    <div className="dynTrack">
      {[run,rival].map((r,i)=><div key={i}><RaceCar progress={raceProgress(r,tVal)} color={i?blue:gold}/></div>)}
      <div className="dynMarkers">{steps.map(i=><span key={i}>{i*330}{i===4?" ft":""}</span>)}</div>
    </div>
    <div className="dynResults">
      <div><strong>{result(run)} s</strong><small>{t("performance.yourTune")}</small></div>
      <span>{running?t("performance.racing"):disabled?"—":verdict}</span>
      <div><strong>{disabled?"—":result(rival)+" s"}</strong><small title={label}>{label}</small></div>
    </div>
  </div>
}

export function Performance({setup,rival,against,choose,opponents,loading,error}:Props){
  const { t } = useTranslation()
  // A tune change resets playback, including a race in progress.
  const key=JSON.stringify(setup), rivalKey=JSON.stringify(rival)
  const run=useMemo(()=>simulate(setup),[key])
  const other=useMemo(()=>simulate(rival),[rivalKey])
  const label=opponents.find(o=>o.name===against)?.title??t("performance.original")
  const [info,setInfo]=useState(false)
  const stats=[
    [t("performance.topSpeed"),String(kmh(run.top)),"km/h",run.top?t("performance.gearSub", { num: run.topGear+1 }):t("performance.noLaunch")],
    [t("performance.sprint"),seconds(run.sprint?.time),"s",run.sprint?t("performance.shiftCount", { count: run.sprint.gear }):t("performance.notReached")],
    [t("performance.quarterMile"),seconds(run.quarter?.time),"s",run.quarter?t("performance.trapSpeed", { speed: kmh(run.quarter.speed) }):t("performance.notReached")],
    [t("performance.lapEstimate"),lapTime(run.lap),"",t("performance.testCircuit")],
  ]
  return <div className="dyn">
    <div className="dynTop"><h3>{t("performance.title")}</h3>
      <button aria-expanded={info} onClick={()=>setInfo(!info)}><Info size={14}/>{t("performance.howItWorks")}</button>
    </div>
    {info&&<div className="dynInfo">
      {t("performance.howItWorksBody")}
    </div>}
    <div className="dynStats">{stats.map(([title,value,unit,sub])=><div key={title}>
      <small>{title}</small><strong>{value}</strong> {value!=="—"&&<span>{unit}</span>}<div>{sub}</div>
    </div>)}</div>
    <div className="dynPanels">
      <Gauges key={key} run={run}/>
      <Graph run={run} label=""/>
      {loading||error?<div className="dynPanel dynMessage" role="status">{error||t("performance.loadingComparison")}</div>:
        <Graph run={run} rival={other} label={label}/>}
      <Race key={key+against+rivalKey} run={run} rival={other} label={label} disabled={loading||!!error}>
        <select aria-label={t("performance.compareAgainst")} value={against} onChange={e=>choose(e.target.value)}>
          {opponents.map(o=><option key={o.name} value={o.name}>{o.title}</option>)}
        </select>
      </Race>
    </div>
  </div>
}
