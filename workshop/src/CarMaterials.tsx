import { useEffect, useMemo, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { LoaderCircle, RotateCcw, Eye, EyeOff, Lightbulb } from "lucide-react"
import { useTranslation } from "react-i18next"

export type MaterialOverrideEntry = {
  shader_index: number
  shader_name: string
  diffuse_tex?: string
  specular_tex?: string
  preset?: string
  color?: [number, number, number]
  color_mode?: "tint" | "replace"
  metalness?: number
  roughness?: number
  specular_intensity?: number
  fresnel?: number
  bumpiness?: number
  opacity?: number
  dirt_intensity?: number
  chrome?: boolean
}

export type MaterialsConfig = {
  overrides: MaterialOverrideEntry[]
}

type InspectedMaterialPart = {
  shader_index: number
  shader_name: string
  diffuse_tex: string | null
  specular_tex: string | null
  tris: number
  is_emissive: boolean
  is_glass: boolean
  is_paint: boolean
  is_chrome: boolean
  default_color: [number, number, number]
  default_metalness: number
  default_roughness: number
  default_specular: number
  default_fresnel: number
  default_bumpiness: number
  default_opacity: number
  tex_size: number | null
  tex_b64: string | null
  positions: number[]
  normals: number[]
  uvs: number[]
  indices: number[]
}

type MaterialsInspectReport = {
  parts: InspectedMaterialPart[]
  overrides: MaterialOverrideEntry[]
}

export const MATERIAL_PRESETS = [
  "auto",
  "standard",
  "metallic",
  "matte",
  "satin",
  "chrome",
  "brushed",
  "anodized",
  "plastic",
  "leather",
] as const

const PRESET_VALUES: Record<string, { metalness: number; roughness: number; chrome?: boolean }> = {
  standard: { metalness: 36 / 255, roughness: 60 / 255 },
  metallic: { metalness: 143 / 255, roughness: 60 / 255 },
  matte: { metalness: 0, roughness: 218 / 255 },
  satin: { metalness: 45 / 255, roughness: 120 / 255 },
  chrome: { metalness: 1.0, roughness: 0.02, chrome: true },
  brushed: { metalness: 1.0, roughness: 89 / 255 },
  anodized: { metalness: 222 / 255, roughness: 54 / 255 },
  plastic: { metalness: 0, roughness: 170 / 255 },
  leather: { metalness: 0, roughness: 135 / 255 },
}

function rgbToHex(rgb: [number, number, number]): string {
  return "#" + rgb.map((c) => Math.max(0, Math.min(255, Math.round(c))).toString(16).padStart(2, "0")).join("")
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace("#", "")
  return [
    parseInt(clean.slice(0, 2), 16) || 0,
    parseInt(clean.slice(2, 4), 16) || 0,
    parseInt(clean.slice(4, 6), 16) || 0,
  ]
}

function hasAnyEdit(e: MaterialOverrideEntry): boolean {
  return (
    (e.preset !== undefined && e.preset !== "auto") ||
    e.color !== undefined ||
    e.metalness !== undefined ||
    e.roughness !== undefined ||
    e.specular_intensity !== undefined ||
    e.fresnel !== undefined ||
    e.bumpiness !== undefined ||
    e.opacity !== undefined ||
    e.dirt_intensity !== undefined ||
    e.chrome !== undefined
  )
}

export function useMaterials(name: string, busy: boolean, enabled: boolean, queued?: MaterialsConfig, mods?: unknown) {
  const [report, setReport] = useState<MaterialsInspectReport | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [overrides, setOverrides] = useState<MaterialOverrideEntry[]>(queued?.overrides ?? [])
  const [dirty, setDirty] = useState(!!queued)
  const loadedKeyRef = useRef<string | null>(null)
  const dirtyRef = useRef(dirty)
  dirtyRef.current = dirty

  useEffect(() => {
    if (queued) {
      setOverrides(queued.overrides)
      setDirty(true)
    }
  }, [queued])

  const modsKey = mods ? JSON.stringify(mods) : ""
  const loadKey = `${name}::${modsKey}`

  useEffect(() => {
    if (!enabled || loadedKeyRef.current === loadKey) return
    let dead = false
    setLoading(true)
    setError(null)
    invoke<MaterialsInspectReport>("car_materials", { name, mods: mods ?? null })
      .then((res) => {
        if (dead) return
        loadedKeyRef.current = loadKey
        setReport(res)
        if (!queued && !dirtyRef.current) {
          setOverrides(res.overrides ?? [])
          setDirty(false)
        }
      })
      .catch((e) => {
        if (!dead) setError(String(e))
      })
      .finally(() => {
        if (!dead) setLoading(false)
      })
    return () => { dead = true }
  }, [name, enabled, loadKey])

  const updateOverride = (part: InspectedMaterialPart, patch: Partial<MaterialOverrideEntry>) => {
    setOverrides((prev) => {
      const idx = prev.findIndex((o) => o.shader_index === part.shader_index)
      const base: MaterialOverrideEntry = idx >= 0
        ? { ...prev[idx] }
        : {
            shader_index: part.shader_index,
            shader_name: part.shader_name,
            diffuse_tex: part.diffuse_tex ?? undefined,
            specular_tex: part.specular_tex ?? undefined,
          }
      const nextEntry: MaterialOverrideEntry = { ...base, ...patch }
      // Remove undefined keys cleanly
      for (const k of Object.keys(nextEntry) as (keyof MaterialOverrideEntry)[]) {
        if (nextEntry[k] === undefined) delete nextEntry[k]
      }
      const filtered = prev.filter((o) => o.shader_index !== part.shader_index)
      if (hasAnyEdit(nextEntry)) {
        filtered.push(nextEntry)
      }
      return filtered
    })
    setDirty(true)
  }

  const resetPart = (part: InspectedMaterialPart) => {
    setOverrides((prev) => prev.filter((o) => o.shader_index !== part.shader_index))
    setDirty(true)
  }

  const resetAll = () => {
    setOverrides([])
    setDirty(true)
  }

  return {
    report,
    loading,
    error,
    overrides,
    dirty: !busy && dirty,
    value: { overrides } as MaterialsConfig,
    updateOverride,
    resetPart,
    resetAll,
  }
}

export function useWheelMaterials(id: string, busy: boolean, enabled: boolean) {
  const [report, setReport] = useState<MaterialsInspectReport | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [overrides, setOverrides] = useState<MaterialOverrideEntry[]>([])
  const [dirty, setDirty] = useState(false)
  const loadedIdRef = useRef<string | null>(null)
  const dirtyRef = useRef(dirty)
  dirtyRef.current = dirty

  useEffect(() => {
    if (!id) {
      loadedIdRef.current = null
      setReport(null)
      setOverrides([])
      setDirty(false)
      return
    }
    if (!enabled || loadedIdRef.current === id) return
    let dead = false
    setLoading(true)
    setError(null)
    invoke<MaterialsInspectReport>("wheel_materials", { id })
      .then((res) => {
        if (dead) return
        loadedIdRef.current = id
        setReport(res)
        if (!dirtyRef.current) {
          setOverrides(res.overrides ?? [])
          setDirty(false)
        }
      })
      .catch((e) => {
        if (!dead) setError(String(e))
      })
      .finally(() => {
        if (!dead) setLoading(false)
      })
    return () => { dead = true }
  }, [id, enabled])

  const updateOverride = (part: InspectedMaterialPart, patch: Partial<MaterialOverrideEntry>) => {
    setOverrides((prev) => {
      const idx = prev.findIndex((o) => o.shader_index === part.shader_index)
      const base: MaterialOverrideEntry = idx >= 0
        ? { ...prev[idx] }
        : {
            shader_index: part.shader_index,
            shader_name: part.shader_name,
            diffuse_tex: part.diffuse_tex ?? undefined,
            specular_tex: part.specular_tex ?? undefined,
          }
      const nextEntry: MaterialOverrideEntry = { ...base, ...patch }
      for (const k of Object.keys(nextEntry) as (keyof MaterialOverrideEntry)[]) {
        if (nextEntry[k] === undefined) delete nextEntry[k]
      }
      const filtered = prev.filter((o) => o.shader_index !== part.shader_index)
      if (hasAnyEdit(nextEntry)) {
        filtered.push(nextEntry)
      }
      return filtered
    })
    setDirty(true)
  }

  const resetPart = (part: InspectedMaterialPart) => {
    setOverrides((prev) => prev.filter((o) => o.shader_index !== part.shader_index))
    setDirty(true)
  }

  const resetAll = () => {
    setOverrides([])
    setDirty(true)
  }

  const markSaved = () => setDirty(false)

  return {
    report,
    loading,
    error,
    overrides,
    dirty: !busy && dirty,
    value: { overrides } as MaterialsConfig,
    updateOverride,
    resetPart,
    resetAll,
    markSaved,
  }
}

// --- Minimal column-major 4x4 matrix math (zero external dependencies) ---
function mat4Mul(a: Float32Array, b: Float32Array): Float32Array {
  const out = new Float32Array(16)
  for (let c = 0; c < 4; c++) {
    for (let r = 0; r < 4; r++) {
      out[c * 4 + r] =
        a[0 * 4 + r] * b[c * 4 + 0] +
        a[1 * 4 + r] * b[c * 4 + 1] +
        a[2 * 4 + r] * b[c * 4 + 2] +
        a[3 * 4 + r] * b[c * 4 + 3]
    }
  }
  return out
}

function mat4Perspective(fovyRad: number, aspect: number, near: number, far: number): Float32Array {
  const f = 1.0 / Math.tan(fovyRad / 2)
  const nf = 1 / (near - far)
  const out = new Float32Array(16)
  out[0] = f / aspect
  out[5] = f
  out[10] = (far + near) * nf
  out[11] = -1
  out[14] = 2 * far * near * nf
  return out
}

function mat4LookAt(eye: [number, number, number], target: [number, number, number], up: [number, number, number]): Float32Array {
  let zx = eye[0] - target[0], zy = eye[1] - target[1], zz = eye[2] - target[2]
  let len = Math.hypot(zx, zy, zz) || 1
  zx /= len; zy /= len; zz /= len
  let xx = up[1] * zz - up[2] * zy
  let xy = up[2] * zx - up[0] * zz
  let xz = up[0] * zy - up[1] * zx
  len = Math.hypot(xx, xy, xz) || 1
  xx /= len; xy /= len; xz /= len
  const yx = zy * xz - zz * xy
  const yy = zz * xx - zx * xz
  const yz = zx * xy - zy * xx
  const out = new Float32Array(16)
  out[0] = xx; out[4] = xy; out[8] = xz; out[12] = -(xx * eye[0] + xy * eye[1] + xz * eye[2])
  out[1] = yx; out[5] = yy; out[9] = yz; out[13] = -(yx * eye[0] + yy * eye[1] + yz * eye[2])
  out[2] = zx; out[6] = zy; out[10] = zz; out[14] = -(zx * eye[0] + zy * eye[1] + zz * eye[2])
  out[3] = 0;  out[7] = 0;  out[11] = 0;  out[15] = 1
  return out
}

function mat4PickRegion(w: number, h: number, px: number, py: number): Float32Array {
  const ndcX = (px / w) * 2 - 1
  const ndcY = (py / h) * 2 - 1
  const out = new Float32Array(16)
  out[0] = w
  out[5] = h
  out[10] = 1
  out[12] = -ndcX * w
  out[13] = -ndcY * h
  out[15] = 1
  return out
}

const VS_SRC = `#version 300 es
precision highp float;
layout(location = 0) in vec3 aPos;
layout(location = 1) in vec3 aNormal;
layout(location = 2) in vec2 aUv;
uniform mat4 uMvp;
uniform vec2 uOutlineOffset;
out vec3 vWorldPos;
out vec3 vNormal;
out vec2 vUv;
void main() {
  vWorldPos = aPos;
  vNormal = aNormal;
  vUv = aUv;
  gl_Position = uMvp * vec4(aPos, 1.0);
  gl_Position.xy += uOutlineOffset * gl_Position.w;
}
`

// Studio PBR shader matching crates/rageconv/src/preview/studio.rs lighting model
const FS_SRC = `#version 300 es
precision highp float;
in vec3 vWorldPos;
in vec3 vNormal;
in vec2 vUv;

uniform vec4 uColor;       // rgb = base/tint color (sRGB 0..1), a = opacity
uniform vec3 uCamPos;
uniform int uMode;         // 0 = studio PBR, 1 = pick/outline flat
uniform int uHasTex;
uniform int uColorMode;    // 0 = default/tex, 1 = tint tex, 2 = replace solid
uniform int uIsGlass;
uniform int uIsEmissive;
uniform float uMetalness;
uniform float uRoughness;
uniform float uSpecular;
uniform float uFresnel;
uniform float uBumpiness;
uniform sampler2D uTex;

out vec4 outColor;

vec3 toLinear(vec3 c) {
  return pow(max(c, vec3(0.0)), vec3(2.2));
}

vec3 toSrgb(vec3 c) {
  return pow(max(c, vec3(0.0)), vec3(1.0 / 2.2));
}

void main() {
  if (uMode == 1) {
    outColor = uColor;
    return;
  }

  vec3 n = normalize(vNormal);
  if (length(vNormal) < 0.01) {
    n = normalize(cross(dFdx(vWorldPos), dFdy(vWorldPos)));
  }
  if (!gl_FrontFacing) n = -n;

  vec3 v = normalize(uCamPos - vWorldPos);
  float facing = clamp(abs(dot(n, v)), 0.0, 1.0);
  vec3 r = reflect(-v, n);
  float fresnel = pow(1.0 - facing, 4.0) * uFresnel;

  vec3 albedoSrgb = uColor.rgb;
  if (uHasTex == 1 && uColorMode != 2) {
    vec3 texSample = texture(uTex, vUv).rgb;
    if (uColorMode == 1) {
      albedoSrgb = texSample * uColor.rgb;
    } else {
      albedoSrgb = texSample;
    }
  }
  vec3 albedo = toLinear(albedoSrgb);

  // 5 studio softboxes matching studio.rs
  vec3 lPos[5] = vec3[5](
    vec3(-2.6, 2.6, 3.2),
    vec3(1.8, -0.5, 3.6),
    vec3(0.9, -3.2, 1.5),
    vec3(-3.5, -0.9, 1.0),
    vec3(1.8, 3.5, 0.8)
  );
  vec3 lCol[5] = vec3[5](
    vec3(1.00, 0.93, 0.84),
    vec3(0.92, 1.04, 1.18),
    vec3(1.20, 0.81, 0.56),
    vec3(0.75, 0.88, 1.08),
    vec3(1.00, 0.91, 0.78)
  );

  float gloss = clamp(1.0 - uRoughness, 0.0, 1.0);
  float shininess = mix(4.0, 180.0, gloss * gloss);
  vec3 irradiance = vec3(0.0);
  vec3 reflection = vec3(0.0);

  for (int i = 0; i < 5; i++) {
    vec3 l = normalize(lPos[i] - vWorldPos);
    float ndotl = max(dot(n, l), 0.0);
    float specAng = max(dot(r, l), 0.0);
    float specLobe = pow(specAng, shininess) * (0.25 + 0.75 * gloss);
    float broad = pow(specAng, 5.0) * 0.18;
    irradiance += lCol[i] * ndotl * 0.34;
    reflection += lCol[i] * (specLobe + broad) * uSpecular;
  }

  // Subtle normal contrast from bumpiness
  float bumpShade = mix(1.0, 0.88 + 0.24 * facing, clamp(uBumpiness, 0.0, 2.0) * 0.5);

  if (uIsGlass == 1) {
    float grazing = pow(1.0 - facing, 5.0) * clamp(uFresnel, 0.2, 2.5);
    vec3 env = vec3(0.09, 0.11, 0.15) + reflection * 0.45;
    vec3 col = mix(albedo * 0.35, env, clamp(grazing * 0.65 + 0.25, 0.0, 1.0));
    float alpha = clamp(uColor.a + grazing * 0.45, 0.08, 0.96);
    outColor = vec4(toSrgb(col), alpha);
    return;
  }

  if (uIsEmissive == 1) {
    vec3 lit = albedo * (0.85 + 0.35 * facing) + vec3(0.18, 0.16, 0.12);
    outColor = vec4(toSrgb(lit), 1.0);
    return;
  }

  float sky = exp(-pow((r.z - 0.64) / 0.39, 2.0));
  vec3 room = r.z < 0.0 ? vec3(0.06, 0.065, 0.075) : vec3(0.04, 0.045, 0.055) + vec3(0.28, 0.31, 0.36) * sky;

  vec3 ambient = vec3(0.024 + 0.036 * max(n.z, 0.0));
  vec3 diffuse = albedo * (ambient + irradiance * 0.85) * (1.0 - uMetalness) * bumpShade;
  vec3 metalRefl = albedo * room * uMetalness * (0.65 + 0.6 * uSpecular);
  vec3 spec = (1.0 + 0.65 * fresnel) * (reflection * 0.55 + room * (0.12 + 0.42 * gloss) + vec3(0.05) * fresnel);
  vec3 specTint = mix(vec3(1.0), albedo, uMetalness * 0.75);

  vec3 linearCol = diffuse + metalRefl + spec * specTint * (0.35 + 0.65 * gloss);
  // Shoulder tone mapping matching studio.rs
  float peak = max(linearCol.r, max(linearCol.g, linearCol.b));
  if (peak > 0.67) {
    float mapped = 0.67 + 0.33 * (1.0 - exp(-(peak - 0.67) / 0.33));
    linearCol *= mapped / peak;
  }
  outColor = vec4(toSrgb(linearCol), 1.0);
}
`

function compileProgram(gl: WebGL2RenderingContext): WebGLProgram | null {
  const vs = gl.createShader(gl.VERTEX_SHADER)
  const fs = gl.createShader(gl.FRAGMENT_SHADER)
  if (!vs || !fs) return null
  gl.shaderSource(vs, VS_SRC)
  gl.shaderSource(fs, FS_SRC)
  gl.compileShader(vs)
  gl.compileShader(fs)
  if (!gl.getShaderParameter(vs, gl.COMPILE_STATUS) || !gl.getShaderParameter(fs, gl.COMPILE_STATUS)) {
    return null
  }
  const prog = gl.createProgram()
  if (!prog) return null
  gl.attachShader(prog, vs)
  gl.attachShader(prog, fs)
  gl.linkProgram(prog)
  gl.deleteShader(vs)
  gl.deleteShader(fs)
  return gl.getProgramParameter(prog, gl.LINK_STATUS) ? prog : null
}

type GpuPart = {
  part: InspectedMaterialPart
  vao: WebGLVertexArrayObject
  vboPos: WebGLBuffer
  vboNorm: WebGLBuffer
  vboUv: WebGLBuffer
  ibo: WebGLBuffer
  tex: WebGLTexture | null
  count: number
}

function uploadPart(gl: WebGL2RenderingContext, part: InspectedMaterialPart): GpuPart | null {
  if (!part.positions.length || !part.indices.length) return null
  const vao = gl.createVertexArray()
  const vboPos = gl.createBuffer()
  const vboNorm = gl.createBuffer()
  const vboUv = gl.createBuffer()
  const ibo = gl.createBuffer()
  if (!vao || !vboPos || !vboNorm || !vboUv || !ibo) return null

  gl.bindVertexArray(vao)
  gl.bindBuffer(gl.ARRAY_BUFFER, vboPos)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(part.positions), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(0)
  gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0)

  gl.bindBuffer(gl.ARRAY_BUFFER, vboNorm)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(part.normals), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(1)
  gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 0, 0)

  gl.bindBuffer(gl.ARRAY_BUFFER, vboUv)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(part.uvs), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(2)
  gl.vertexAttribPointer(2, 2, gl.FLOAT, false, 0, 0)

  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo)
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint32Array(part.indices), gl.STATIC_DRAW)
  gl.bindVertexArray(null)

  let tex: WebGLTexture | null = null
  if (part.tex_b64 && part.tex_size) {
    const raw = atob(part.tex_b64)
    const bytes = new Uint8Array(raw.length)
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i)
    tex = gl.createTexture()
    if (tex) {
      gl.bindTexture(gl.TEXTURE_2D, tex)
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, part.tex_size, part.tex_size, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.REPEAT)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
      gl.bindTexture(gl.TEXTURE_2D, null)
    }
  }

  return { part, vao, vboPos, vboNorm, vboUv, ibo, tex, count: part.indices.length }
}

type Props = {
  materials: ReturnType<typeof useMaterials>
  busy: boolean
  onGoLights: () => void
}

export function CarMaterials({ materials, busy, onGoLights }: Props) {
  const { t } = useTranslation()
  const canvasRef = useRef<HTMLCanvasElement | null>(null)
  const [selectedIdx, setSelectedIdx] = useState<number | null>(null)
  const [hideGlass, setHideGlass] = useState(false)
  const [hiddenParts, setHiddenParts] = useState<Set<number>>(new Set())
  const [filterText, setFilterText] = useState("")
  const [pickLayerInfo, setPickLayerInfo] = useState<{ index: number; total: number } | null>(null)

  const camRef = useRef({ yaw: Math.PI * 0.35, pitch: 0.25, dist: 5.0, target: [0, 0, 0.2] as [number, number, number] })
  const homeTargetRef = useRef<[number, number, number]>([0, 0, 0.2])
  const drawRef = useRef<(() => void) | null>(null)
  const pickRef = useRef<((clientX: number, clientY: number) => void) | null>(null)
  const lastPickRef = useRef<{ px: number; py: number; camKey: string; hits: number[]; idx: number } | null>(null)
  const dragRef = useRef<{ active: boolean; mode: "orbit" | "pan"; x: number; y: number; moved: number }>({
    active: false,
    mode: "orbit",
    x: 0,
    y: 0,
    moved: 0,
  })

  const overrideMap = useMemo(() => {
    const m = new Map<number, MaterialOverrideEntry>()
    for (const o of materials.overrides) m.set(o.shader_index, o)
    return m
  }, [materials.overrides])

  const selectedPart = useMemo(
    () => materials.report?.parts.find((p) => p.shader_index === selectedIdx) ?? null,
    [materials.report, selectedIdx]
  )

  const filteredParts = useMemo(() => {
    const q = filterText.trim().toLowerCase()
    if (!q) return materials.report?.parts ?? []
    return (materials.report?.parts ?? []).filter((p) =>
      p.shader_name.toLowerCase().includes(q) ||
      (p.diffuse_tex?.toLowerCase().includes(q) ?? false) ||
      `#${p.shader_index}`.includes(q)
    )
  }, [materials.report, filterText])

  // Reset camera framing when report changes.
  useEffect(() => {
    const parts = materials.report?.parts
    if (!parts || !parts.length) return
    let minX = Infinity, minY = Infinity, minZ = Infinity
    let maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity
    for (const part of parts) {
      const p = part.positions
      for (let i = 0; i < p.length; i += 3) {
        if (p[i] < minX) minX = p[i]; if (p[i] > maxX) maxX = p[i]
        if (p[i + 1] < minY) minY = p[i + 1]; if (p[i + 1] > maxY) maxY = p[i + 1]
        if (p[i + 2] < minZ) minZ = p[i + 2]; if (p[i + 2] > maxZ) maxZ = p[i + 2]
      }
    }
    if (!Number.isFinite(minX)) return
    const cx = (minX + maxX) * 0.5, cy = (minY + maxY) * 0.5, cz = (minZ + maxZ) * 0.5
    const radius = Math.hypot(maxX - minX, maxY - minY, maxZ - minZ) * 0.5 || 2.5
    homeTargetRef.current = [cx, cy, cz]
    camRef.current = { yaw: Math.PI * 0.35, pitch: 0.25, dist: radius * 1.45, target: [cx, cy, cz] }
    setSelectedIdx(null)
    setHiddenParts(new Set())
    setPickLayerInfo(null)
    lastPickRef.current = null
  }, [materials.report])

  // WebGL2 lifecycle: upload meshes once per report, redraw on demand.
  useEffect(() => {
    const canvas = canvasRef.current
    const report = materials.report
    if (!canvas || !report) return
    const gl = canvas.getContext("webgl2", { antialias: true, alpha: true, stencil: true })
    if (!gl) return
    const prog = compileProgram(gl)
    if (!prog) return

    const uMvp = gl.getUniformLocation(prog, "uMvp")
    const uOutlineOffset = gl.getUniformLocation(prog, "uOutlineOffset")
    const uColor = gl.getUniformLocation(prog, "uColor")
    const uCamPos = gl.getUniformLocation(prog, "uCamPos")
    const uMode = gl.getUniformLocation(prog, "uMode")
    const uHasTex = gl.getUniformLocation(prog, "uHasTex")
    const uColorMode = gl.getUniformLocation(prog, "uColorMode")
    const uIsGlass = gl.getUniformLocation(prog, "uIsGlass")
    const uIsEmissive = gl.getUniformLocation(prog, "uIsEmissive")
    const uMetalness = gl.getUniformLocation(prog, "uMetalness")
    const uRoughness = gl.getUniformLocation(prog, "uRoughness")
    const uSpecular = gl.getUniformLocation(prog, "uSpecular")
    const uFresnel = gl.getUniformLocation(prog, "uFresnel")
    const uBumpiness = gl.getUniformLocation(prog, "uBumpiness")
    const uTex = gl.getUniformLocation(prog, "uTex")

    const gpuParts: GpuPart[] = []
    for (const p of report.parts) {
      const gp = uploadPart(gl, p)
      if (gp) gpuParts.push(gp)
    }

    // 1x1 offscreen FBO for Blender-style depth-peeling GPU picking
    const pickFbo = gl.createFramebuffer()
    const pickColor = gl.createRenderbuffer()
    const pickDepth = gl.createRenderbuffer()
    gl.bindFramebuffer(gl.FRAMEBUFFER, pickFbo)
    gl.bindRenderbuffer(gl.RENDERBUFFER, pickColor)
    gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, 1, 1)
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, pickColor)
    gl.bindRenderbuffer(gl.RENDERBUFFER, pickDepth)
    gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT16, 1, 1)
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, pickDepth)
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)

    const getCam = () => {
      const { yaw, pitch, dist, target } = camRef.current
      const cp = Math.cos(pitch), sp = Math.sin(pitch)
      const eye: [number, number, number] = [
        target[0] + dist * cp * Math.cos(yaw),
        target[1] + dist * cp * Math.sin(yaw),
        target[2] + dist * sp,
      ]
      return { eye, target }
    }

    const bindPartUniforms = (gp: GpuPart) => {
      const p = gp.part
      const ov = overrideMap.get(p.shader_index)
      const preset = ov?.preset && ov.preset !== "auto" ? PRESET_VALUES[ov.preset] : undefined
      const isChrome = ov?.chrome ?? preset?.chrome ?? p.is_chrome

      const col = ov?.color ?? p.default_color
      const opacity = ov?.opacity ?? p.default_opacity
      const metal = isChrome ? 1.0 : (ov?.metalness ?? preset?.metalness ?? p.default_metalness)
      const rough = isChrome ? 0.02 : (ov?.roughness ?? preset?.roughness ?? p.default_roughness)
      const spec = ov?.specular_intensity ?? p.default_specular
      const fresnel = ov?.fresnel ?? p.default_fresnel
      const bump = ov?.bumpiness ?? p.default_bumpiness

      gl.uniform4f(uColor, col[0] / 255, col[1] / 255, col[2] / 255, opacity)
      gl.uniform1i(uIsGlass, p.is_glass ? 1 : 0)
      gl.uniform1i(uIsEmissive, p.is_emissive ? 1 : 0)
      gl.uniform1f(uMetalness, metal)
      gl.uniform1f(uRoughness, rough)
      gl.uniform1f(uSpecular, spec)
      gl.uniform1f(uFresnel, fresnel)
      gl.uniform1f(uBumpiness, bump)

      const hasTex = gp.tex !== null && !p.is_paint && !isChrome
      gl.uniform1i(uHasTex, hasTex ? 1 : 0)
      if (hasTex && gp.tex) {
        gl.activeTexture(gl.TEXTURE0)
        gl.bindTexture(gl.TEXTURE_2D, gp.tex)
        gl.uniform1i(uTex, 0)
      }
      const cMode = ov?.color ? (ov.color_mode === "replace" ? 2 : 1) : 0
      gl.uniform1i(uColorMode, cMode)
    }

    const drawScene = () => {
      const dpr = window.devicePixelRatio || 1
      const w = Math.max(1, Math.floor(canvas.clientWidth * dpr))
      const h = Math.max(1, Math.floor(canvas.clientHeight * dpr))
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w
        canvas.height = h
      }
      gl.bindFramebuffer(gl.FRAMEBUFFER, null)
      gl.viewport(0, 0, w, h)
      gl.clearColor(0.07, 0.08, 0.1, 1.0)
      gl.stencilMask(0xff)
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT)
      gl.useProgram(prog)

      const { eye, target } = getCam()
      const proj = mat4Perspective((42 * Math.PI) / 180, w / h, 0.05, 120.0)
      const view = mat4LookAt(eye, target, [0, 0, 1])
      const mvp = mat4Mul(proj, view)
      gl.uniformMatrix4fv(uMvp, false, mvp)
      gl.uniform2f(uOutlineOffset, 0, 0)
      gl.uniform3f(uCamPos, eye[0], eye[1], eye[2])
      gl.uniform1i(uMode, 0)

      let selectedGpu: GpuPart | null = null

      // Pass 1: Opaque parts
      gl.disable(gl.BLEND)
      gl.enable(gl.DEPTH_TEST)
      gl.depthMask(true)
      for (const gp of gpuParts) {
        if (gp.part.is_glass || hiddenParts.has(gp.part.shader_index)) continue
        const isSel = gp.part.shader_index === selectedIdx
        if (isSel) {
          selectedGpu = gp
          gl.enable(gl.STENCIL_TEST)
          gl.stencilFunc(gl.ALWAYS, 1, 0xff)
          gl.stencilOp(gl.KEEP, gl.KEEP, gl.REPLACE)
        } else {
          gl.disable(gl.STENCIL_TEST)
        }
        bindPartUniforms(gp)
        gl.bindVertexArray(gp.vao)
        gl.drawElements(gl.TRIANGLES, gp.count, gl.UNSIGNED_INT, 0)
      }

      // Pass 2: Transparent glass parts
      if (!hideGlass) {
        gl.enable(gl.BLEND)
        gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA)
        gl.depthMask(false)
        for (const gp of gpuParts) {
          if (!gp.part.is_glass || hiddenParts.has(gp.part.shader_index)) continue
          const isSel = gp.part.shader_index === selectedIdx
          if (isSel) {
            selectedGpu = gp
            gl.enable(gl.STENCIL_TEST)
            gl.stencilFunc(gl.ALWAYS, 1, 0xff)
            gl.stencilOp(gl.KEEP, gl.KEEP, gl.REPLACE)
          } else {
            gl.disable(gl.STENCIL_TEST)
          }
          bindPartUniforms(gp)
          gl.bindVertexArray(gp.vao)
          gl.drawElements(gl.TRIANGLES, gp.count, gl.UNSIGNED_INT, 0)
        }
        gl.depthMask(true)
        gl.disable(gl.BLEND)
      }
      gl.disable(gl.STENCIL_TEST)

      // Pass 3: Stencil outline around selected part
      if (selectedGpu) {
        gl.enable(gl.STENCIL_TEST)
        gl.stencilFunc(gl.NOTEQUAL, 1, 0xff)
        gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP)
        gl.stencilMask(0x00)
        gl.disable(gl.DEPTH_TEST)
        gl.uniform1i(uMode, 1)
        gl.uniform4f(uColor, 1.0, 0.85, 0.35, 1.0)
        gl.bindVertexArray(selectedGpu.vao)
        const pxX = (2.5 * 2) / w
        const pxY = (2.5 * 2) / h
        for (let k = 0; k < 8; k++) {
          const a = (k * Math.PI) / 4
          gl.uniform2f(uOutlineOffset, Math.cos(a) * pxX, Math.sin(a) * pxY)
          gl.drawElements(gl.TRIANGLES, selectedGpu.count, gl.UNSIGNED_INT, 0)
        }
        gl.uniform2f(uOutlineOffset, 0, 0)
        gl.stencilMask(0xff)
        gl.disable(gl.STENCIL_TEST)
        gl.enable(gl.DEPTH_TEST)
      }
      gl.bindVertexArray(null)
    }

    const pickAt = (clientX: number, clientY: number) => {
      const rect = canvas.getBoundingClientRect()
      const cssW = Math.max(1, rect.width)
      const cssH = Math.max(1, rect.height)
      const px = clientX - rect.left
      const py = cssH - (clientY - rect.top)
      if (px < 0 || py < 0 || px >= cssW || py >= cssH) return

      const { yaw, pitch, dist, target } = camRef.current
      const camKey = `${yaw.toFixed(4)},${pitch.toFixed(4)},${dist.toFixed(3)},${target.map((v) => v.toFixed(3)).join(",")},${hideGlass},${Array.from(hiddenParts).join(".")}`

      const prev = lastPickRef.current
      if (prev && prev.camKey === camKey && Math.hypot(px - prev.px, py - prev.py) <= 4 && prev.hits.length > 0) {
        const nextIdx = (prev.idx + 1) % prev.hits.length
        prev.idx = nextIdx
        setSelectedIdx(prev.hits[nextIdx])
        setPickLayerInfo(prev.hits.length > 1 ? { index: nextIdx + 1, total: prev.hits.length } : null)
        return
      }

      const { eye } = getCam()
      const proj = mat4Perspective((42 * Math.PI) / 180, cssW / cssH, 0.05, 120.0)
      const view = mat4LookAt(eye, target, [0, 0, 1])
      const pickMat = mat4Mul(mat4PickRegion(cssW, cssH, px, py), mat4Mul(proj, view))

      gl.bindFramebuffer(gl.FRAMEBUFFER, pickFbo)
      gl.viewport(0, 0, 1, 1)
      gl.disable(gl.BLEND)
      gl.enable(gl.DEPTH_TEST)
      gl.depthMask(true)
      gl.useProgram(prog)
      gl.uniformMatrix4fv(uMvp, false, pickMat)
      gl.uniform2f(uOutlineOffset, 0, 0)
      gl.uniform1i(uMode, 1)

      const hits: number[] = []
      const seen = new Set<number>()
      const pixel = new Uint8Array(4)

      for (let pass = 0; pass < 24; pass++) {
        gl.clearColor(0, 0, 0, 0)
        gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
        let drewAny = false
        for (let idx = 0; idx < gpuParts.length; idx++) {
          const gp = gpuParts[idx]
          if (hideGlass && gp.part.is_glass) continue
          if (hiddenParts.has(gp.part.shader_index)) continue
          if (seen.has(gp.part.shader_index)) continue
          drewAny = true
          const id = idx + 1
          gl.uniform4f(uColor, (id & 0xff) / 255, ((id >> 8) & 0xff) / 255, ((id >> 16) & 0xff) / 255, 1.0)
          gl.bindVertexArray(gp.vao)
          gl.drawElements(gl.TRIANGLES, gp.count, gl.UNSIGNED_INT, 0)
        }
        if (!drewAny) break
        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel)
        const hit = pixel[0] | (pixel[1] << 8) | (pixel[2] << 16)
        if (hit > 0 && hit <= gpuParts.length) {
          const si = gpuParts[hit - 1].part.shader_index
          seen.add(si)
          hits.push(si)
        } else {
          break
        }
      }

      gl.bindFramebuffer(gl.FRAMEBUFFER, null)
      if (hits.length > 0) {
        lastPickRef.current = { px, py, camKey, hits, idx: 0 }
        setSelectedIdx(hits[0])
        setPickLayerInfo(hits.length > 1 ? { index: 1, total: hits.length } : null)
      } else {
        lastPickRef.current = null
        setSelectedIdx(null)
        setPickLayerInfo(null)
      }
    }

    drawRef.current = drawScene
    pickRef.current = pickAt
    drawScene()

    const ro = new ResizeObserver(() => drawScene())
    ro.observe(canvas)

    return () => {
      ro.disconnect()
      drawRef.current = null
      pickRef.current = null
      for (const gp of gpuParts) {
        gl.deleteVertexArray(gp.vao)
        gl.deleteBuffer(gp.vboPos)
        gl.deleteBuffer(gp.vboNorm)
        gl.deleteBuffer(gp.vboUv)
        gl.deleteBuffer(gp.ibo)
        if (gp.tex) gl.deleteTexture(gp.tex)
      }
      gl.deleteFramebuffer(pickFbo)
      gl.deleteRenderbuffer(pickColor)
      gl.deleteRenderbuffer(pickDepth)
      gl.deleteProgram(prog)
    }
  }, [materials.report, overrideMap, selectedIdx, hideGlass, hiddenParts])

  const togglePartVisible = (shaderIndex: number) => {
    setHiddenParts((prev) => {
      const next = new Set(prev)
      if (next.has(shaderIndex)) next.delete(shaderIndex)
      else next.add(shaderIndex)
      return next
    })
  }

  const setPresetView = (yaw: number, pitch = 0.18) => {
    camRef.current.yaw = yaw
    camRef.current.pitch = pitch
    camRef.current.target = [...homeTargetRef.current]
    drawRef.current?.()
  }

  if (materials.loading) {
    return (
      <div className="tuneLoading">
        <LoaderCircle size={18} className="spin" /> {t("tune.materials.loading")}
      </div>
    )
  }
  if (materials.error) {
    return <div className="tuneError">{materials.error}</div>
  }
  if (!materials.report) {
    return <div className="tuneLoading">{t("tune.materials.unavailable")}</div>
  }

  const activeOv = selectedPart ? overrideMap.get(selectedPart.shader_index) : undefined
  const activePreset = activeOv?.preset ?? "auto"
  const presetVal = activePreset !== "auto" ? PRESET_VALUES[activePreset] : undefined
  const activeChrome = selectedPart ? (activeOv?.chrome ?? presetVal?.chrome ?? selectedPart.is_chrome) : false
  const activeColor = selectedPart ? (activeOv?.color ?? selectedPart.default_color) : [200, 200, 200] as [number, number, number]
  const activeColorMode = activeOv?.color_mode ?? "tint"
  const activeMetalness = selectedPart ? (activeOv?.metalness ?? presetVal?.metalness ?? selectedPart.default_metalness) : 0
  const activeRoughness = selectedPart ? (activeOv?.roughness ?? presetVal?.roughness ?? selectedPart.default_roughness) : 0.4
  const activeSpecular = selectedPart ? (activeOv?.specular_intensity ?? selectedPart.default_specular) : 0.8
  const activeFresnel = selectedPart ? (activeOv?.fresnel ?? selectedPart.default_fresnel) : 1.0
  const activeBumpiness = selectedPart ? (activeOv?.bumpiness ?? selectedPart.default_bumpiness) : 1.0
  const activeOpacity = selectedPart ? (activeOv?.opacity ?? selectedPart.default_opacity) : 1.0
  const activeDirt = activeOv?.dirt_intensity ?? 1.0

  return (
    <div className="lightsView matView">
      <div className="matSidebar">
        <div className="matEditorPane">
          {selectedPart ? (
            selectedPart.is_emissive ? (
              <div className="matCard">
                <div className="matHeader">
                  <div>
                    <div className="matTitle">{selectedPart.diffuse_tex || selectedPart.shader_name}</div>
                    <div className="matSub">{selectedPart.shader_name} · #{selectedPart.shader_index} · {selectedPart.tris} tris · {t("tune.materials.emissiveBadge")}</div>
                  </div>
                  <button
                    type="button"
                    className="matIconBtn"
                    title={hiddenParts.has(selectedPart.shader_index) ? t("tune.materials.showPart") : t("tune.materials.hidePart")}
                    onClick={() => togglePartVisible(selectedPart.shader_index)}
                  >
                    {hiddenParts.has(selectedPart.shader_index) ? <EyeOff size={15} /> : <Eye size={15} />}
                  </button>
                </div>
                <p style={{ color: "var(--amber)", marginTop: 8, fontSize: 13 }}>{t("tune.materials.emissiveNotice")}</p>
                <button type="button" className="tuneApply" style={{ marginTop: 10, width: "100%" }} onClick={onGoLights}>
                  <Lightbulb size={15} /> {t("tune.materials.goToLights")}
                </button>
              </div>
            ) : (
              <div className="matCard">
                <div className="matHeader">
                  <div style={{ minWidth: 0 }}>
                    <div className="matTitle">{selectedPart.diffuse_tex || selectedPart.shader_name}</div>
                    <div className="matSub">
                      {selectedPart.shader_name} · #{selectedPart.shader_index} · {selectedPart.tris}t
                      {pickLayerInfo ? ` · ${t("tune.materials.layerInfo", pickLayerInfo)}` : ""}
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
                    <button
                      type="button"
                      className="matIconBtn"
                      title={hiddenParts.has(selectedPart.shader_index) ? t("tune.materials.showPart") : t("tune.materials.hidePart")}
                      onClick={() => togglePartVisible(selectedPart.shader_index)}
                    >
                      {hiddenParts.has(selectedPart.shader_index) ? <EyeOff size={15} /> : <Eye size={15} />}
                    </button>
                    <button
                      type="button"
                      className="matIconBtn"
                      title={t("tune.materials.resetPart")}
                      disabled={busy || !activeOv}
                      onClick={() => materials.resetPart(selectedPart)}
                    >
                      <RotateCcw size={15} />
                    </button>
                  </div>
                </div>

                <div className="matRow">
                  <select
                    className="lightsSelect matSelect"
                    value={activePreset}
                    disabled={busy}
                    onChange={(e) => {
                      const p = e.target.value
                      const pv = p !== "auto" ? PRESET_VALUES[p] : undefined
                      materials.updateOverride(selectedPart, {
                        preset: p === "auto" ? undefined : p,
                        metalness: pv?.metalness,
                        roughness: pv?.roughness,
                        chrome: pv?.chrome,
                      })
                    }}
                  >
                    {MATERIAL_PRESETS.map((p) => (
                      <option key={p} value={p}>{t(`tune.materials.presets.${p}`)}</option>
                    ))}
                  </select>
                  <label className="matChromePill">
                    <input
                      type="checkbox"
                      checked={activeChrome}
                      disabled={busy}
                      onChange={(e) => materials.updateOverride(selectedPart, { chrome: e.target.checked ? true : undefined })}
                    />
                    <span>{t("tune.materials.chromeLabel")}</span>
                  </label>
                </div>

                <div className="matRow">
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <input
                      type="color"
                      value={rgbToHex(activeColor)}
                      disabled={busy}
                      onChange={(e) => materials.updateOverride(selectedPart, { color: hexToRgb(e.target.value), color_mode: activeColorMode })}
                      style={{ width: 32, height: 24, border: "none", background: "transparent", cursor: "pointer", padding: 0 }}
                    />
                    <span style={{ fontSize: 12, fontFamily: "monospace", color: "#c1c1cb" }}>{rgbToHex(activeColor)}</span>
                    {activeOv?.color && (
                      <button type="button" className="matIconBtn" disabled={busy} onClick={() => materials.updateOverride(selectedPart, { color: undefined, color_mode: undefined })}>
                        <RotateCcw size={12} />
                      </button>
                    )}
                  </div>
                  {selectedPart.diffuse_tex && !selectedPart.is_glass && (
                    <select
                      className="lightsSelect"
                      style={{ width: "auto", padding: "4px 8px", fontSize: 12 }}
                      value={activeColorMode}
                      disabled={busy || !activeOv?.color}
                      onChange={(e) => materials.updateOverride(selectedPart, { color_mode: e.target.value as "tint" | "replace" })}
                    >
                      <option value="tint">{t("tune.materials.colorModeTint")}</option>
                      <option value="replace">{t("tune.materials.colorModeReplace")}</option>
                    </select>
                  )}
                </div>

                <div className="matGrid">
                  <div className="matCell">
                    <div className="matCellHead"><span>{t("tune.materials.metalness")}</span><span className="tuneVal">{Math.round(activeMetalness * 100)}%</span></div>
                    <input type="range" min={0} max={1} step={0.01} value={activeMetalness} disabled={busy || activeChrome}
                      onChange={(e) => materials.updateOverride(selectedPart, { metalness: Number(e.target.value) })} />
                  </div>
                  <div className="matCell">
                    <div className="matCellHead"><span>{t("tune.materials.roughness")}</span><span className="tuneVal">{Math.round(activeRoughness * 100)}%</span></div>
                    <input type="range" min={0.01} max={1} step={0.01} value={activeRoughness} disabled={busy || activeChrome}
                      onChange={(e) => materials.updateOverride(selectedPart, { roughness: Number(e.target.value) })} />
                  </div>
                  <div className="matCell">
                    <div className="matCellHead"><span>{t("tune.materials.specular")}</span><span className="tuneVal">{activeSpecular.toFixed(2)}</span></div>
                    <input type="range" min={0} max={2} step={0.05} value={activeSpecular} disabled={busy}
                      onChange={(e) => materials.updateOverride(selectedPart, { specular_intensity: Number(e.target.value) })} />
                  </div>
                  <div className="matCell">
                    <div className="matCellHead"><span>{t("tune.materials.fresnel")}</span><span className="tuneVal">{activeFresnel.toFixed(2)}</span></div>
                    <input type="range" min={0} max={5} step={0.05} value={activeFresnel} disabled={busy}
                      onChange={(e) => materials.updateOverride(selectedPart, { fresnel: Number(e.target.value) })} />
                  </div>
                  <div className="matCell">
                    <div className="matCellHead"><span>{t("tune.materials.bumpiness")}</span><span className="tuneVal">{activeBumpiness.toFixed(2)}</span></div>
                    <input type="range" min={0} max={3} step={0.05} value={activeBumpiness} disabled={busy}
                      onChange={(e) => materials.updateOverride(selectedPart, { bumpiness: Number(e.target.value) })} />
                  </div>
                  <div className="matCell">
                    <div className="matCellHead"><span>{t("tune.materials.dirtIntensity")}</span><span className="tuneVal">{activeDirt.toFixed(2)}x</span></div>
                    <input type="range" min={0} max={2} step={0.05} value={activeDirt} disabled={busy}
                      onChange={(e) => materials.updateOverride(selectedPart, { dirt_intensity: Number(e.target.value) })} />
                  </div>
                  {(selectedPart.is_glass || selectedPart.shader_name.includes("alpha")) && (
                    <div className="matCell" style={{ gridColumn: "1 / -1" }}>
                      <div className="matCellHead"><span>{t("tune.materials.opacity")}</span><span className="tuneVal">{Math.round(activeOpacity * 100)}%</span></div>
                      <input type="range" min={0.05} max={1} step={0.01} value={activeOpacity} disabled={busy}
                        onChange={(e) => materials.updateOverride(selectedPart, { opacity: Number(e.target.value) })} />
                    </div>
                  )}
                </div>
              </div>
            )
          ) : (
            <div className="matCard">
              <p style={{ fontSize: 13, color: "#9ea2b3", margin: 0 }}>{t("tune.materials.pickPrompt")}</p>
            </div>
          )}
        </div>

        <div className="matListPane">
          <div className="matListBar">
            <input
              type="search"
              className="matSearch"
              placeholder={t("tune.materials.filterPlaceholder")}
              value={filterText}
              onChange={(e) => setFilterText(e.target.value)}
            />
            <button
              type="button"
              className="matIconBtn"
              title={t("tune.materials.resetAll")}
              disabled={busy || materials.overrides.length === 0}
              onClick={materials.resetAll}
            >
              <RotateCcw size={14} />
            </button>
          </div>
          <div className="matListScroll">
            {filteredParts.map((part) => {
              const ov = overrideMap.get(part.shader_index)
              const col = ov?.color ?? part.default_color
              const cssColor = rgbToHex(col)
              const isHidden = hiddenParts.has(part.shader_index)
              return (
                <div key={part.shader_index} className="matItemRow" data-hidden={isHidden}>
                  <button
                    type="button"
                    className="lightsItem"
                    aria-selected={part.shader_index === selectedIdx}
                    onClick={() => {
                      setSelectedIdx(part.shader_index)
                      setPickLayerInfo(null)
                    }}
                  >
                    <span className="lightsDot" style={{ color: cssColor, background: cssColor }} />
                    <span className="matItemName">
                      #{part.shader_index} · {part.diffuse_tex || part.shader_name}
                    </span>
                    <span className="lightsItemMeta">
                      {part.is_emissive ? t("tune.materials.emissiveShort") : ov ? "● " : ""}{part.tris}t
                    </span>
                  </button>
                  <button
                    type="button"
                    className="matVisBtn"
                    title={isHidden ? t("tune.materials.showPart") : t("tune.materials.hidePart")}
                    onClick={() => togglePartVisible(part.shader_index)}
                  >
                    {isHidden ? <EyeOff size={13} /> : <Eye size={13} />}
                  </button>
                </div>
              )
            })}
          </div>
        </div>
      </div>

      <div className="lightsCanvasWrap">
        <canvas
          ref={canvasRef}
          onContextMenu={(e) => e.preventDefault()}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId)
            const mode = e.button === 2 || e.button === 1 || e.shiftKey ? "pan" : "orbit"
            dragRef.current = { active: true, mode, x: e.clientX, y: e.clientY, moved: 0 }
          }}
          onPointerMove={(e) => {
            if (!dragRef.current.active) return
            const dx = e.clientX - dragRef.current.x
            const dy = e.clientY - dragRef.current.y
            dragRef.current.x = e.clientX
            dragRef.current.y = e.clientY
            dragRef.current.moved += Math.hypot(dx, dy)
            if (dragRef.current.mode === "pan") {
              const { yaw, pitch, dist, target } = camRef.current
              const scale = (dist * 2 * Math.tan((21 * Math.PI) / 180)) / (e.currentTarget.clientHeight || 500)
              const sy = Math.sin(yaw), cy = Math.cos(yaw)
              const sp = Math.sin(pitch), cp = Math.cos(pitch)
              const rx = -sy, ry = cy
              const ux = -sp * cy, uy = -sp * sy, uz = cp
              camRef.current.target = [
                target[0] + (-rx * dx + ux * dy) * scale,
                target[1] + (-ry * dx + uy * dy) * scale,
                target[2] + uz * dy * scale,
              ]
            } else {
              camRef.current.yaw -= dx * 0.008
              camRef.current.pitch = Math.max(-1.45, Math.min(1.45, camRef.current.pitch + dy * 0.008))
            }
            drawRef.current?.()
          }}
          onPointerUp={(e) => {
            if (dragRef.current.active && dragRef.current.mode === "orbit" && dragRef.current.moved < 4) {
              pickRef.current?.(e.clientX, e.clientY)
            }
            dragRef.current.active = false
          }}
          onWheel={(e) => {
            e.preventDefault()
            camRef.current.dist = Math.max(0.8, Math.min(40, camRef.current.dist * (e.deltaY > 0 ? 1.1 : 0.9)))
            drawRef.current?.()
          }}
        />
        <div className="lightsToolbar">
          <button type="button" onClick={() => setPresetView(Math.PI * 0.5)}>{t("tune.lights.viewFront")}</button>
          <button type="button" onClick={() => setPresetView(-Math.PI * 0.5)}>{t("tune.lights.viewRear")}</button>
          <button type="button" onClick={() => setPresetView(Math.PI)}>{t("tune.lights.viewLeft")}</button>
          <button type="button" onClick={() => setPresetView(0)}>{t("tune.lights.viewRight")}</button>
          <button type="button" aria-pressed={hideGlass} onClick={() => setHideGlass((v) => !v)}>
            <Eye size={13} /> {hideGlass ? t("tune.materials.showGlass") : t("tune.materials.hideGlass")}
          </button>
          {hiddenParts.size > 0 && (
            <button type="button" onClick={() => setHiddenParts(new Set())}>
              <Eye size={13} /> {t("tune.materials.showAll", { count: hiddenParts.size })}
            </button>
          )}
        </div>
        <div className="lightsHint">
          {pickLayerInfo
            ? `${t("tune.materials.layerInfo", pickLayerInfo)} · ${t("tune.materials.hint", { count: materials.report.parts.length })}`
            : t("tune.materials.hint", { count: materials.report.parts.length })}
        </div>
      </div>
    </div>
  )
}
