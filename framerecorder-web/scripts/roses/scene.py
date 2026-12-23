"""A climbing rose, modelled petal by petal, that grows.

blender -b --factory-startup -P scripts/roses/scene.py -- <out> <width> <samples> <from> <to> <frames> [step offset]
Frame n of `frames` shows the plant at growth n / (frames - 1). Units: 13 wide, 17 tall, y down from the top.
"""
import bpy, sys, math
import numpy as np
from mathutils import Vector, Matrix

out, width, samples, first, last, frames = sys.argv[sys.argv.index("--") + 1:][:6]
width, samples, first, last, frames = int(width), int(samples), int(first), int(last), int(frames)
W, H = 13.0, 17.0

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def smooth(x, a=0.0, b=1.0):
    x = np.clip((x - a) / (b - a), 0, 1)
    return x * x * (3 - 2 * x)


# ---- Materials: "tint" is painted on the vertices, sheets let light through ----

def sheet(name, through, rough, vein=0.0, back=1.0, coat=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    n, l = m.node_tree.nodes, m.node_tree.links
    n.clear()
    tint = n.new("ShaderNodeVertexColor"); tint.layer_name = "tint"
    noise = n.new("ShaderNodeTexNoise"); noise.inputs["Scale"].default_value = 3.2; noise.inputs["Detail"].default_value = 5
    vary = n.new("ShaderNodeHueSaturation"); l.new(tint.outputs["Color"], vary.inputs["Color"])
    amount = n.new("ShaderNodeMapRange"); amount.inputs["To Min"].default_value = 0.86; amount.inputs["To Max"].default_value = 1.12
    l.new(noise.outputs["Fac"], amount.inputs["Value"]); l.new(amount.outputs["Result"], vary.inputs["Value"])
    # Undersides are paler
    geo = n.new("ShaderNodeNewGeometry")
    under = n.new("ShaderNodeMix"); under.data_type = "RGBA"; under.blend_type = "MULTIPLY"
    under.inputs["B"].default_value = (back, back, back, 1)
    l.new(geo.outputs["Backfacing"], under.inputs["Factor"]); l.new(vary.outputs["Color"], under.inputs["A"])
    each = n.new("ShaderNodeObjectInfo"); shift = n.new("ShaderNodeMapRange")
    shift.inputs["To Min"].default_value = 0.72 if name == "leaf" else 1.0; shift.inputs["To Max"].default_value = 1.3 if name == "leaf" else 1.0
    l.new(each.outputs["Random"], shift.inputs["Value"])
    own = n.new("ShaderNodeHueSaturation"); l.new(under.outputs["Result"], own.inputs["Color"]); l.new(shift.outputs["Result"], own.inputs["Value"])
    colour = own.outputs["Color"]
    p = n.new("ShaderNodeBsdfPrincipled"); p.inputs["Roughness"].default_value = rough
    p.inputs["Specular IOR Level"].default_value = 0.35; p.inputs["Coat Weight"].default_value = coat; p.inputs["Coat Roughness"].default_value = 0.35
    l.new(colour, p.inputs["Base Color"])
    t = n.new("ShaderNodeBsdfTranslucent"); l.new(colour, t.inputs["Color"])
    mix = n.new("ShaderNodeMixShader"); mix.inputs[0].default_value = through
    l.new(p.outputs[0], mix.inputs[1]); l.new(t.outputs[0], mix.inputs[2])
    if vein:
        relief = n.new("ShaderNodeVertexColor"); relief.layer_name = "relief"
        bump = n.new("ShaderNodeBump"); bump.inputs["Strength"].default_value = vein; bump.inputs["Distance"].default_value = 0.03
        l.new(relief.outputs["Color"], bump.inputs["Height"])
        l.new(bump.outputs["Normal"], p.inputs["Normal"]); l.new(bump.outputs["Normal"], t.inputs["Normal"])
    o = n.new("ShaderNodeOutputMaterial"); l.new(mix.outputs[0], o.inputs[0])
    return m


PETAL = sheet("petal", 0.42, 0.62, vein=0.25, back=1.0)
LEAF = sheet("leaf", 0.28, 0.46, vein=0.4, back=1.25, coat=0.12)
STEM = sheet("stem", 0.0, 0.5)


def mesh(name, points, faces, tint, material, relief=None):
    """points (n,3), quads (m,4), tint (n,3)"""
    me = bpy.data.meshes.new(name)
    me.vertices.add(len(points)); me.vertices.foreach_set("co", np.asarray(points, "f").ravel())
    me.loops.add(faces.size); me.loops.foreach_set("vertex_index", faces.astype("i").ravel())
    me.polygons.add(len(faces))
    me.polygons.foreach_set("loop_start", np.arange(0, faces.size, 4, dtype="i"))
    me.polygons.foreach_set("use_smooth", np.ones(len(faces), bool))
    for layer, value in (("tint", tint), ("relief", relief)):
        if value is None: continue
        a = me.color_attributes.new(layer, "FLOAT_COLOR", "POINT")
        value = np.asarray(value)
        if value.ndim == 1: value = np.repeat(value[:, None], 3, 1)
        a.data.foreach_set("color", np.c_[value, np.ones(len(value))].astype("f").ravel())
    me.materials.append(material)
    me.update(calc_edges=True)
    return me


def grid(rows, cols, start=0):
    r, c = np.meshgrid(np.arange(rows - 1), np.arange(cols - 1), indexing="ij")
    a = (r * cols + c).ravel() + start
    return np.stack([a, a + 1, a + cols + 1, a + cols], 1)


def put(me, matrix=Matrix()):
    o = bpy.data.objects.new(me.name, me)
    o.matrix_world = matrix
    scene.collection.objects.link(o)
    return o


# ---- A rose ----

PINKS = np.array([[0.86, 0.36, 0.40], [0.90, 0.46, 0.47], [0.93, 0.56, 0.54], [0.84, 0.31, 0.38], [0.94, 0.62, 0.57]])
CREAM = np.array([0.97, 0.80, 0.66])


def rose(seed, openness, colour):
    """About forty petals wound round an axis (+Z), from a tight heart to the open outside."""
    rng = np.random.default_rng(seed)
    count = 44
    rows, cols = 17, 17
    v = np.linspace(0, 1, rows)[:, None] * np.ones((1, cols))
    u = np.linspace(-1, 1, cols)[None, :] * np.ones((rows, 1))
    P, F, C, R = [], [], [], []
    for i in range(count):
        t = i / (count - 1)
        jit = rng.normal(size=6)
        azimuth = i * 2.39996 + jit[0] * 0.16
        # Outer petals let go first
        let_go = float(smooth(np.array(openness * 1.35 - (1 - t) * 0.35)))
        lean = math.radians(5 + 82 * t ** 0.8 * let_go + jit[1] * 9 * let_go)
        length = (0.50 + 0.50 * t ** 0.7) * (1 + jit[2] * 0.09) * (0.78 + 0.22 * let_go)
        reach = v * (1 - 0.24 * np.abs(u) ** 3 - 0.05 * np.exp(-(u / 0.16) ** 2) * t)
        ds = length / (rows - 1)
        # Out from the base, up into a cup, then over at the lip
        lip = (0.25 + 1.05 * t) * let_go * (1 + jit[3] * 0.25)
        angle = lean * (1.42 - 0.72 * reach) + lip * smooth(reach, 0.66, 1.0) * (1 + 0.35 * np.abs(u))
        radial = 0.02 + 0.07 * t + np.cumsum(np.sin(angle), 0) * ds
        height = np.cumsum(np.cos(angle), 0) * ds - 0.16 * t * let_go
        scale = reach / np.maximum(v, 1e-6); scale[0] = 1
        radial = 0.02 + 0.07 * t + (radial - 0.02 - 0.07 * t) * scale; height = height * scale
        half = (0.20 + 0.34 * t ** 0.6) * (1 + jit[4] * 0.08) * smooth(v, -0.45, 0.62)
        spread = u * half / np.maximum(radial, 0.15 + 0.10 * t)
        spread = np.clip(spread, -2.3, 2.3)
        # One side tucks under its neighbour, and the edge ripples
        radial = radial + u * (0.035 + 0.02 * t)
        edge = smooth(np.maximum(v, np.abs(u) * 0.9), 0.55, 1.0)
        ripple = np.sin(u * (4.2 + jit[5]) + jit[0] * 7) * 0.028 + np.sin(u * 9 + jit[1] * 9) * 0.012
        height = height + edge * ripple * (0.35 + t) * let_go
        radial = radial + edge * np.sin(u * 5.5 + jit[3] * 9) * 0.022 * (0.3 + t) * let_go
        a = azimuth + spread
        P.append(np.stack([radial * np.cos(a), radial * np.sin(a), height], -1).reshape(-1, 3))
        F.append(grid(rows, cols, i * rows * cols))
        # Warm at the foot, deeper in the heart, washed out toward the lip
        deep = colour * np.array([0.97 + 0.03 * t, 0.62 + 0.38 * t, 0.66 + 0.34 * t])
        pale = 0.10 + 0.34 * t + 0.10 * jit[4]
        wash = np.clip(smooth(v, 0.35, 1.0) * pale + 0.12 * t, 0, 0.8)[..., None]
        c = deep * (1 - wash) + np.array([0.98, 0.79, 0.75]) * wash
        foot = (1 - smooth(v, 0.0, 0.42))[..., None] * 0.75
        c = c * (1 - foot) + CREAM * np.array([1, 0.98, 0.72]) * foot
        C.append(np.clip(c * (1 + jit[2] * 0.03), 0, 1).reshape(-1, 3))
        fan = 0.5 + 0.5 * np.sin(u * 34 * (0.55 + 0.45 * v) + np.sin(v * 7 + jit[0]) * 0.8)
        R.append((fan * smooth(v, 0.05, 0.5)).ravel())
    return mesh("rose", np.concatenate(P), np.concatenate(F), np.concatenate(C), PETAL, np.concatenate(R))


def cup(openness, seed):
    """The green hip and five sepals that held the bud."""
    rng = np.random.default_rng(seed + 900)
    P, F, C = [], [], []
    rows, cols, start = 9, 14, 0
    v, a = np.meshgrid(np.linspace(0, 1, rows), np.linspace(0, 2 * np.pi, cols), indexing="ij")
    r = 0.045 + 0.105 * np.sin(np.pi * np.clip(v * 0.72 + 0.05, 0, 1))
    P.append(np.stack([r * np.cos(a), r * np.sin(a), -0.30 + 0.32 * v], -1).reshape(-1, 3)); F.append(grid(rows, cols)); start = rows * cols
    C.append(np.tile([0.10, 0.20, 0.045], (start, 1)))
    rows, cols = 12, 5
    for k in range(5):
        v, u = np.meshgrid(np.linspace(0, 1, rows), np.linspace(-1, 1, cols), indexing="ij")
        turn = math.radians(8 + 135 * openness + rng.normal() * 12)
        angle = turn * (0.35 + 0.9 * v)
        ds = 0.72 / rows
        rad = 0.10 + np.cumsum(np.sin(angle), 0) * ds + (1 - openness) * 0.12 * np.sin(np.pi * np.clip(v * 1.2, 0, 1))
        z = 0.0 + np.cumsum(np.cos(angle), 0) * ds
        a = k * 2 * np.pi / 5 + rng.normal() * 0.08
        w = 0.115 * (1 - v) ** 0.75 * u
        P.append(np.stack([rad * np.cos(a) - w * np.sin(a), rad * np.sin(a) + w * np.cos(a), z + 0.05 * u ** 2 * (1 - v)], -1).reshape(-1, 3))
        F.append(grid(rows, cols, start)); start += rows * cols
        C.append((np.array([0.12, 0.23, 0.05]) * (1 + 0.3 * v.reshape(-1, 1))))
    # Behind an open flower the petals fold back, so the cup sits lower
    return mesh("cup", np.concatenate(P) - np.array([0, 0, 0.42 * openness]), np.concatenate(F), np.concatenate(C), STEM)


# ---- Leaves: five toothed leaflets on a stalk ----

def leaflet(seed):
    rng = np.random.default_rng(seed + 50)
    rows, cols = 73, 13
    v, u = np.meshgrid(np.linspace(0, 1, rows), np.linspace(-1, 1, cols), indexing="ij")
    wide = np.sin(np.pi * v ** 0.82) ** 0.72 * 0.33 * (1 + 0.1 * rng.normal())
    teeth = ((v * 17 + 0.15 * np.abs(u)) % 1.0)
    wide = wide * (1 - 0.13 * teeth * smooth(np.abs(u), 0.6, 1.0) * smooth(v, 0.08, 0.2))
    x = u * wide
    curl, fold, twist = 0.16 + 0.12 * rng.random(), 0.30 + 0.25 * rng.random(), rng.normal() * 0.16
    z = np.abs(x) * fold - curl * v ** 2 + 0.018 * np.sin(v * 19 + np.abs(u) * 2.5) * np.abs(u) + twist * x * v
    # Side veins run forward from the midrib
    side = np.abs(((v - np.abs(x) * 0.95) * 8.5) % 1.0 - 0.5) * 2
    vein = smooth(side, 0.80, 1.0) * smooth(np.abs(u), 1.0, 0.7) * 0.75
    rib = np.exp(-(u / 0.075) ** 2)
    young = rng.random()
    base = np.array([0.022, 0.075, 0.018]) * (1 - young) + np.array([0.120, 0.200, 0.030]) * young
    line = np.clip(rib * 0.55 + vein * 0.16, 0, 1)[..., None]
    c = base * (1 - line) + np.array([0.24, 0.36, 0.11]) * line
    rim = smooth(np.abs(u), 0.86, 1.0)[..., None] * 0.35
    c = c * (1 - rim) + np.array([0.20, 0.13, 0.04]) * rim
    pts = np.stack([x, v, z], -1).reshape(-1, 3)
    return mesh("leaflet", pts, grid(rows, cols), c.reshape(-1, 3), LEAF, -(rib + vein * 0.7).ravel())


LEAFLETS = [leaflet(i) for i in range(17)]


def tube(path, radius, colour, tip=None):
    """A round stem along points (n,3)."""
    path = np.asarray(path, float)
    n, sides = len(path), 10
    tangent = np.gradient(path, axis=0); tangent /= np.linalg.norm(tangent, axis=1)[:, None] + 1e-9
    side = np.cross(tangent, [0.13, 0.21, 0.97]); side /= np.linalg.norm(side, axis=1)[:, None] + 1e-9
    other = np.cross(tangent, side)
    a = np.linspace(0, 2 * np.pi, sides)
    radius = np.broadcast_to(radius, n)
    pts = path[:, None] + radius[:, None, None] * (np.cos(a)[None, :, None] * side[:, None] + np.sin(a)[None, :, None] * other[:, None])
    k = np.linspace(0, 1, n)[:, None, None]
    c = np.asarray(colour) * (1 - k) + np.asarray(tip if tip is not None else colour) * k
    return mesh("stem", pts.reshape(-1, 3), grid(n, sides), np.broadcast_to(c, (n, sides, 3)).reshape(-1, 3), STEM)


def frame_to(direction, up=(0, 0, 1)):
    """A matrix whose Y runs along `direction` and Z leans toward `up`."""
    y = Vector(direction).normalized(); x = y.cross(Vector(up)).normalized(); z = x.cross(y)
    return Matrix((x, y, z)).transposed()


def leaf(at, direction, size, grown, seed):
    if grown <= 0.01: return
    rng = np.random.default_rng(seed + 300)
    unfold = float(smooth(np.array(grown), 0.25, 1.0))
    size = size * float(smooth(np.array(grown), 0, 0.9))
    d = Vector(direction).normalized()
    up = Vector((rng.normal() * 0.35, rng.normal() * 0.35 + 0.25, 1.0))
    base = frame_to(d, up)
    s = np.linspace(0, 1, 12)
    droop = -0.32 * unfold * s ** 2
    local = np.stack([0.05 * np.sin(s * 3) * rng.normal(), s, droop * 0.6], 1) * size * 1.15
    world = np.array([at + base @ Vector(p) for p in local])
    put(tube(world, np.linspace(0.026, 0.012, 12) * min(1, size * 1.3), [0.13, 0.20, 0.05], [0.16, 0.25, 0.06]))
    spots = [(1.0, 0, 1.0), (0.66, 1, 0.86), (0.66, -1, 0.86), (0.34, 1, 0.66), (0.34, -1, 0.66)]
    for k, (where, hand, big) in enumerate(spots):
        spot = Vector(np.array([np.interp(where, s, world[:, j]) for j in range(3)]))
        spread = hand * math.radians(66 + rng.normal() * 7) * (0.25 + 0.75 * unfold)
        turn = Matrix.Rotation(-spread, 3, "Z") @ Matrix.Rotation(math.radians(-10 - 14 * unfold + rng.normal() * 9), 3, "X") @ Matrix.Rotation(rng.normal() * 0.22 + (1 - unfold) * hand * 0.9, 3, "Y")
        big = size * big * (0.80 + rng.random() * 0.14)
        m = Matrix.Translation(spot) @ (base @ turn).to_4x4() @ Matrix.Diagonal((big * (0.35 + 0.65 * unfold), big, big, 1))
        put(LEAFLETS[(seed * 5 + k * 2) % len(LEAFLETS)], m)


# ---- The plant ----

def at(x, y, z=0.0):
    return np.array([x - W / 2, H / 2 - y, z])


def curve(points, n=140):
    """A smooth line through points (Catmull-Rom), evenly spaced."""
    p = np.array([at(*q) for q in points]); p = np.vstack([2 * p[0] - p[1], p, 2 * p[-1] - p[-2]])
    out = []
    for i in range(1, len(p) - 2):
        t = np.linspace(0, 1, 40, endpoint=False)[:, None]
        a, b, c, d = p[i - 1], p[i], p[i + 1], p[i + 2]
        out.append(0.5 * (2 * b + (c - a) * t + (2 * a - 5 * b + 4 * c - d) * t ** 2 + (3 * b - a - 3 * c + d) * t ** 3))
    q = np.vstack(out + [p[-2][None]])
    s = np.r_[0, np.cumsum(np.linalg.norm(np.diff(q, axis=0), axis=1))]
    even = np.linspace(0, s[-1], n)
    return np.stack([np.interp(even, s, q[:, j]) for j in range(3)], 1), s[-1]


# Each cane: its line, when it starts and stops growing, thickness, and the flower at its end
# (size, how far open, colour, tilt)
CANES = [
    # The long one that reaches out over the sky
    dict(line=[(13.9, 8.3, -.4), (11.4, 7.3, 0), (8.6, 6.9, .3), (5.6, 6.3, .5), (3.2, 5.4, .7), (1.75, 4.65, .9)], grow=(0, .62), thick=.085, flower=(1.24, 1.0, 2, (-.42, .30))),
    dict(line=[(9.4, 7.0, .2), (8.4, 5.9, .4), (7.3, 5.0, .7), (6.6, 4.25, 1.0)], grow=(.25, .58), thick=.05, flower=(.92, .86, 1, (.30, .62))),
    dict(line=[(6.4, 6.5, .4), (5.6, 7.3, .6), (4.7, 7.95, .8), (4.05, 8.25, .9)], grow=(.36, .66), thick=.045, flower=(.74, .72, 4, (-.75, -.35))),
    dict(line=[(4.6, 6.0, .55), (4.2, 5.0, .6), (4.1, 3.9, .6), (3.75, 3.05, .6)], grow=(.42, .72), thick=.036, flower=(.50, .22, 3, (-.35, .9))),
    # The high one
    dict(line=[(13.9, 5.2, -.3), (12.2, 4.0, .1), (10.2, 2.9, .3), (8.0, 2.35, .5), (6.4, 1.75, .6)], grow=(.06, .60), thick=.07, flower=(1.06, .92, 4, (-.72, .30))),
    dict(line=[(10.9, 3.25, .2), (10.4, 2.4, .5), (10.15, 1.75, .8)], grow=(.30, .56), thick=.045, flower=(1.12, 1.0, 0, (.12, .45))),
    dict(line=[(8.6, 2.5, .4), (8.45, 1.9, .4), (8.05, 1.2, .4)], grow=(.40, .70), thick=.032, flower=(.44, .18, 3, (-.1, 1.1))),
    dict(line=[(12.4, 4.1, .1), (11.6, 4.7, .5), (10.7, 5.0, .9)], grow=(.28, .6), thick=.045, flower=(1.18, 1.0, 1, (-.32, -.22))),
    dict(line=[(12.6, 4.3, .1), (12.5, 3.2, .5), (12.45, 2.6, .8)], grow=(.24, .58), thick=.045, flower=(.80, .72, 2, (.35, .8))),
    # The middle
    dict(line=[(12.2, 7.6, -.1), (12.0, 7.1, .5), (12.1, 6.7, 1.0)], grow=(.16, .5), thick=.05, flower=(1.34, 1.0, 4, (.16, .02))),
    dict(line=[(13.9, 9.6, -.3), (12.3, 9.6, .2), (10.7, 10.1, .5), (9.4, 10.9, .7)], grow=(.10, .56), thick=.06, flower=(.98, .9, 0, (-.62, -.30))),
    dict(line=[(12.6, 9.6, .1), (12.0, 9.2, .5), (11.45, 8.95, .9)], grow=(.26, .55), thick=.045, flower=(.72, .62, 1, (-.3, .75))),
    dict(line=[(10.9, 10.0, .5), (10.0, 9.4, .6), (9.0, 9.2, .6)], grow=(.4, .72), thick=.03, flower=(.42, .2, 3, (-.9, .4))),
    # Down the side
    dict(line=[(13.9, 11.6, -.3), (12.9, 11.7, .3), (12.05, 12.05, .8)], grow=(.14, .5), thick=.055, flower=(1.20, 1.0, 2, (-.22, .18))),
    dict(line=[(13.9, 12.9, -.3), (12.4, 13.4, .1), (11.0, 13.8, .4), (9.9, 14.4, .6)], grow=(.16, .62), thick=.055, flower=(.90, .84, 1, (-.7, -.25))),
    dict(line=[(11.6, 13.6, .3), (10.9, 13.0, .5), (10.2, 12.7, .5)], grow=(.42, .74), thick=.03, flower=(.42, .22, 3, (-.7, .5))),
    dict(line=[(13.9, 14.8, -.3), (13.1, 14.9, .3), (12.3, 15.1, .8)], grow=(.2, .56), thick=.05, flower=(1.16, .98, 4, (-.2, -.28))),
    dict(line=[(12.6, 13.6, .1), (12.9, 13.4, .5), (13.0, 13.35, .8)], grow=(.3, .6), thick=.04, flower=(.82, .8, 0, (.1, .1))),
]
for c in CANES: c["path"], c["length"] = curve(c["line"])


def plant(T):
    for ci, c in enumerate(CANES):
        t0, t1 = c["grow"]
        g = float(np.clip((T - t0) / (t1 - t0), 0, 1)); g = 1 - (1 - g) ** 1.7
        if g <= 0.004: continue
        path, length, rng = c["path"], c["length"], np.random.default_rng(ci + 11)
        n = max(3, int(round(g * 139)) + 1)
        s = np.linspace(0, g, n)
        here = np.stack([np.interp(s, np.linspace(0, 1, 140), path[:, j]) for j in range(3)], 1)
        # Little kinks where leaves join
        thick = c["thick"] * (0.35 + 0.65 * g) * (1 - 0.55 * s) * np.clip((g - s) * 9 + 0.35, 0, 1)
        put(tube(here, thick, [0.10, 0.15, 0.040], [0.15, 0.24, 0.055]))
        tip = here[-1]; ahead = here[-1] - here[-3]; ahead /= np.linalg.norm(ahead) + 1e-9
        # Leaves, left and right by turns
        count = max(2, int(length / 0.46))
        for k in range(count):
            where = (k + 0.55 + rng.random() * 0.3) / count
            draw = rng.normal(size=3); size = (0.82 + 0.46 * rng.random()) * (1 - 0.25 * where)
            if where > 0.93: continue
            born = t0 + (t1 - t0) * (1 - (1 - where) ** (1 / 1.7))
            grown = float(np.clip((T - born) / 0.24, 0, 1))
            i = where * 139; p = path[int(i)]; along = path[min(139, int(i) + 2)] - path[max(0, int(i) - 2)]; along /= np.linalg.norm(along)
            hand = 1 if (k + ci) % 2 else -1
            out_ = np.array([-along[1], along[0], 0]) * hand
            d = out_ * (0.95 + 0.2 * draw[0]) + along * 0.55 + np.array([0, -0.12, 0.35 + 0.25 * draw[1]])
            d = d / np.linalg.norm(d)
            if p[1] + d[1] * size * 2.3 > H / 2 - 0.3: d = d * np.array([1, -0.6, 1])  # keep inside the top edge
            leaf(Vector(p), d, size, grown, ci * 31 + k)
        for k in range(int(length / 0.8)):  # thorns
            where = (k + rng.random()) / (length / 0.8); hand = rng.choice([-1, 1])
            if where > g - 0.06: continue
            p = path[int(where * 139)]; along = path[min(139, int(where * 139) + 2)] - p
            along = along / (np.linalg.norm(along) + 1e-9); out_ = np.array([-along[1], along[0], 0.2]) * hand
            put(tube([p, p + out_ * 0.09 - along * 0.01, p + out_ * 0.17 - along * 0.06], [0.034, 0.016, 0.001], [0.26, 0.12, 0.06]))
        # The flower: a bud that rides the tip, swells, then opens
        size, full, colour, (tx, ty) = c["flower"]
        swell = float(smooth(np.array(T), t0 + (t1 - t0) * 0.35, min(0.97, t1 + 0.20)))
        opened = float(smooth(np.array(T), t0 + (t1 - t0) * 0.72, min(1.0, t1 + 0.36))) * full
        if swell > 0.01:
            face = Vector((tx, ty, 1.0)).normalized()
            grows = Vector(ahead)
            face = (grows * (1 - min(1, opened * 1.6)) * 0.9 + face * (0.25 + opened)).normalized()
            turn = face.to_track_quat("Z", "Y").to_matrix().to_4x4()
            big = size * (0.16 + 0.84 * swell) * (0.72 + 0.28 * opened / max(full, 0.01))
            # An open flower stands clear of the leaves, so none of them cut through it
            front = Vector((0, 0, 1.0 * size * opened))
            m = Matrix.Translation(Vector(tip) + face * 0.26 * big + front) @ turn @ Matrix.Rotation(ci * 1.7, 4, "Z") @ Matrix.Scale(big, 4)
            put(rose(ci * 13 + 5, opened, PINKS[colour]), m)
            put(cup(min(1, opened * 1.4), ci), m)


# ---- Light and camera ----

def light(kind, energy, size, position, colour):
    d = bpy.data.lights.new(kind, kind); d.energy = energy; d.color = colour
    if kind == "SUN": d.angle = size
    else: d.size = size
    o = bpy.data.objects.new(kind, d); o.location = position
    o.rotation_euler = (-Vector(position)).to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(o); return o


keep = [
    light("SUN", 4.3, math.radians(2), (-7, 9, 10), (1.0, 0.95, 0.87)),
    light("SUN", 0.7, math.radians(40), (8, -3, 6), (1.0, 0.88, 0.80)),
]
world = bpy.data.worlds.new("sky"); scene.world = world; world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.80, 0.88, 1.0, 1); world.node_tree.nodes["Background"].inputs[1].default_value = 0.48
cam = bpy.data.cameras.new("cam"); cam.type = "ORTHO"; cam.ortho_scale = H
eye = bpy.data.objects.new("cam", cam); eye.location = (0, 0, 30); scene.collection.objects.link(eye); scene.camera = eye
keep.append(eye)

r = scene.render
r.engine = "CYCLES"; r.film_transparent = True; r.resolution_x = width; r.resolution_y = round(width * H / W / 2) * 2; r.resolution_percentage = 100
r.image_settings.file_format = "PNG"; r.image_settings.color_mode = "RGBA"
r.use_persistent_data = False
cy = scene.cycles; cy.samples = samples; cy.use_denoising = True; cy.max_bounces = 6; cy.transmission_bounces = 4; cy.device = "GPU"; cy.seed = 3
prefs = bpy.context.preferences.addons["cycles"].preferences; prefs.compute_device_type = "METAL"; prefs.get_devices()
for d in prefs.devices: d.use = d.type == "METAL"
scene.view_settings.view_transform = "Standard"; scene.view_settings.look = "None"

for f in range(first, last + 1):
    for o in [o for o in scene.collection.objects if o not in keep]:
        me = o.data; bpy.data.objects.remove(o)
        if me and me.users == 0 and me not in LEAFLETS: bpy.data.meshes.remove(me)
    plant(f / (frames - 1))
    r.filepath = f"{out}/{f:04d}.png"
    bpy.ops.render.render(write_still=True)
