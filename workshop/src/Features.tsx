import { useEffect, useState, type ReactNode } from "react"
import { invoke } from "@tauri-apps/api/core"
import { AudioLines, Disc3, Rocket, SlidersHorizontal } from "lucide-react"
import { useTranslation } from "react-i18next"

const drawing=(paths:ReactNode)=><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7}
  strokeLinecap="round" strokeLinejoin="round">{paths}</svg>

// Labels are in vehicle.features. The converter decides what a car has: crates/rageconv/src/package/features.rs
// has the same keys with a detection rule for each. It never reports a feature that it cannot confirm.
const icons={
  convertible:drawing(<><path d="M4.5 17H3a1 1 0 0 1-1-1v-2.6c0-.7.5-1.3 1.2-1.4L8 11.2h12.2c1 0 1.8.8 1.8 1.8v3a1 1 0 0 1-1 1h-1.5M9 17h6"/>
    <path d="m8 11.2 3.2-4.2M14.5 11.2V9.5h2.3"/><circle cx="6.75" cy="17" r="2.1"/><circle cx="17.25" cy="17" r="2.1"/></>),
  hydraulics:drawing(<><path d="M7 3h10M7 21h10M12 3v2.5M12 18.5V21"/><path d="m8 5.5 8 2.6-8 2.6 8 2.6-8 2.6 8 2.6"/></>),
  rockets:<Rocket strokeWidth={1.7}/>,
  vtol:drawing(<><path d="M12 2.5c1 1 1.4 2.5 1.4 4V8l7.6 4v2l-7.6-1.5V15l2.1 1.7V18H8.5v-1.3l2.1-1.7v-2.5L3 14v-2l7.6-4V6.5c0-1.5.4-3 1.4-4Z"/>
    <path d="M6.5 17.5V21m-1.5-1.5L6.5 21 8 19.5M17.5 17.5V21M16 19.5l1.5 1.5 1.5-1.5"/></>),
  popup_headlights:drawing(<><rect x="4" y="11" width="16" height="6" rx="1.5"/><path d="M2 20.5h20M7 17v3.5M17 17v3.5M12 7.5v-4M7 8 5 4.5M17 8l2-3.5"/></>),
  minigun:drawing(<><circle cx="8" cy="12" r="5.5"/><circle cx="8" cy="9" r=".8"/><circle cx="10.6" cy="13.5" r=".8"/><circle cx="5.4" cy="13.5" r=".8"/>
    <path d="M13 9.5h9M13.5 12H22M13 14.5h9"/></>),
  cold_gas_thrusters:drawing(<><path d="M8 3h8l-1 4h2l1.5 4h-13L7 7h2Z"/><path d="M8 14c0 2-2 2.5-2 4.5M12 14v7M16 14c0 2 2 2.5 2 4.5"/></>),
  time_travel:drawing(<><circle cx="12" cy="12" r="9"/><path d="M12 12.5V18M12 12.5 7.5 8M12 12.5 16.5 8"/><circle cx="12" cy="12.5" r="1"/></>),
  tuned:<SlidersHorizontal strokeWidth={1.7}/>,
  custom_wheels:<Disc3 strokeWidth={1.7}/>,
  custom_engine_sounds:<AudioLines strokeWidth={1.7}/>,
  laser:drawing(<><path d="M10 12h12M6 12H2M6 12 3.5 9.5M6 12l-2.5 2.5M6 12V7.5M6 12v4.5M6 12l2.5-2.5M6 12l2.5 2.5"/></>),
}
type Feature=keyof typeof icons
const known=(key:string):key is Feature=>Object.hasOwn(icons,key)

type Request={
  name:string
  root:string
  wheelWidthPct:number
  /** Differs after the same name is imported again. */
  imported:string
  /** Changes whenever the car can have another package. */
  state:string
}

/** The confirmed features of the open car. They appear as soon as its package is ready. */
export function useFeatures(car?:Request):Feature[]{
  const [result,setResult]=useState<{car:string;features:Feature[]}>()
  const identity=car&&JSON.stringify([car.root,car.name,car.imported])
  useEffect(()=>{
    if(!car||!identity)return
    // A late answer for another car, import or package must not replace the current one.
    let active=true
    const {name,root,wheelWidthPct}=car
    invoke<string[]>("car_features",{name,root,wheelWidthPct})
      .then(keys=>keys.filter(known),()=>[])
      .then(features=>{if(active)setResult({car:identity,features})})
    return ()=>{active=false}
  },[identity,car?.state,car?.wheelWidthPct])
  return result&&result.car===identity?result.features:[]
}

/** Puts the features beside the file list. Without any, the list keeps its place in the dialog. */
export function Features({features,children}:{features:Feature[];children:ReactNode}){
  const { t } = useTranslation()
  if(!features.length)return children
  return <div className="overviewColumns">
    <section>{children}</section>
    <section className="features" aria-labelledby="featuresTitle">
      <h2 className="fileHeader" id="featuresTitle">{t("vehicle.featuresHeader")}</h2>
      <ul>{features.map(key=><li key={key}><span aria-hidden="true">{icons[key]}</span>{t(`vehicle.features.${key}`)}</li>)}</ul>
    </section>
  </div>
}
