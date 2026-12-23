"""The desk along the foot of the page, rendered with a transparent ground.

blender -b --factory-startup -P scripts/desk/scene.py -- <prints dir> <out.png> <width> <samples>
With a folder ending in "/" for <out>, it renders the heading's little pictures instead.
One unit is 100px of a 1920px wide page. The light comes from the top left.
"""
import bpy, sys, math, random
from math import radians as rad, sin, cos, pi
from mathutils import Vector

PRINTS, OUT, WIDTH, SAMPLES = sys.argv[sys.argv.index("--") + 1:]
WIDTH, SAMPLES = int(WIDTH), int(SAMPLES)
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
random.seed(4)


def mat(name, color=(1, 1, 1), rough=0.5, metal=0.0, image=None, alpha=False, coat=0.0, transmit=0.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    b = next(n for n in nodes if n.type == "BSDF_PRINCIPLED")
    b.inputs["Base Color"].default_value = (*[(c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4) for c in color], 1)
    b.inputs["Roughness"].default_value = rough
    b.inputs["Metallic"].default_value = metal
    b.inputs["Coat Weight"].default_value = coat
    b.inputs["Coat Roughness"].default_value = 0.08
    b.inputs["Transmission Weight"].default_value = transmit
    if image:
        t = nodes.new("ShaderNodeTexImage")
        t.image = bpy.data.images.load(f"{PRINTS}/{image}.png")
        t.extension = "EXTEND"
        links.new(t.outputs["Color"], b.inputs["Base Color"])
        if alpha:
            links.new(t.outputs["Alpha"], b.inputs["Alpha"])
    return m


def surface(m, bump=0.0, scale=60, rough=None):
    """Fine grain: a little bump, and roughness that wanders between two values."""
    nodes, links = m.node_tree.nodes, m.node_tree.links
    b = nodes["Principled BSDF"]
    where, noise = nodes.new("ShaderNodeTexCoord"), nodes.new("ShaderNodeTexNoise")
    links.new(where.outputs["Object"], noise.inputs["Vector"])
    noise.inputs["Scale"].default_value, noise.inputs["Detail"].default_value = scale, 6
    if bump:
        n = nodes.new("ShaderNodeBump")
        n.inputs["Strength"].default_value, n.inputs["Distance"].default_value = bump, 0.01
        links.new(noise.outputs[0], n.inputs["Height"]); links.new(n.outputs[0], b.inputs["Normal"])
    if rough:
        r = nodes.new("ShaderNodeMapRange")
        r.inputs["From Min"].default_value, r.inputs["From Max"].default_value = 0.35, 0.65
        r.inputs["To Min"].default_value, r.inputs["To Max"].default_value = rough
        links.new(noise.outputs[0], r.inputs["Value"]); links.new(r.outputs[0], b.inputs["Roughness"])
    return m


def worn(m, under=(0.62, 0.44, 0.27), width=0.022, amount=0.62):
    """Paint rubbed off along the edges, showing the wood."""
    nodes, links = m.node_tree.nodes, m.node_tree.links
    b = nodes["Principled BSDF"]
    bev, geo, dot = nodes.new("ShaderNodeBevel"), nodes.new("ShaderNodeNewGeometry"), nodes.new("ShaderNodeVectorMath")
    bev.samples, bev.inputs["Radius"].default_value, dot.operation = 8, width, "DOT_PRODUCT"
    links.new(bev.outputs[0], dot.inputs[0]); links.new(geo.outputs["True Normal"], dot.inputs[1])
    where, noise, ramp, mix = nodes.new("ShaderNodeTexCoord"), nodes.new("ShaderNodeTexNoise"), nodes.new("ShaderNodeMath"), nodes.new("ShaderNodeMix")
    links.new(where.outputs["Object"], noise.inputs["Vector"])
    noise.inputs["Scale"].default_value, noise.inputs["Detail"].default_value = 9, 8
    edge = nodes.new("ShaderNodeMath"); edge.operation = "SUBTRACT"; edge.inputs[0].default_value = 1.0
    links.new(dot.outputs["Value"], edge.inputs[1])
    ramp.operation = "MULTIPLY"; links.new(edge.outputs[0], ramp.inputs[0]); links.new(noise.outputs[0], ramp.inputs[1])
    cut = nodes.new("ShaderNodeMapRange")
    cut.inputs["From Min"].default_value, cut.inputs["From Max"].default_value = 0.16 * (1 - amount) + 0.03, 0.16
    links.new(ramp.outputs[0], cut.inputs["Value"])
    mix.data_type = "RGBA"
    old = b.inputs["Base Color"]
    if old.is_linked: links.new(old.links[0].from_socket, mix.inputs[6])
    else: mix.inputs[6].default_value = old.default_value
    mix.inputs[7].default_value = (*[c ** 2.2 for c in under], 1)
    links.new(cut.outputs[0], mix.inputs[0]); links.new(mix.outputs[2], old)
    return m


STEEL = mat("steel", (0.80, 0.82, 0.86), 0.2, 1)
BLACK = mat("black", (0.075, 0.078, 0.088), 0.42, coat=0.2)
RUBBER = mat("rubber", (0.10, 0.10, 0.11), 0.62)
RED = mat("red", (0.80, 0.17, 0.12), 0.32, coat=0.5)


def group(name, x, y, turn=0, z=0, tilt=(0, 0)):
    e = bpy.data.objects.new(name, None)
    scene.collection.objects.link(e)
    e.location, e.rotation_euler = (x, y, z), (rad(tilt[0]), rad(tilt[1]), rad(turn))
    return e


def add(parent, name, verts, faces, material, uvs=None, bevel=0, smooth=True, segments=3):
    me = bpy.data.meshes.new(name)
    me.from_pydata(verts, [], faces)
    me.update()
    if uvs:
        layer = me.uv_layers.new()
        for loop in me.loops:
            layer.data[loop.index].uv = uvs[loop.vertex_index]
    o = bpy.data.objects.new(name, me)
    scene.collection.objects.link(o)
    o.parent = parent
    me.materials.append(material)
    if bevel:
        mod = o.modifiers.new("bevel", "BEVEL")
        mod.width, mod.segments, mod.limit_method = bevel, segments, "ANGLE"
        mod.harden_normals = True
    if smooth:
        for p in me.polygons:
            p.use_smooth = True
        if not bevel:
            mod = o.modifiers.new("edges", "EDGE_SPLIT")
            mod.split_angle = rad(35)
    return o


def prism(parent, name, outline, z0, z1, material, **kw):
    n = len(outline)
    verts = [(x, y, z0) for x, y in outline] + [(x, y, z1) for x, y in outline]
    faces = [tuple(reversed(range(n))), tuple(range(n, 2 * n))] + [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)]
    return add(parent, name, verts, faces, material, **kw)


def rounded(w, h, r, steps=8):
    pts = []
    for cx, cy, a in ((w / 2 - r, h / 2 - r, 0), (-w / 2 + r, h / 2 - r, 90), (-w / 2 + r, -h / 2 + r, 180), (w / 2 - r, -h / 2 + r, 270)):
        pts += [(cx + r * cos(rad(a + 90 * i / steps)), cy + r * sin(rad(a + 90 * i / steps))) for i in range(steps + 1)]
    return pts


def sheet(parent, name, w, h, material, lift=lambda u, v: 0, z=0.012, thick=0.008, n=28):
    """Paper: a grid that can lift off the desk. u, v run 0..1 from the bottom left."""
    verts, uvs, faces = [], [], []
    for j in range(n + 1):
        for i in range(n + 1):
            u, v = i / n, j / n
            verts.append(((u - 0.5) * w, (v - 0.5) * h, z + lift(u, v)))
            uvs.append((u, v))
    for j in range(n):
        for i in range(n):
            a = j * (n + 1) + i
            faces.append((a, a + 1, a + n + 2, a + n + 1))
    o = add(parent, name, verts, faces, material, uvs)
    o.modifiers.clear()
    mod = o.modifiers.new("thick", "SOLIDIFY")
    mod.thickness = thick
    return o


def lathe(parent, name, profile, material, axis="z", n=96, uv=False):
    verts, faces, uvs = [], [], []
    for k, (r, z) in enumerate(profile):
        for i in range(n + 1):
            a = 2 * pi * i / n
            p = (r * cos(a), r * sin(a), z)
            verts.append(p if axis == "z" else (p[2], p[0], p[1]))
            uvs.append((i / n, k / max(1, len(profile) - 1)))
    for k in range(len(profile) - 1):
        for i in range(n):
            a = k * (n + 1) + i
            faces.append((a, a + 1, a + n + 2, a + n + 1))
    return add(parent, name, verts, faces, material, uvs if uv else None)


def wire(parent, name, points, radius, material, closed=False):
    cu = bpy.data.curves.new(name, "CURVE")
    cu.dimensions, cu.bevel_depth, cu.bevel_resolution, cu.resolution_u = "3D", radius, 6, 16
    s = cu.splines.new("NURBS")
    s.points.add(len(points) - 1)
    for p, q in zip(s.points, points):
        p.co = (*q, 1)
    s.use_endpoint_u, s.use_cyclic_u, s.order_u = True, closed, 3
    o = bpy.data.objects.new(name, cu)
    scene.collection.objects.link(o)
    o.parent = parent
    cu.materials.append(material)
    return o


# ---- papers -------------------------------------------------------------

def paper(name, image, w, h, x, y, turn, rolls=(), folds=(), wave=0.012, crumple=0.0, z=0.012, gloss=False, n=110):
    """One thin sheet. No thickness at all: a crisp edge and its shadow say "paper".

    rolls: (direction in degrees, distance from the middle where it starts, radius) lifts that side off the desk.
    folds: (direction, distance, height, width) leaves the ridge of an old fold.
    """
    g = group(name, x, y, turn, z)
    rnd = random.Random(name)
    ph = [rnd.uniform(0, 6.28) for _ in range(6)]
    cells = [[rnd.random() for _ in range(40)] for _ in range(40)]

    def crease(px, py):
        u, v = (px + 5) * 2.9 + py * 0.7, (py + 5) * 2.7 - px * 0.6
        i, j = int(u) % 39, int(v) % 39
        a, b = u % 1, v % 1
        q = cells[i][j], cells[i + 1][j], cells[i][j + 1], cells[i + 1][j + 1]
        return q[0] + (q[1] - q[0]) * a + (q[3] - q[1]) * b if a > b else q[0] + (q[2] - q[0]) * b + (q[3] - q[2]) * a

    verts, uvs, faces = [], [], []
    for j in range(n + 1):
        for i in range(n + 1):
            u, v = i / n, j / n
            px, py = (u - 0.5) * w, (v - 0.5) * h
            zz = wave * (1.5 + sin(px * 1.3 + ph[0]) + 0.6 * sin(py * 1.7 + ph[1] + px * 0.5))
            zz += crumple * crease(px, py)
            for d, at, high, wide in folds:
                k = px * cos(rad(d)) + py * sin(rad(d)) - at
                zz += high * math.exp(-abs(k) / wide)
            for d, at, radius in rolls:
                c, s_ = cos(rad(d)), sin(rad(d))
                k = px * c + py * s_ - at
                if k > 0:
                    a = min(k / radius, 2.4)
                    move = radius * sin(a) - k
                    px, py, zz = px + c * move, py + s_ * move, zz * cos(a) + radius * (1 - cos(a))
            verts.append((px, py, zz)); uvs.append((u, v))
    for j in range(n):
        for i in range(n):
            a = j * (n + 1) + i
            faces.append((a, a + 1, a + n + 2, a + n + 1))
    m = mat(name, rough=0.28 if gloss else 0.9, image=image, coat=0.25 if gloss else 0)
    m.node_tree.nodes["Principled BSDF"].inputs["Specular IOR Level"].default_value = 0.5 if gloss else 0.2
    if not gloss:
        surface(m, 0.10, 45)
    o = add(g, name, verts, faces, m, uvs)
    o.modifiers.clear()
    return g


# ---- things -------------------------------------------------------------

def paperclip(x, y, turn, s=1.0, z=0.03):
    g = group("clip", x, y, turn, z)
    g.scale = (s, s, s)
    def arc(cx, cy, r, a0, a1, n=7):
        return [(cx + r * cos(rad(a0 + (a1 - a0) * i / n)), cy + r * sin(rad(a0 + (a1 - a0) * i / n)), 0) for i in range(n + 1)]
    pts = [(0.10, 0.22, 0)] + arc(0.01, -0.30, 0.09, 0, -180) + arc(0.03, 0.34, 0.11, 180, 0) + arc(0.0, -0.40, 0.14, 0, -180) + [(-0.14, 0.18, 0)]
    wire(g, "wire", [(a, b, 0.02 * sin(b * 4)) for a, b, _ in pts], 0.019, STEEL)


def binder_clip(x, y, turn, s=1.0, material=RED):
    g = group("binder", x, y, turn, 0)
    g.scale = (s, s, s)
    w = 1.15
    # A folded spring sheet: thick spine at the back, closing to the lips
    prof = [(-0.42, 0.02), (-0.42, 0.44), (0.34, 0.30), (0.34, 0.16)]
    verts = [(-w / 2, a, b) for a, b in prof] + [(w / 2, a, b) for a, b in prof]
    add(g, "body", verts, [(0, 1, 5, 4), (1, 2, 6, 5), (3, 0, 4, 7), (0, 3, 2, 1), (4, 5, 6, 7), (2, 3, 7, 6)], material, bevel=0.035)
    gold = mat("lip", (0.93, 0.72, 0.42), 0.35, 0.6)
    for z in (0.17, 0.30):
        lathe(g, "lip", [(0, -w / 2), (0.05, -w / 2), (0.05, w / 2), (0, w / 2)], gold, "x", 24).location = (0, 0.35, z)
    def handle(lift):
        pts = [(-0.30, 0, 0), (-0.30, 0.10, 0), (-0.17, 0.34, 0), (-0.14, 0.5, 0), (-0.30, 0.72, 0), (-0.22, 0.98, 0), (0, 1.04, 0), (0.22, 0.98, 0), (0.30, 0.72, 0), (0.14, 0.5, 0), (0.17, 0.34, 0), (0.30, 0.10, 0), (0.30, 0, 0)]
        c, s_ = cos(rad(lift)), sin(rad(lift))
        return [(a, 0.32 + b * c, (0.31 if lift > 10 else 0.02) + b * s_) for a, b, _ in pts]
    wire(g, "handle", handle(38), 0.026, STEEL)
    wire(g, "handle2", handle(0), 0.026, STEEL)


def clapper(x, y, turn, s=1.0, open_=15):
    g = group("clapper", x, y, turn, 0)
    g.scale = (s, s, s)
    paint = worn(surface(mat("paint black", (0.10, 0.10, 0.105), 0.6), 0.12, 26, (0.5, 0.8)))
    stripes = worn(surface(mat("stripes", image="stick"), 0.12, 26, (0.45, 0.75)))
    slate = surface(mat("slate", image="slate"), 0.05, 40, (0.55, 0.85))
    prism(g, "board", rounded(2.5, 1.66, 0.035), 0, 0.09, paint, bevel=0.008)
    face = group("face", 0, 0); face.parent = g
    sheet(face, "slate", 2.40, 1.56, slate, z=0.0915, thick=0.001, n=1)
    L, H = 2.5, 0.29
    def stick(at, turn2, z, up):
        arm = group("arm", *at, turn2); arm.parent = g
        out = [(px + L / 2 - 0.12, py) for px, py in rounded(L, H, 0.02, 3)]
        uv = [((px + 0.12) / L, 0.5 + py / H * (1 if up else -1)) for px, py in out] * 2
        prism(arm, "stick", out, z, z + 0.15, stripes, uvs=uv, bevel=0.007)
    stick((-1.13, 1.02), 0, 0.0, False)
    stick((-1.13, 1.33), open_, 0.0, True)
    # Hinge: a bent steel plate, two bolts, and a third the arm turns on
    steel = surface(mat("hinge", (0.66, 0.67, 0.69), 0.34, 1), 0.02, 18, (0.26, 0.46))
    prism(g, "plate", [(-1.24, 0.80), (-0.82, 0.80), (-0.82, 0.92), (-0.97, 1.36), (-1.05, 1.43), (-1.20, 1.43), (-1.24, 1.38)], 0.152, 0.172, steel, bevel=0.006)
    for bx, by in ((-1.13, 1.29), (-1.13, 0.96), (-0.93, 0.90)):
        b = group("bolt", bx, by, 35, 0.172); b.parent = g
        lathe(b, "head", [(0.062, 0), (0.060, 0.016), (0.045, 0.028), (0, 0.032)], steel, n=32)
        prism(b, "slot", rounded(0.085, 0.014, 0.004, 2), 0.029, 0.034, BLACK)


def canister(x, y, turn, s=1.0, film=True):
    """A 35mm cassette, true to size: 25mm across, 35mm film, 1 unit = 32mm."""
    g = group("canister", x, y, turn, 0.40 * s)
    g.scale = (s, s, s)
    label = surface(mat("label", rough=0.35, image="can", coat=0.15), 0.03, 30, (0.28, 0.46))
    tin = surface(mat("tin", (0.72, 0.73, 0.75), 0.3, 1), 0.012, 14, (0.2, 0.34))
    n, L, r = 120, 1.16, 0.36
    verts, uvs = [], []
    for i in range(n + 1):
        a = 2 * pi * i / n + 0.4  # the label reads from the far side, over the top, toward us
        for k in (0, 1):
            verts.append(((k - 0.5) * L, r * cos(a), r * sin(a)))
            uvs.append((k, 1 - i / n))
    faces = [(2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1) for i in range(n)]
    add(g, "label", verts, faces, label, uvs).modifiers.clear()
    for side in (-1, 1):
        cap = lathe(g, "cap", [(0.13, 0.035), (0.15, 0.022), (0.30, 0.022), (0.325, 0.05), (0.365, 0.055), (0.385, 0.04), (0.388, 0.0), (0.380, -0.03), (0.36, -0.035)], tin, "x")
        cap.location = (side * L / 2, 0, 0)
        if side < 0: cap.rotation_euler = (0, 0, pi)
    lathe(g, "spool", [(0, 0.05), (0.06, 0.05), (0.07, 0.20), (0.115, 0.20), (0.125, 0.19), (0.125, -0.02)], BLACK, "x", 40).location = (L / 2, 0, 0)
    lathe(g, "spool2", [(0, 0.03), (0.05, 0.03), (0.06, 0.06), (0.115, 0.06), (0.125, 0.05), (0.125, -0.02)], BLACK, "x", 40).location = (-L / 2, 0, 0)
    # The lip the film leaves through: two tin edges with velvet between
    felt = mat("felt", (0.03, 0.03, 0.035), 0.95)
    for zz, m, deep in ((-0.300, tin, 0.0), (-0.328, felt, 0.012), (-0.366, felt, 0.012), (-0.385, tin, 0.0)):
        prism(g, "lip", [(-L / 2, -0.08), (L / 2, -0.08), (L / 2, -0.44 + deep), (-L / 2, -0.44 + deep)], zz - 0.008, zz + 0.008 + (0.012 if m is felt else 0), m, bevel=0.003)
    if not film:
        return
    # Developed film: amber, clear enough to see through, holes really cut out
    m = mat("film", rough=0.16, image="film", coat=0.4)
    nodes, links = m.node_tree.nodes, m.node_tree.links
    b, t = nodes["Principled BSDF"], nodes["Image Texture"]
    mul = nodes.new("ShaderNodeMath"); mul.operation, mul.inputs[1].default_value = "MULTIPLY", 0.97
    links.new(t.outputs["Alpha"], mul.inputs[0]); links.new(mul.outputs[0], b.inputs["Alpha"])
    N, K, length, wide = 120, 10, 2.86, 1.0
    verts, uvs, faces = [], [], []
    yy, zz, a = -0.36, -0.345, 0.0
    for i in range(N + 1):
        t_ = i / N
        a = 0.20 * sin(t_ * 5.2) + 0.34 * max(0, t_ - 0.62) * 2.2
        for k in range(K + 1):
            c = k / K - 0.5
            cup = 0.05 * (4 * c * c) * min(1, t_ * 4)
            verts.append((c * wide, yy, zz + cup)); uvs.append((t_, k / K))
        yy -= length / N * cos(a); zz += length / N * sin(a)
    for i in range(N):
        for k in range(K):
            q = i * (K + 1) + k
            faces.append((q, q + 1, q + K + 2, q + K + 1))
    add(g, "film", verts, faces, m, uvs).modifiers.clear()


def lens(x, y, turn, s=1.0):
    g = group("lens", x, y, turn, 0)
    g.scale = (s, s, s)
    def knurl(z0, z1, r, teeth, material):
        pts = []
        for i in range(teeth):
            for f, dr in ((0.0, 0), (0.12, 0.035), (0.55, 0.035), (0.67, 0)):
                a = 2 * pi * (i + f) / teeth
                pts.append(((r + dr) * cos(a), (r + dr) * sin(a)))
        prism(g, "knurl", pts, z0, z1, material, smooth=False)
    lathe(g, "barrel", [(0.80, 0), (0.84, 0.03), (0.84, 0.16), (0.86, 0.18), (0.86, 0.70), (0.90, 0.74), (0.90, 1.0), (0.885, 1.03), (0.80, 1.03), (0.78, 0.98)], BLACK)
    knurl(0.24, 0.44, 0.87, 44, RUBBER)
    knurl(0.50, 0.68, 0.87, 60, RUBBER)
    lathe(g, "accent", [(0.905, 0.80), (0.907, 0.80), (0.907, 0.835), (0.905, 0.835)], RED)
    m = mat("ring", rough=0.45, image="ring")
    n, verts, uvs = 96, [], []
    for r, z in ((0.785, 0.985), (0.56, 0.93)):
        for i in range(n):
            a = 2 * pi * i / n
            verts.append((r * cos(a), r * sin(a), z)); uvs.append((0.5 + 0.485 * r / 0.785 * cos(a), 0.5 + 0.485 * r / 0.785 * sin(a)))
    add(g, "ring", verts, [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)], m, uvs)
    lathe(g, "well", [(0.56, 0.93), (0.52, 0.80), (0.40, 0.55), (0.24, 0.45), (0, 0.45)], mat("well", (0.02, 0.02, 0.03), 0.5))
    coat = mat("glass", (0.05, 0.04, 0.16), 0.03, 0.0, coat=1.0)
    b = coat.node_tree.nodes["Principled BSDF"]
    b.inputs["Thin Film Thickness"].default_value = 420
    b.inputs["Thin Film IOR"].default_value = 1.6
    lathe(g, "glass", [(0.555 * sin(rad(a)) / sin(rad(48)), 0.90 + 0.62 * (cos(rad(a)) - cos(rad(48)))) for a in range(48, -1, -4)], coat)


def key(x, y, turn, legend, color, s=1.0, z=0.0, tilt=(0, 0)):
    g = group("key", x, y, turn, z, tilt)
    g.scale = (s, s, s)
    m = mat("cap" + legend, color, 0.45, coat=0.1)
    levels = [(1.0, 0, 0.10), (0.98, 0.10, 0.11), (0.80, 0.50, 0.14), (0.76, 0.545, 0.15), (0.68, 0.56, 0.15)]
    verts = []
    for w, zz, r in levels:
        verts += [(px, py + 0.035 * zz, zz) for px, py in rounded(w, w, r)]
    n = len(verts) // len(levels)
    faces = [(k * n + i, k * n + (i + 1) % n, (k + 1) * n + (i + 1) % n, (k + 1) * n + i) for k in range(len(levels) - 1) for i in range(n)]
    faces.append(tuple(range((len(levels) - 1) * n, len(levels) * n)))
    o = add(g, "cap", verts, faces, m)
    o.modifiers["edges"].split_angle = rad(60)
    top = group("legend", 0, 0.02); top.parent = g
    sheet(top, "legend", 0.62, 0.62, mat("leg" + legend, rough=0.5, image=legend, alpha=True), z=0.564, thick=0.0005, n=1)


def sd_card(x, y, turn, s=1.0):
    g = group("sd", x, y, turn, 0)
    g.scale = (s, s, s)
    w, h = 0.96, 1.28
    prism(g, "body", [(-w / 2, -h / 2), (w / 2, -h / 2), (w / 2, h / 2 - 0.2), (w / 2 - 0.2, h / 2), (-w / 2, h / 2)], 0, 0.085, BLACK, bevel=0.02)
    face = group("f", 0, -0.08); face.parent = g
    sheet(face, "label", 0.84, 0.905, mat("sd", rough=0.35, image="sd", coat=0.3), z=0.088, thick=0.002, n=1)
    prism(g, "lock", [(px - w / 2 + 0.015, py + 0.32) for px, py in rounded(0.05, 0.16, 0.01)], 0.02, 0.07, mat("lock", (0.93, 0.93, 0.9), 0.5))


def pencil(x, y, turn, s=1.0, length=3.0):
    g = group("pencil", x, y, turn, 0.105 * s + 0.05)
    g.scale = (s, s, s)
    r, L = 0.115, length
    hexa = lambda rr, xx: [(xx, rr * cos(rad(60 * i)), rr * sin(rad(60 * i))) for i in range(6)]
    def tube(a, b, m, bevel=0.012):
        add(g, "t", a + b, [tuple(range(6)), tuple(range(11, 5, -1))] + [(i, 6 + i, 6 + (i + 1) % 6, (i + 1) % 6) for i in range(6)], m, bevel=bevel)
    tube(hexa(r, 0), hexa(r, L), mat("paint", (0.96, 0.72, 0.16), 0.3, coat=0.6))
    lathe(g, "wood", [(0.112, 0), (0.035, -0.34)], mat("wood", (0.90, 0.74, 0.54), 0.7), "x", 32)
    lathe(g, "lead", [(0.036, -0.34), (0.006, -0.46), (0, -0.46)], mat("lead", (0.16, 0.16, 0.18), 0.35), "x", 24)
    lathe(g, "ferrule", [(0.112, 0), (0.12, 0.02), (0.112, 0.05), (0.12, 0.08), (0.112, 0.11), (0.112, 0.2), (0.12, 0.23), (0.112, 0.26)], STEEL, "x", 40).location = (L, 0, 0)
    lathe(g, "rubber", [(0.106, 0.24), (0.106, 0.44), (0.09, 0.48), (0, 0.49)], mat("eraser", (0.90, 0.50, 0.48), 0.8), "x", 40).location = (L, 0, 0)


def push_pin(x, y, turn, color, s=1.0, lean=26):
    g = group("pin", x, y, turn, 0.10 * s, (lean, 0))
    g.scale = (s, s, s)
    lathe(g, "pin", [(0, 0.12), (0.17, 0.12), (0.185, 0.14), (0.185, 0.17), (0.17, 0.19), (0.10, 0.21), (0.085, 0.27), (0.095, 0.42), (0.14, 0.50), (0.15, 0.53), (0.14, 0.555), (0, 0.565)], mat("pin", color, 0.18, coat=0.7), n=48)
    lathe(g, "needle", [(0.014, 0.12), (0.012, -0.08), (0, -0.14)], STEEL, n=12)


def microphone(x, y, turn, s=1.0):
    g = group("mic", x, y, turn, 0.34 * s)
    g.scale = (s, s, s)
    lathe(g, "body", [(0, -1.75), (0.15, -1.75), (0.17, -1.72), (0.17, -1.5), (0.19, -1.45), (0.27, 0.02), (0.30, 0.10), (0.30, 0.2)], BLACK, "x")
    lathe(g, "band", [(0.33, 0.18), (0.355, 0.20), (0.355, 0.30), (0.33, 0.32)], RED, "x")
    ball = [(0.345 * cos(rad(a)), 0.50 + 0.36 * sin(rad(a))) for a in range(-32, 91, 6)]
    lathe(g, "foam", [(r * 0.95, 0.5 + (z - 0.5) * 0.95) for r, z in ball], mat("foam", (0.05, 0.05, 0.06), 0.9), "x", 48)
    o = lathe(g, "grille", ball, STEEL, "x", 44)
    o.modifiers.clear()
    o.modifiers.new("mesh", "WIREFRAME").thickness = 0.018
    prism(g, "switch", [(px - 0.5, py) for px, py in rounded(0.26, 0.11, 0.05)], 0.22, 0.29, STEEL, bevel=0.01)


def cable(points, end, turn, s=1.0):
    """A USB-C lead, from off the page to its plug. It enters the plug straight, along its middle."""
    white = mat("lead white", (0.94, 0.94, 0.95), 0.4)
    ux, uy = cos(rad(turn)), sin(rad(turn))
    into = [(end[0] + ux * k, end[1] + uy * k) for k in (1.25, 0.85, 0.5, 0.0)]
    wire(group("cable", 0, 0), "cable", [(a, b, 0.075) for a, b in points + into], 0.047, white)
    g = group("plug", *end, turn, 0.0)
    g.scale = (s, s, s)
    prism(g, "grip", rounded(0.58, 0.27, 0.07), 0.0, 0.155, white, bevel=0.045, segments=5)
    lathe(g, "collar", [(0.070, 0.24), (0.070, 0.30), (0.064, 0.33), (0.064, 0.36), (0.058, 0.39), (0.058, 0.42), (0.049, 0.47)], white, "x", 40).location = (0, 0, 0.0775)
    prism(g, "tip", [(px - 0.40, py) for px, py in rounded(0.30, 0.205, 0.03)], 0.036, 0.119, STEEL, bevel=0.036, segments=5)


# ---- the desk -----------------------------------------------------------
# The pieces follow a half circle: high at both sides, low in the middle,
# leaving room for the words. Keep |x| < 3.9 low, since a phone shows only that.

def desk():
    paper("story", "story", 3.3, 3.87, -8.0, -1.05, -13, rolls=[(38, 1.95, 0.55)], folds=[(90, 0.62, 0.05, 0.10), (90, -0.68, 0.05, 0.10)])
    paper("smile", "smile", 1.15, 1.15, -9.0, 1.6, 8, rolls=[(-90, 0.02, 0.75)], wave=0.004, z=0.05)
    paper("grid", "grid", 3.1, 3.1, -5.75, -2.85, -9, rolls=[(52, 1.72, 0.5)], crumple=0.075, wave=0.01, z=0.07)
    paper("receipt", "receipt", 1.62, 2.54, -0.62, -3.42, -4, rolls=[(90, 0.92, 0.55)], wave=0.016)
    paper("photo", "photo", 1.95, 2.31, 2.85, -2.85, 9, rolls=[(128, 1.12, 0.9)], wave=0.006, z=0.05, gloss=True)
    paper("contact", "contact", 3.0, 3.12, 5.35, -2.7, 15, rolls=[(140, 1.75, 0.8)], wave=0.012, gloss=True)
    paper("shots", "shots", 2.75, 3.21, 8.0, -0.95, 14, rolls=[(218, 1.62, 0.6)], folds=[(90, 0.02, 0.045, 0.12)], crumple=0.02, z=0.06)

    pencil(-7.3, 1.22, -40, 0.82, 2.2)
    paperclip(-6.25, 1.2, -58, 0.95)
    key(-4.85, -0.42, -16, "cmd", (0.95, 0.95, 0.94), 0.74)
    key(-4.02, -1.0, -30, "rec", (0.85, 0.20, 0.14), 0.74)
    microphone(-8.35, -2.55, 24, 0.95)
    clapper(-2.8, -2.55, -7, 0.84)
    push_pin(-0.36, -2.75, 40, (0.16, 0.33, 0.85), 0.72)
    sd_card(1.05, -2.72, 9, 0.78)
    push_pin(2.72, -1.86, -30, (0.93, 0.68, 0.12), 0.72)
    paperclip(3.95, -1.1, 52, 0.8)
    canister(5.15, -0.38, 20, 0.92)
    binder_clip(8.45, 0.98, 190, 0.9)
    lens(8.35, -2.6, 24, 0.86)
    cable([(9.9, 2.3), (9.3, 2.5), (8.6, 2.5), (8.0, 2.35)], (6.62, 0.98), 48, 0.95)


# The little pictures in the hero's heading: name, how wide a view it needs, how to build it
ICONS = {
    "demos": (3.5, lambda: clapper(0.0, -0.45, 0, open_=22)),
    "tutorials": (1.30, lambda: key(0, -0.12, 14, "cmd", (0.95, 0.95, 0.94))),
    "lessons": (3.0, lambda: microphone(0.38, 0.30, 48)),
    "bug-reports": (1.62, lambda: (paper("bug", "bug", 1.3, 1.3, 0, -0.06, 7, rolls=[(-60, 0.25, 0.7)], wave=0.004), push_pin(0.02, 0.38, 30, (0.85, 0.16, 0.12), 0.8))),
    "updates": (1.75, lambda: canister(0.0, 0.0, 16, film=False)),
}
MODE = "icons" if OUT.endswith("/") else "desk"
if MODE == "desk":
    desk()

# ---- light, ground, camera ------------------------------------------------

if MODE == "desk":
    bpy.ops.mesh.primitive_plane_add(size=60)
    bpy.context.object.is_shadow_catcher = True

sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
sun.data.energy, sun.data.angle, sun.data.color = 2.75, rad(4.5), (1, 0.975, 0.94)
sun.rotation_euler = Vector((1.0, -0.82, -1.0)).to_track_quat("-Z", "Y").to_euler()
scene.collection.objects.link(sun)

world = bpy.data.worlds.new("world")
scene.world = world
world.use_nodes = True
wn, wl = world.node_tree.nodes, world.node_tree.links
bg = next(n for n in wn if n.type == "BACKGROUND")
# A bright softbox overhead against a dimmer room, so metal and glass have something to show
coord, sep, ramp = wn.new("ShaderNodeTexCoord"), wn.new("ShaderNodeSeparateXYZ"), wn.new("ShaderNodeValToRGB")
wl.new(coord.outputs["Generated"], sep.inputs[0]); wl.new(sep.outputs["X"], ramp.inputs[0]); wl.new(ramp.outputs[0], bg.inputs[0])
ramp.color_ramp.elements[0].color, ramp.color_ramp.elements[1].color = (0.95, 0.97, 1, 1), (0.30, 0.34, 0.44, 1)
ramp.color_ramp.elements[0].position, ramp.color_ramp.elements[1].position = 0.0, 0.45
bg.inputs[1].default_value = 0.62

cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
cam.data.type, cam.data.ortho_scale = "ORTHO", 19.2
tilt = rad(24)
cam.location, cam.rotation_euler = (0, -0.43 - 20 * sin(tilt), 20 * cos(tilt)), (tilt, 0, 0)
scene.collection.objects.link(cam)
scene.camera = cam

r = scene.render
r.engine, r.film_transparent = "CYCLES", True
r.resolution_x, r.resolution_y = WIDTH, round(WIDTH * 0.29166)
r.filepath, r.image_settings.file_format, r.image_settings.color_mode = OUT, "PNG", "RGBA"
scene.view_settings.view_transform = "Standard"
scene.cycles.samples, scene.cycles.use_denoising = SAMPLES, True
prefs = bpy.context.preferences.addons["cycles"].preferences
prefs.compute_device_type = "METAL"
prefs.get_devices()
for d in prefs.devices:
    d.use = d.type == "METAL"
scene.cycles.device = "GPU"
if MODE == "desk":
    bpy.ops.render.render(write_still=True)
else:
    r.resolution_y = WIDTH
    cam.location = (0, -20 * sin(tilt), 20 * cos(tilt))
    keep = set(scene.objects)
    for name, (view, build) in ICONS.items():
        build()
        cam.data.ortho_scale, r.filepath = view, f"{OUT}{name}.png"
        bpy.ops.render.render(write_still=True)
        for o in [o for o in scene.objects if o not in keep]:
            bpy.data.objects.remove(o, do_unlink=True)
