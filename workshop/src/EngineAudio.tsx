import {useEffect, useRef, useState} from "react"
import {invoke} from "@tauri-apps/api/core"
import {AudioLines, LoaderCircle, Pause, Play, Repeat, Volume2} from "lucide-react"
import {useTranslation} from "react-i18next"
import "./engineAudio.css"

type Clip = {id:string; frames:number; rate:number; peaks:number[]}
type Bank = {bank:string; clips:Clip[]; registered:boolean}

export function EngineAudio({name}:{name:string}){
  const {t}=useTranslation()
  const [bank,setBank]=useState<Bank|null>()
  const [error,setError]=useState("")
  const [active,setActive]=useState("")
  const [loading,setLoading]=useState(false)
  const [playing,setPlaying]=useState(false)
  const [position,setPosition]=useState(0)
  const [volume,setVolume]=useState(.65)
  const [loop,setLoop]=useState(false)
  const player=useRef<HTMLAudioElement>(null)
  const request=useRef(0)

  useEffect(()=>{
    let live=true
    const audio=player.current!
    invoke<Bank|null>("engine_audio",{name}).then(data=>{
      if(live)setBank(data)
    }).catch(e=>{if(live)setError(String(e))})
    return ()=>{
      live=false
      request.current++
      audio.pause()
      if(audio.src)URL.revokeObjectURL(audio.src)
      audio.removeAttribute("src")
      audio.load()
    }
  },[name])

  async function toggle(id:string){
    const audio=player.current!
    const token=++request.current
    setError("")
    if(active===id && !audio.paused){audio.pause();return}
    try{
      if(active!==id || !audio.src){
        audio.pause()
        setActive(id)
        setLoading(true)
        setPosition(0)
        const bytes=await invoke<ArrayBuffer>("engine_clip",{name,clip:id})
        if(token!==request.current)return
        if(audio.src)URL.revokeObjectURL(audio.src)
        audio.src=URL.createObjectURL(new Blob([bytes],{type:"audio/wav"}))
      }
      await audio.play()
    }catch(e){
      if(token===request.current){setError(String(e));setActive("")}
    }finally{
      if(token===request.current)setLoading(false)
    }
  }
  useEffect(()=>{player.current!.volume=volume},[volume])
  const hasClips=!!bank?.clips.length
  return <div className="engineAudio">
    <audio ref={player} loop={loop} onPlaying={()=>setPlaying(true)} onPause={()=>setPlaying(false)}
      onTimeUpdate={e=>setPosition(e.currentTarget.currentTime)} onEnded={()=>{setPlaying(false);setPosition(0)}}/>
    {error&&<div className="tuneError" role="alert">{error}</div>}
    {bank===undefined?!error&&<div className="tuneLoading"><LoaderCircle className="spin"/>{t("audio.loading")}</div>:
    !bank||!hasClips?<div className="audioEmpty"><AudioLines size={32}/><h2>{t(bank?"audio.unsupported":"audio.empty")}</h2>
      <p>{t(bank?"audio.format":"audio.donor")}</p></div>:
    <div className="audioContent">
      <div className="audioBar">
        <div><h2>{t("audio.title")}</h2><p>{bank.bank}.awc · {t("audio.source")}</p></div>
        <button aria-pressed={loop} onClick={()=>setLoop(!loop)}><Repeat size={17}/>{t("audio.loop")}</button>
        <label><Volume2 size={18}/><input type="range" aria-label={t("audio.volume")} min="0" max="1" step=".01"
          value={volume} onChange={e=>setVolume(+e.target.value)}/></label>
      </div>
      {(!bank.registered||bank.clips.length!==6)&&<p className="audioNotice">{t("audio.previewOnly")}</p>}
      <div className="audioColumns">
        {(["engine","exhaust"] as const).map(group=><section key={group}>
          <h3>{t(`audio.${group}`)}</h3>
          {(["idle","accel","decel"] as const).map(mode=>{
            const clip=bank.clips.find(c=>c.id===group+"_"+mode)
            if(!clip)return null
            const selected=active===clip.id
            const pause=selected&&playing
            const duration=clip.frames/clip.rate
            const peak=Math.max(1,...clip.peaks)
            const label=t(`audio.${group}`)+" · "+t(`audio.${mode}`)
            return <div key={mode} className={"audioClip"+(selected?" selected":"")}>
              <button disabled={selected&&loading} onClick={()=>toggle(clip.id)}
                aria-label={t(pause?"audio.pause":"audio.play")+" "+label}>
                {selected&&loading?<LoaderCircle size={17} className="spin"/>:
                  pause?<Pause size={16} fill="currentColor"/>:<Play size={16} fill="currentColor"/>}
              </button>
              <div className="clipDetails">
                <div><strong>{t(`audio.${mode}`)}</strong><small>{clip.rate/1000} kHz</small>
                  <span>{selected&&position>0&&position.toFixed(1)+" / "}{duration.toFixed(1)} s</span>
                </div>
                <div className="audioWave" aria-hidden="true">
                  {clip.peaks.map((v,i)=><i key={i} className={selected&&i/clip.peaks.length<position/duration?"played":""}
                    style={{height:Math.max(6,v/peak*100)+"%"}}/>)}
                </div>
                {selected&&!loading&&<input type="range" aria-label={t("audio.seek")+" "+label}
                  min="0" step=".01" max={duration} value={position}
                  onChange={e=>{player.current!.currentTime=+e.target.value;setPosition(+e.target.value)}}/>}
              </div>
            </div>
          })}
        </section>)}
      </div>
    </div>}
  </div>
}
