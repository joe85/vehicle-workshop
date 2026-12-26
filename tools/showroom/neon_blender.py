"""Build the editable wall sign with Blender in background factory mode.
Use --export after -- to export an already opened .blend without rebuilding.
"""
import math
from pathlib import Path
import re
import sys
import xml.etree.ElementTree as ET

import bpy
from mathutils import Vector

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(__file__).resolve().parent / "assets"
OUT.mkdir(exist_ok=True)
scene = bpy.context.scene


def export():
    # Keep the game and Blender in the same Z-up frame, looking down -Y.
    # Emit only geometry and palette names, never camera or lighting helpers.
    graph = bpy.context.evaluated_depsgraph_get()
    base = 1
    with (OUT / "Workshop.obj").open("w", encoding="ascii") as f:
        for obj in scene.objects:
            if obj.type not in {"CURVE", "MESH"} or obj.hide_render:
                continue
            source = obj.evaluated_get(graph)
            data = source.to_mesh()
            data.transform(source.matrix_world)
            data.calc_loop_triangles()
            for v in data.vertices:
                f.write("v %.6f %.6f %.6f\n" % tuple(v.co))
            normals = {}
            for n in data.corner_normals:
                key = tuple(round(c, 5) for c in n.vector)
                if key not in normals:
                    normals[key] = len(normals) + export.normal_base
                    f.write("vn %.5f %.5f %.5f\n" % key)
            export.normal_base += len(normals)
            mat = None
            for t in data.loop_triangles:
                name = data.materials[t.material_index].name
                if name != mat:
                    f.write("usemtl " + name + "\n")
                    mat = name
                corners = []
                for vi, li in zip(t.vertices, t.loops):
                    normal = tuple(round(c, 5) for c in data.corner_normals[li].vector)
                    corners.append(f"{base+vi}//{normals[normal]}")
                f.write("f " + " ".join(corners) + "\n")
            base += len(data.vertices)
            source.to_mesh_clear()


def finish(obj, name, material):
    obj.name = name
    obj.data.materials.append(bpy.data.materials[material])
    return obj


def tube(name, paths, y, radius, mat="led"):
    data = bpy.data.curves.new(name, "CURVE")
    data.dimensions = "3D"
    data.bevel_depth = radius
    data.bevel_resolution = 1
    data.use_fill_caps = True
    for path in paths:
        spline = data.splines.new("POLY")
        spline.points.add(len(path)-1)
        for p,(x,z) in zip(spline.points,path):
            p.co = (x, y, z, 1)
        spline.use_smooth = True
    obj = bpy.data.objects.new(name, data)
    scene.collection.objects.link(obj)
    return finish(obj, name, mat)


def garage():
    # The Workshop nav icon is an open set of straight M/L/H/V strokes.
    svg = ET.parse(ROOT / "workshop/public/garage.svg")
    path = svg.find(".//{*}path").get("d")
    tokens = re.findall(r"[a-zA-Z]|-?\d+(?:\.\d+)?", path)[::-1]
    lines = []
    x = y = 0
    while tokens:
        if tokens[-1].isalpha():
            op = tokens.pop()
        elif op.upper() == "M":
            op = "l" if op == "m" else "L"
        command = op.upper()
        if command not in {"M", "L", "H", "V"}:
            raise ValueError("Unexpected garage logo command " + op)
        if command == "M":
            lines.append([])
        if command != "V":
            x = (x if op.islower() else 0) + float(tokens.pop())
        if command != "H":
            y = (y if op.islower() else 0) + float(tokens.pop())
        lines[-1].append((1.63+(64-x)*.00435, (64-y)*.00435))
    return lines


# Continuous glass runs for a narrow, slightly sloped workshop wordmark.
# The top and bottom of each cap sit at 0 and 10.
LETTERS = {
    "V": "0,0 2.7,9.7 3,10 3.3,9.7 6,0",
    "E": "6,0 0,0 0,10 6,10|0,5 4.8,5",
    "H": "0,0 0,10|6,0 6,10|0,5 6,5",
    "I": "0,0 0,10",
    "C": "6,2 5.8,.9 5,.2 4,0 2,0 .9,.25 .2,1 0,2 0,8 .2,9 .9,9.75 2,10 4,10 5,9.8 5.8,9.1 6,8",
    "L": "0,0 0,10 6,10",
    "W": "0,0 1.5,10 2,10 4,3.3 6,10 6.5,10 8,0",
    "O": "3.5,0 2,0 .9,.25 .2,1 0,2 0,8 .2,9 .9,9.75 2,10 4,10 5.1,9.75 5.8,9 6,8 6,2 5.8,1 5.1,.25 4,0 3.5,0",
    "R": "0,10 0,0 4.3,0 5.4,.35 6,1.4 6,3.8 5.4,4.8 4.3,5.2 0,5.2|3,5.2 6,10",
    "K": "0,0 0,10|6,0 0,6|2.7,3.3 6,10",
    "S": "6,1.7 5.6,.6 4.5,0 1.6,0 .5,.5 0,1.5 0,3.3 .5,4.3 1.5,4.8 4.5,5.2 5.5,5.7 6,6.7 6,8.5 5.5,9.5 4.4,10 1.6,10 .4,9.5 0,8.3",
    "P": "0,10 0,0 4.3,0 5.4,.35 6,1.4 6,4.2 5.4,5.2 4.3,5.6 0,5.6",
}


def build():
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.delete()
    for name, color, emission in [
        ("black", (.007,.009,.012), 0), ("steel", (.065,.078,.09), 0),
        ("dark", (.021,.024,.028), 0), ("white", (.32,.37,.40), 0),
        ("gold", (.6,.36,.012), 0), ("led", (1,.88,.012), 6),
    ]:
        m = bpy.data.materials.new(name)
        m.diffuse_color = (*color,1)
        shader = m.node_tree.nodes.get("Principled BSDF")
        shader.inputs["Base Color"].default_value = (*color,1)
        shader.inputs["Metallic"].default_value = .55 if not emission else .05
        shader.inputs["Roughness"].default_value = .34
        if emission:
            shader.inputs["Emission Color"].default_value = (*color,1)
            shader.inputs["Emission Strength"].default_value = emission

    # Each run floats off the wall on its own ferrules, with open space
    # around and inside the glass. No shared face plate behind the sign.
    def mounts(paths):
        for x,z in {(point[0],point[1]) for path in paths for point in (path[0],path[-1])}:
            for name,depth,radius,y,mat in [
                ("Hex standoff",.034,.017,.012,"steel"),
                ("Porcelain sleeve",.112,.009,.081,"dark"),
                ("Retaining collar",.012,.014,.131,"gold"),
            ]:
                bpy.ops.mesh.primitive_cylinder_add(vertices=8, radius=radius, depth=depth,
                    location=(x,y,z), rotation=(math.pi/2,0,0))
                finish(bpy.context.object, name, mat)

    logo = garage()
    tube("Garage outline", logo, .152, .012)
    mounts(logo)
    divider = [[(1.30,-.166),(1.30,.166)]]
    tube("Divider", divider, .143,.006, "gold")
    mounts(divider)
    cursor = 0
    letters = []
    for c in "VEHICLE WORKSHOP":
        if c == " ":
            cursor += 3.8
            continue
        paths = [[tuple(map(float,p.split(","))) for p in run.split()] for run in LETTERS[c].split("|")]
        letters.append((cursor,c,paths))
        cursor += max(x for path in paths for x,z in path) + 3.1
    unit = 3.055/(cursor-3.1+1.1)
    for offset,c,paths in letters:
        runs = [[(1.2-unit*(offset+x+.11*(10-z)), (.5-z/10)*.243) for x,z in path] for path in paths]
        tube("Letter " + c, runs, .149, .0145)
        mounts(runs)
    bpy.ops.object.camera_add(location=(0,7,0), rotation=(math.pi/2,0,math.pi))
    scene.camera = bpy.context.object
    scene.camera.data.type = "ORTHO"
    scene.camera.data.ortho_scale = 4.45
    scene.render.resolution_x, scene.render.resolution_y = 1800,420
    bpy.ops.object.light_add(type="AREA", location=(0,2,2), rotation=(math.pi/4,0,math.pi))
    bpy.context.object.data.energy = 85
    bpy.context.object.data.size = 4
    scene.world.color = (.015,.015,.015)
    bpy.ops.object.select_all(action="DESELECT")
    for screen in bpy.data.screens:
        for area in screen.areas:
            if area.type == "VIEW_3D":
                area.spaces.active.region_3d.view_perspective = "CAMERA"
                area.spaces.active.shading.color_type = "MATERIAL"
                area.spaces.active.overlay.show_overlays = False
    bpy.context.preferences.filepaths.save_version = 0
    bpy.ops.wm.save_as_mainfile(filepath=str(OUT / "Workshop.blend"))


if "--export" not in sys.argv:
    build()
export.normal_base = 1
export()
