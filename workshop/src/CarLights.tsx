import { useEffect, useMemo, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { LoaderCircle, RotateCcw, Eye } from "lucide-react"
import { useTranslation } from "react-i18next"

export type LightOverrideEntry = {
  id: string
  center: [number, number, number]
  role?: string
  intensity?: number
}

export type LightsConfig = {
  overrides: LightOverrideEntry[]
  halogen_fade?: boolean
}

type InspectedIsland = {
  id: string
  center: [number, number, number]
  bbox_min: [number, number, number]
  bbox_max: [number, number, number]
  tris: number
  detected_role: string
  role: string | null
  intensity: number | null
  positions: number[]
  indices: number[]
}

type InspectedMesh = {
  positions: number[]
  indices: number[]
}

type LightsInspectReport = {
  body: InspectedMesh
  islands: InspectedIsland[]
  overrides: LightOverrideEntry[]
  halogen_fade?: boolean
}

export const LIGHT_ROLES = [
  "auto",
  "headlight_l",
  "headlight_r",
  "headlight_hi_l",
  "headlight_hi_r",
  "drlight_lf",
  "drlight_rf",
  "indicator_lf",
  "indicator_rf",
  "indicator_lr",
  "indicator_rr",
  "taillight_l",
  "taillight_r",
  "brakelight_l",
  "brakelight_r",
  "brakelight_m",
  "reversinglight_l",
  "reversinglight_r",
  "always_on",
  "off",
] as const

function roleColor(role: string): [number, number, number] {
  if (role.startsWith("headlight_hi")) return [0.65, 0.88, 1.0]
  if (role.startsWith("headlight")) return [0.95, 0.98, 1.0]
  if (role.startsWith("drlight")) return [0.85, 0.96, 1.0]
  if (role.startsWith("indicator")) return [1.0, 0.62, 0.08]
  if (role.startsWith("brakelight")) return [1.0, 0.14, 0.14]
  if (role.startsWith("taillight")) return [0.85, 0.08, 0.12]
  if (role.startsWith("reversinglight")) return [0.95, 0.95, 0.98]
  if (role === "always_on") return [1.0, 0.86, 0.35]
  if (role === "off") return [0.22, 0.24, 0.28]
  return [0.7, 0.75, 0.85]
}

export function useLights(name: string, busy: boolean, enabled: boolean, queued?: LightsConfig, mods?: unknown) {
  const [report, setReport] = useState<LightsInspectReport | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [overrides, setOverrides] = useState<LightOverrideEntry[]>(queued?.overrides ?? [])
  const [halogenFade, setHalogenFade] = useState<boolean>(queued?.halogen_fade ?? false)
  const [dirty, setDirty] = useState(!!queued)
  const loadedKeyRef = useRef<string | null>(null)
  const dirtyRef = useRef(dirty)
  dirtyRef.current = dirty

  useEffect(() => {
    if (queued) {
      setOverrides(queued.overrides)
      setHalogenFade(!!queued.halogen_fade)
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
    invoke<LightsInspectReport>("car_lights", { name, mods: mods ?? null })
      .then((res) => {
        if (dead) return
        loadedKeyRef.current = loadKey
        setReport(res)
        if (!queued && !dirtyRef.current) {
          setOverrides(res.overrides ?? [])
          setHalogenFade(!!res.halogen_fade)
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

  const setOverride = (island: InspectedIsland, role: string | undefined, intensity: number | undefined) => {
    setOverrides((prev) => {
      const next = prev.filter((o) => o.id !== island.id)
      const cleanRole = role && role !== "auto" ? role : undefined
      const cleanIntensity = intensity !== undefined && Math.abs(intensity - 1.0) > 0.01 ? Number(intensity.toFixed(2)) : undefined
      if (cleanRole !== undefined || cleanIntensity !== undefined) {
        next.push({ id: island.id, center: island.center, role: cleanRole, intensity: cleanIntensity })
      }
      return next
    })
    setDirty(true)
  }

  const toggleHalogenFade = (next: boolean) => {
    setHalogenFade(next)
    setDirty(true)
  }

  const resetAll = () => {
    setOverrides([])
    setHalogenFade(false)
    setDirty(true)
  }

  const revertSaved = () => {
    setOverrides(report?.overrides ?? [])
    setHalogenFade(!!report?.halogen_fade)
    setDirty(false)
  }

  return {
    report,
    loading,
    error,
    overrides,
    halogenFade,
    dirty: !busy && dirty,
    value: { overrides, ...(halogenFade ? { halogen_fade: true } : {}) } as LightsConfig,
    setOverride,
    toggleHalogenFade,
    resetAll,
    revertSaved,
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
  // Maps pixel (px, py in bottom-up GL coords) into [-1, 1] 1x1 viewport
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
uniform mat4 uMvp;
uniform vec2 uOutlineOffset;
out vec3 vWorldPos;
void main() {
  vWorldPos = aPos;
  gl_Position = uMvp * vec4(aPos, 1.0);
  gl_Position.xy += uOutlineOffset * gl_Position.w;
}
`

const FS_SRC = `#version 300 es
precision highp float;
in vec3 vWorldPos;
uniform vec4 uColor;
uniform vec3 uCamPos;
uniform int uMode; // 0 = body xray, 1 = lamp, 2 = pick id
out vec4 outColor;
void main() {
  if (uMode == 2) {
    outColor = uColor;
    return;
  }
  vec3 dx = dFdx(vWorldPos);
  vec3 dy = dFdy(vWorldPos);
  vec3 n = normalize(cross(dx, dy));
  if (!gl_FrontFacing) n = -n;
  vec3 v = normalize(uCamPos - vWorldPos);
  float ndotv = abs(dot(n, v));
  if (uMode == 0) {
    float fresnel = pow(1.0 - ndotv, 1.6);
    float alpha = mix(0.08, 0.34, fresnel);
    outColor = vec4(uColor.rgb * (0.45 + 0.55 * ndotv), alpha);
  } else {
    float shade = 0.65 + 0.35 * ndotv;
    outColor = vec4(uColor.rgb * shade, 1.0);
  }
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

type GpuMesh = {
  vao: WebGLVertexArrayObject
  vbo: WebGLBuffer
  ibo: WebGLBuffer
  count: number
}

function uploadMesh(gl: WebGL2RenderingContext, positions: number[], indices: number[]): GpuMesh | null {
  if (!positions.length || !indices.length) return null
  const vao = gl.createVertexArray()
  const vbo = gl.createBuffer()
  const ibo = gl.createBuffer()
  if (!vao || !vbo || !ibo) return null
  gl.bindVertexArray(vao)
  gl.bindBuffer(gl.ARRAY_BUFFER, vbo)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(positions), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(0)
  gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0)
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo)
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint32Array(indices), gl.STATIC_DRAW)
  gl.bindVertexArray(null)
  return { vao, vbo, ibo, count: indices.length }
}

type Props = {
  lights: ReturnType<typeof useLights>
  busy: boolean
}

export function CarLights({ lights, busy }: Props) {
  const { t } = useTranslation()
  const canvasRef = useRef<HTMLCanvasElement | null>(null)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [xrayBody, setXrayBody] = useState(true)
  const camRef = useRef({ yaw: Math.PI * 0.35, pitch: 0.25, dist: 5.0, target: [0, 0, 0.2] as [number, number, number] })
  const homeTargetRef = useRef<[number, number, number]>([0, 0, 0.2])
  const drawRef = useRef<(() => void) | null>(null)
  const pickRef = useRef<((clientX: number, clientY: number) => void) | null>(null)
  const dragRef = useRef<{ active: boolean; mode: "orbit" | "pan"; x: number; y: number; moved: number }>({
    active: false,
    mode: "orbit",
    x: 0,
    y: 0,
    moved: 0,
  })

  const overrideMap = useMemo(() => {
    const m = new Map<string, LightOverrideEntry>()
    for (const o of lights.overrides) m.set(o.id, o)
    return m
  }, [lights.overrides])

  const selectedIsland = useMemo(
    () => lights.report?.islands.find((i) => i.id === selectedId) ?? null,
    [lights.report, selectedId]
  )

  // Reset camera framing when report changes.
  useEffect(() => {
    const body = lights.report?.body
    if (!body || !body.positions.length) return
    let minX = Infinity, minY = Infinity, minZ = Infinity
    let maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity
    const p = body.positions
    for (let i = 0; i < p.length; i += 3) {
      if (p[i] < minX) minX = p[i]; if (p[i] > maxX) maxX = p[i]
      if (p[i + 1] < minY) minY = p[i + 1]; if (p[i + 1] > maxY) maxY = p[i + 1]
      if (p[i + 2] < minZ) minZ = p[i + 2]; if (p[i + 2] > maxZ) maxZ = p[i + 2]
    }
    const cx = (minX + maxX) * 0.5, cy = (minY + maxY) * 0.5, cz = (minZ + maxZ) * 0.5
    const radius = Math.hypot(maxX - minX, maxY - minY, maxZ - minZ) * 0.5 || 2.5
    homeTargetRef.current = [cx, cy, cz]
    camRef.current = { yaw: Math.PI * 0.35, pitch: 0.25, dist: radius * 1.45, target: [cx, cy, cz] }
    setSelectedId(null)
  }, [lights.report])

  // WebGL2 lifecycle: upload meshes once per report, redraw on demand.
  useEffect(() => {
    const canvas = canvasRef.current
    const report = lights.report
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

    const bodyGpu = uploadMesh(gl, report.body.positions, report.body.indices)
    const islandGpus = report.islands.map((isl) => ({
      island: isl,
      gpu: uploadMesh(gl, isl.positions, isl.indices),
    }))

    // 1x1 offscreen FBO for GPU color-ID picking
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

      // 1. Draw lamp islands solid first with depth write
      gl.disable(gl.BLEND)
      gl.enable(gl.DEPTH_TEST)
      gl.depthMask(true)
      gl.uniform1i(uMode, 1)
      let selectedGpu: GpuMesh | null = null
      for (const { island, gpu } of islandGpus) {
        if (!gpu) continue
        const ov = overrideMap.get(island.id)
        const role = ov?.role ?? island.detected_role
        const intensity = role === "off" ? 0.35 : Math.min(1.6, 0.75 + (ov?.intensity ?? 1.0) * 0.35)
        const [r, g, b] = roleColor(role)
        const isSel = island.id === selectedId
        if (isSel) {
          selectedGpu = gpu
          gl.enable(gl.STENCIL_TEST)
          gl.stencilFunc(gl.ALWAYS, 1, 0xff)
          gl.stencilOp(gl.KEEP, gl.KEEP, gl.REPLACE)
          gl.uniform4f(uColor, Math.min(1, r * 1.2 + 0.25), Math.min(1, g * 1.2 + 0.25), Math.min(1, b * 1.2 + 0.25), 1.0)
        } else {
          gl.disable(gl.STENCIL_TEST)
          gl.uniform4f(uColor, Math.min(1, r * intensity), Math.min(1, g * intensity), Math.min(1, b * intensity), 1.0)
        }
        gl.bindVertexArray(gpu.vao)
        gl.drawElements(gl.TRIANGLES, gpu.count, gl.UNSIGNED_INT, 0)
      }
      gl.disable(gl.STENCIL_TEST)

      // 2. Draw semi-transparent body silhouette
      if (xrayBody && bodyGpu) {
        gl.enable(gl.BLEND)
        gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA)
        gl.depthMask(false)
        gl.uniform1i(uMode, 0)
        gl.uniform4f(uColor, 0.65, 0.72, 0.82, 1.0)
        gl.bindVertexArray(bodyGpu.vao)
        gl.drawElements(gl.TRIANGLES, bodyGpu.count, gl.UNSIGNED_INT, 0)
        gl.depthMask(true)
        gl.disable(gl.BLEND)
      }

      // 3. Draw crisp stencil outline around the selected lamp island
      if (selectedGpu) {
        gl.enable(gl.STENCIL_TEST)
        gl.stencilFunc(gl.NOTEQUAL, 1, 0xff)
        gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP)
        gl.stencilMask(0x00)
        gl.disable(gl.DEPTH_TEST)
        gl.uniform1i(uMode, 2)
        gl.uniform4f(uColor, 1.0, 0.95, 0.65, 1.0)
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

      const { eye, target } = getCam()
      const proj = mat4Perspective((42 * Math.PI) / 180, cssW / cssH, 0.05, 120.0)
      const view = mat4LookAt(eye, target, [0, 0, 1])
      const pickMat = mat4Mul(mat4PickRegion(cssW, cssH, px, py), mat4Mul(proj, view))

      gl.bindFramebuffer(gl.FRAMEBUFFER, pickFbo)
      gl.viewport(0, 0, 1, 1)
      gl.clearColor(0, 0, 0, 0)
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
      gl.disable(gl.BLEND)
      gl.enable(gl.DEPTH_TEST)
      gl.depthMask(true)
      gl.useProgram(prog)
      gl.uniformMatrix4fv(uMvp, false, pickMat)
      gl.uniform2f(uOutlineOffset, 0, 0)
      gl.uniform1i(uMode, 2)

      islandGpus.forEach(({ gpu }, idx) => {
        if (!gpu) return
        const id = idx + 1
        const r = (id & 0xff) / 255
        const g = ((id >> 8) & 0xff) / 255
        const b = ((id >> 16) & 0xff) / 255
        gl.uniform4f(uColor, r, g, b, 1.0)
        gl.bindVertexArray(gpu.vao)
        gl.drawElements(gl.TRIANGLES, gpu.count, gl.UNSIGNED_INT, 0)
      })
      const pixel = new Uint8Array(4)
      gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel)
      gl.bindFramebuffer(gl.FRAMEBUFFER, null)
      const hit = pixel[0] | (pixel[1] << 8) | (pixel[2] << 16)
      if (hit > 0 && hit <= islandGpus.length) {
        setSelectedId(islandGpus[hit - 1].island.id)
      } else {
        setSelectedId(null)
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
      if (bodyGpu) {
        gl.deleteVertexArray(bodyGpu.vao); gl.deleteBuffer(bodyGpu.vbo); gl.deleteBuffer(bodyGpu.ibo)
      }
      for (const { gpu } of islandGpus) {
        if (gpu) { gl.deleteVertexArray(gpu.vao); gl.deleteBuffer(gpu.vbo); gl.deleteBuffer(gpu.ibo) }
      }
      gl.deleteFramebuffer(pickFbo)
      gl.deleteRenderbuffer(pickColor)
      gl.deleteRenderbuffer(pickDepth)
      gl.deleteProgram(prog)
    }
  }, [lights.report, overrideMap, selectedId, xrayBody])

  const setPreset = (yaw: number, pitch = 0.18) => {
    camRef.current.yaw = yaw
    camRef.current.pitch = pitch
    camRef.current.target = [...homeTargetRef.current]
    drawRef.current?.()
  }

  if (lights.loading) {
    return (
      <div className="tuneLoading">
        <LoaderCircle size={18} className="spin" /> {t("tune.lights.loading")}
      </div>
    )
  }
  if (lights.error) {
    return <div className="tuneError">{lights.error}</div>
  }
  if (!lights.report) {
    return <div className="tuneLoading">{t("tune.lights.unavailable")}</div>
  }

  const activeOv = selectedIsland ? overrideMap.get(selectedIsland.id) : undefined
  const activeRole = activeOv?.role ?? "auto"
  const activeIntensity = activeOv?.intensity ?? 1.0

  return (
    <div className="lightsView">
      <div className="tuneControls">
        <div className="tuneList">
          <div className="tuneField">
            <label className="tuneRow" style={{ cursor: "pointer" }}>
              <span>
                {t("tune.lights.halogenFade")}
                <small style={{ display: "block", fontWeight: 400 }}>{t("tune.lights.halogenFadeHelp")}</small>
              </span>
              <input
                type="checkbox"
                checked={lights.halogenFade}
                disabled={busy}
                onChange={(e) => lights.toggleHalogenFade(e.target.checked)}
                style={{ width: 16, height: 16, flex: "0 0 auto", accentColor: "var(--amber)" }}
              />
            </label>
          </div>
          {selectedIsland ? (
            <>
              <div className="tuneField">
                <div className="tuneRow">
                  <label>
                    {t("tune.lights.selected")}
                    <small>{t("tune.lights.detected")}: {selectedIsland.detected_role} · {selectedIsland.tris} tris</small>
                  </label>
                  <button
                    type="button"
                    title={t("tune.lights.resetPart")}
                    disabled={busy || !activeOv}
                    onClick={() => lights.setOverride(selectedIsland, "auto", 1.0)}
                  >
                    <RotateCcw size={16} />
                  </button>
                </div>
                <select
                  className="lightsSelect"
                  value={activeRole}
                  disabled={busy}
                  onChange={(e) => lights.setOverride(selectedIsland, e.target.value, activeOv?.intensity)}
                >
                  {LIGHT_ROLES.map((r) => (
                    <option key={r} value={r}>{t(`tune.lights.roles.${r}`, { defaultValue: r })}</option>
                  ))}
                </select>
              </div>
              <div className="tuneField">
                <div className="tuneRow">
                  <label>{t("tune.lights.intensityLabel")}</label>
                  <span style={{ fontSize: 14, fontWeight: 600, color: "var(--amber)", fontVariantNumeric: "tabular-nums" }}>
                    {activeIntensity.toFixed(2)}x
                  </span>
                </div>
                <input
                  type="range"
                  min={0.1}
                  max={4.0}
                  step={0.05}
                  value={activeIntensity}
                  disabled={busy || activeRole === "off"}
                  onChange={(e) => lights.setOverride(selectedIsland, activeOv?.role, Number(e.target.value))}
                />
                <div className="tuneScale">
                  <span>0.1x</span>
                  <span>1.0x</span>
                  <span>4.0x</span>
                </div>
              </div>
            </>
          ) : (
            <div className="tuneField">
              <p>{t("tune.lights.pickPrompt")}</p>
            </div>
          )}

          <div className="tuneSummary">
            <div className="tuneRow" style={{ marginBottom: 6 }}>
              <span style={{ fontSize: 13, color: "#c1c1cb" }}>
                {t("tune.lights.overrideCount", { count: lights.overrides.length })}
              </span>
              <button
                type="button"
                disabled={busy || lights.overrides.length === 0}
                onClick={lights.resetAll}
              >
                <RotateCcw size={14} /> {t("tune.lights.resetAll")}
              </button>
            </div>
            <div className="lightsList">
              {lights.report.islands.map((isl, idx) => {
                const ov = overrideMap.get(isl.id)
                const role = ov?.role ?? isl.detected_role
                const [r, g, b] = roleColor(role)
                const cssColor = `rgb(${Math.round(r * 255)}, ${Math.round(g * 255)}, ${Math.round(b * 255)})`
                return (
                  <button
                    key={isl.id}
                    type="button"
                    className="lightsItem"
                    aria-selected={isl.id === selectedId}
                    onClick={() => setSelectedId(isl.id)}
                  >
                    <span className="lightsDot" style={{ color: cssColor, background: cssColor }} />
                    <span>
                      #{idx + 1} · {t(`tune.lights.roles.${role}`, { defaultValue: role })}
                    </span>
                    <span className="lightsItemMeta">
                      {ov?.intensity !== undefined ? `${ov.intensity.toFixed(2)}x · ` : ""}{isl.tris}t
                    </span>
                  </button>
                )
              })}
            </div>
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
              // Screen right = (-sin(yaw), cos(yaw), 0); screen up = (-sp*cos(yaw), -sp*sin(yaw), cp).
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
          <button type="button" onClick={() => setPreset(Math.PI * 0.5)}>{t("tune.lights.viewFront")}</button>
          <button type="button" onClick={() => setPreset(-Math.PI * 0.5)}>{t("tune.lights.viewRear")}</button>
          <button type="button" onClick={() => setPreset(Math.PI)}>{t("tune.lights.viewLeft")}</button>
          <button type="button" onClick={() => setPreset(0)}>{t("tune.lights.viewRight")}</button>
          <button type="button" aria-pressed={xrayBody} onClick={() => setXrayBody((v) => !v)}>
            <Eye size={13} /> {xrayBody ? t("tune.lights.hideBody") : t("tune.lights.showBody")}
          </button>
        </div>
        <div className="lightsHint">
          {t("tune.lights.hint", { count: lights.report.islands.length })}
        </div>
      </div>
    </div>
  )
}
