"""Adds creatures from a pack you own to a local copy of the mod.

Usage: import_pack.py PACK NAME [NAME ...]

PACK is a .jar or .zip holding Bedrock-format files: for each NAME a NAME.geo.json,
and beside it or anywhere else NAME.png and, if it has one, NAME.animation.json.
A NAME.json with "baseStats" gives stats and types.

The result goes to local/, which git ignores; the repository itself never changes and
holds nothing from the pack. Build it with:  cd local && cargo horizon-mod build --wasm
What you build contains the pack's files: its licence decides whether you may share it.
"""
import argparse, ast, io, json, math, operator, re, shutil, sys, zipfile
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parent.parent
FPS = 15
MAX_BONES = 96  # render.rs
CLIPS = {"idle": ("ground_idle", "idle"), "walk": ("ground_walk", "walk"), "blink": ("blink",)}
STATS = ("hp", "attack", "defence", "special_attack", "special_defence", "speed")

# ---- Molang: a small syntax-tree walker, never eval, as packs are untrusted ----

FUNCS = {"sin": lambda a: math.sin(math.radians(a)), "cos": lambda a: math.cos(math.radians(a)),
         "abs": abs, "sqrt": math.sqrt, "floor": math.floor, "ceil": math.ceil, "min": min, "max": max,
         "clamp": lambda v, a, b: min(max(v, a), b), "lerp": lambda a, b, t: a + (b - a) * t, "mod": math.fmod}
BINOPS = {ast.Add: operator.add, ast.Sub: operator.sub, ast.Mult: operator.mul, ast.Div: operator.truediv}

def molang(value, t):
    if isinstance(value, (int, float)):
        return float(value)
    text = re.sub(r"\b(q|query)\.(anim_time|life_time)\b", "t", str(value).strip().rstrip(";").lower())
    text = re.sub(r"\bmath\.", "", text)

    def walk(n):
        if isinstance(n, ast.Constant) and isinstance(n.value, (int, float)):
            return n.value
        if isinstance(n, ast.Name) and n.id == "t":
            return t
        if isinstance(n, ast.UnaryOp) and isinstance(n.op, (ast.USub, ast.UAdd)):
            return -walk(n.operand) if isinstance(n.op, ast.USub) else walk(n.operand)
        if isinstance(n, ast.BinOp) and type(n.op) in BINOPS:
            return BINOPS[type(n.op)](walk(n.left), walk(n.right))
        if isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id in FUNCS:
            return FUNCS[n.func.id](*map(walk, n.args))
        raise ValueError(f"unsupported expression {value!r}")

    return float(walk(ast.parse(text, mode="eval").body))

def side(key, which, t):
    if isinstance(key, dict):
        key = key.get(which, key.get("post", key.get("pre")))
    return [molang(x, t) for x in key] if isinstance(key, list) else [molang(key, t)] * 3

def channel(data, t, default):
    if data is None:
        return list(default)
    if not isinstance(data, dict) or "post" in data or "pre" in data:
        return side(data, "post", t)
    keys = sorted((float(k), v) for k, v in data.items())
    if t <= keys[0][0]:
        return side(keys[0][1], "pre", t)
    if t >= keys[-1][0]:
        return side(keys[-1][1], "post", t)
    i = next(i for i in range(len(keys) - 1) if keys[i][0] <= t < keys[i + 1][0])
    (t0, a), (t1, b) = keys[i], keys[i + 1]
    u = (t - t0) / (t1 - t0)
    p1, p2 = side(a, "post", t), side(b, "pre", t)
    if not any(isinstance(k, dict) and k.get("lerp_mode") == "catmullrom" for k in (a, b)):
        return [x + (y - x) * u for x, y in zip(p1, p2)]
    p0 = side(keys[max(i - 1, 0)][1], "post", t)
    p3 = side(keys[min(i + 2, len(keys) - 1)][1], "pre", t)
    return [0.5 * (2 * q + (r - p) * u + (2 * p - 5 * q + 4 * r - s) * u * u + (3 * q - p - 3 * r + s) * u ** 3)
            for p, q, r, s in zip(p0, p1, p2, p3)]

def pose(tracks, t):
    """Rotation in degrees, position in blocks, scale; X is mirrored from Bedrock's."""
    r = channel(tracks.get("rotation"), t, (0, 0, 0))
    p = channel(tracks.get("position"), t, (0, 0, 0))
    s = channel(tracks.get("scale"), t, (1, 1, 1))
    return [-r[0], -r[1], r[2], -p[0] / 16, p[1] / 16, p[2] / 16, *s]

def clip_length(clip):
    if "animation_length" in clip:
        return max(float(clip["animation_length"]), 0.05)
    for length in (1, 2, 4, 8):  # the shortest loop that joins up
        if all(abs(x - y) < 1e-3 for tracks in clip.get("bones", {}).values() for t in (0.0, 0.31, 0.77)
               for x, y in zip(pose(tracks, t), pose(tracks, t + length))):
            return float(length)
    return 8.0

# ---- geometry ----

def rot(p, pivot, r):
    x, y, z = (p[i] - pivot[i] for i in range(3))
    a, b, c = (math.radians(v) for v in r)
    y, z = y * math.cos(a) - z * math.sin(a), y * math.sin(a) + z * math.cos(a)
    x, z = x * math.cos(b) + z * math.sin(b), -x * math.sin(b) + z * math.cos(b)
    x, y = x * math.cos(c) - y * math.sin(c), x * math.sin(c) + y * math.cos(c)
    return [x + pivot[0], y + pivot[1], z + pivot[2]]

def flip(p):
    return [-p[0], p[1], p[2]]

def cube_quads(cube, mirror, tw, th):
    (ox, oy, oz), (dx, dy, dz) = cube["origin"], cube["size"]
    inf = cube.get("inflate", 0)
    x0, x1, y0, y1, z0, z1 = -(ox + dx) - inf, -ox + inf, oy - inf, oy + dy + inf, oz - inf, oz + dz + inf
    faces = {  # top left, bottom left, bottom right, top right, seen from outside
        "north": [(x1, y1, z0), (x1, y0, z0), (x0, y0, z0), (x0, y1, z0)],
        "south": [(x0, y1, z1), (x0, y0, z1), (x1, y0, z1), (x1, y1, z1)],
        "east": [(x1, y1, z1), (x1, y0, z1), (x1, y0, z0), (x1, y1, z0)],
        "west": [(x0, y1, z0), (x0, y0, z0), (x0, y0, z1), (x0, y1, z1)],
        "up": [(x0, y1, z0), (x0, y1, z1), (x1, y1, z1), (x1, y1, z0)],
        "down": [(x0, y0, z1), (x0, y0, z0), (x1, y0, z0), (x1, y0, z1)],
    }
    if isinstance(cube["uv"], dict):
        uvs = {}
        for name, face in cube["uv"].items():
            (u, v), (w, h) = face["uv"], face["uv_size"]
            uvs[name] = (u, v, u + w, v + h)
    else:
        u, v = cube["uv"]
        w, h, d = (math.floor(n) for n in (dx, dy, dz))
        uvs = {
            "east": (u, v + d, u + d, v + d + h), "north": (u + d, v + d, u + d + w, v + d + h),
            "west": (u + d + w, v + d, u + 2 * d + w, v + d + h),
            "south": (u + 2 * d + w, v + d, u + 2 * d + 2 * w, v + d + h),
            "up": (u + d, v, u + d + w, v + d), "down": (u + d + w, v + d, u + d + 2 * w, v),
        }
        if cube.get("mirror", mirror):
            uvs["east"], uvs["west"] = uvs["west"], uvs["east"]
            uvs = {k: (c, b, a, e) for k, (a, b, c, e) in uvs.items()}
    for name, corners in faces.items():
        if name not in uvs or math.dist(corners[0], corners[1]) < 1e-6 or math.dist(corners[1], corners[2]) < 1e-6:
            continue
        pts = [list(p) for p in corners]
        if "rotation" in cube:
            r = cube["rotation"]
            pts = [rot(p, flip(cube.get("pivot", [0, 0, 0])), [-r[0], -r[1], r[2]]) for p in pts]
        a, b, c, e = uvs[name]
        yield [[x / 16 for x in p] for p in pts], [a * 16 / tw, b * 16 / th, c * 16 / tw, e * 16 / th]

def convert(name, geo, animations):
    g = geo["minecraft:geometry"][0]
    tw, th = g["description"]["texture_width"], g["description"]["texture_height"]
    todo, order = list(g["bones"]), []
    while todo:  # parents before children
        known = {b["name"] for b in order}
        ready = [b for b in todo if b.get("parent") is None or b["parent"] in known]
        if not ready:
            raise ValueError("a bone's parent is missing")
        order += ready
        todo = [b for b in todo if b not in ready]
    if len(order) > MAX_BONES:
        raise ValueError(f"{len(order)} bones; the renderer takes {MAX_BONES}")
    index = {b["name"]: i for i, b in enumerate(order)}
    bones = []
    for b in order:
        r = b.get("rotation", [0, 0, 0])
        quads = [q for c in b.get("cubes", []) for q in cube_quads(c, b.get("mirror", False), tw, th)]
        bones.append((index.get(b.get("parent"), -1), [v / 16 for v in flip(b.get("pivot", [0, 0, 0]))],
                      [-r[0], -r[1], r[2]], b["name"].lower() == "head", quads))
    lower = {k.lower(): i for k, i in index.items()}
    clips = {}
    for key, endings in CLIPS.items():
        found = next((c for e in endings for k, c in animations.items() if k.split(".")[-1] == e), None)
        length, tracks = 1.0, []
        if found:
            length = clip_length(found)
            frames = max(2, round(length * FPS) + 1)
            for bone, data in found.get("bones", {}).items():
                if bone.lower() not in lower:
                    continue
                try:
                    tracks.append((lower[bone.lower()], [pose(data, length * i / (frames - 1)) for i in range(frames)]))
                except (ValueError, SyntaxError, TypeError, ZeroDivisionError) as e:
                    print(f"  {name}: {key} of bone {bone} left still ({e})")
        clips[key] = (length, tracks)
    return bones, clips

# ---- the pack ----

class Pack:
    def __init__(self, path):
        self.zip = zipfile.ZipFile(path)
        self.files = [n for n in self.zip.namelist() if not n.endswith("/")]

    def find(self, name, ending):
        """NAME + ending, else the first variant of it (NAME_something)."""
        base = lambda f: PurePosixPath(f).name.lower()
        exact = [f for f in self.files if base(f) == name + ending]
        variant = [f for f in self.files if base(f).startswith(name + "_") and base(f).endswith(ending)]
        return next(iter(sorted(exact, key=len) or sorted(variant, key=len)), None)

    def read(self, file):
        if self.zip.getinfo(file).file_size > 32 << 20:
            raise ValueError(f"{file} is too large")
        return self.zip.read(file)

    def json(self, file):
        return json.loads(self.read(file).decode("utf-8-sig"))

    def stats(self, name):
        for f in self.files:
            if PurePosixPath(f).name.lower() == name + ".json":
                data = self.json(f)
                if isinstance(data, dict) and "baseStats" in data:
                    return data
        return {}

# ---- writing ----

def num(v):
    return repr(round(float(v), 4) + 0.0)

def row(values):
    return "[" + ",".join(map(num, values)) + "]"

def rust(name, title, bones, clips, types, base):
    up = name.upper()
    out = [f"const {up}_BONES: &[Bone] = &["]
    for parent, pivot, rest, head, quads in bones:
        body = ",".join("([%s],%s)" % (",".join(map(row, p)), row(u)) for p, u in quads)
        out.append("    Bone { parent: %d, pivot: %s, rest: %s, head: %s, quads: &[%s] }," % (
            parent, row(pivot), row(rest), str(head).lower(), body))
    out.append("];")
    for key, (length, tracks) in clips.items():
        out.append(f"const {up}_{key.upper()}: Clip = Clip {{ length: {num(length)}, tracks: &[")
        out += ["    Track { bone: %d, frames: &[%s] }," % (b, ",".join(map(row, f))) for b, f in tracks]
        out.append("] };")
    entry = ('    Species { name: %s, id: "companions:%s", filled: "companions:%s_catcher", sprite: "companions:entity/%s", '
             "types: %s, base: %s, model: Model { bones: %s_BONES, idle: %s_IDLE, walk: %s_WALK, blink: %s_BLINK } }," % (
                 json.dumps(title, ensure_ascii=False), name, name, name, json.dumps(types), base, up, up, up, up))
    return "\n".join(out) + "\n", entry

def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")

def add(mod, pack, name):
    geo, texture = pack.find(name, ".geo.json"), pack.find(name, ".png")
    if not geo or not texture:
        raise ValueError("the pack has no " + ("model" if not geo else "texture") + " for it")
    animation = pack.find(name, ".animation.json")
    bones, clips = convert(name, pack.json(geo), pack.json(animation)["animations"] if animation else {})
    data = pack.stats(name)
    # Plain words only: these end up in Rust source.
    word = lambda s: re.sub(r"[^A-Za-z]", "", str(s)).title()
    title = re.sub(r"[^\w '.-]", "", str(data.get("name", name.replace("_", " ").title())))[:24] or name
    types = "/".join(word(data[k]) for k in ("primaryType", "secondaryType") if data.get(k)) or "Normal"
    base = [min(max(int(data.get("baseStats", {}).get(k, 50)), 1), 255) for k in STATS]
    size = data.get("hitbox", {})
    width, height = (min(max(float(size.get(k, d)), 0.3), 4.0) for k, d in (("width", 0.8), ("height", 0.9)))

    source = (mod / "src/model.rs").read_text()
    code, entry = rust(name, title, bones, clips, types, base)
    count = int(re.search(r"\[Species; (\d+)\]", source)[1])
    head, tail = source.split("pub static SPECIES", 1)
    tail = tail.replace(f"[Species; {count}]", f"[Species; {count + 1}]").rstrip()
    assert tail.endswith("];")
    (mod / "src/model.rs").write_text(f"{head}{code}\npub static SPECIES{tail[:-2]}{entry}\n];\n")

    assets, horizon = mod / "assets/companions", mod / "data/companions/horizon"
    (assets / f"textures/entity/{name}.png").write_bytes(pack.read(texture))
    shutil.copy(assets / "textures/item/catcher.png", assets / f"textures/item/{name}_catcher.png")
    item = f"companions:item/{name}_catcher"
    write(assets / f"items/{name}_catcher.json", {"model": {"type": "minecraft:model", "model": item}})
    write(assets / f"models/item/{name}_catcher.json", {"parent": "minecraft:item/generated", "textures": {"layer0": item}})
    write(horizon / f"item/{name}_catcher.json", {"template": "minecraft:diamond", "max_stack_size": 1})
    write(horizon / f"entity_type/{name}.json", {"template": "minecraft:wolf", "width": width, "height": height, "allowed_in_peaceful": True})
    lang = json.loads((assets / "lang/en_us.json").read_text())
    lang[f"entity.companions.{name}"] = title
    lang[f"item.companions.{name}_catcher"] = f"Catching Lantern ({title})"
    write(assets / "lang/en_us.json", lang)
    print(f"  {name}: {len(bones)} bones, animations: " + (", ".join(k for k, c in clips.items() if c[1]) or "none"))

def run(pack, names, out):
    pack = Pack(pack)
    if out.exists():
        # Only ever replaces what this tool made; the build cache stays.
        if not (out / ".imported").exists():
            raise SystemExit(f"{out} exists and was not made by this tool")
        for entry in out.iterdir():
            if entry.name not in ("target", ".horizon"):
                shutil.rmtree(entry) if entry.is_dir() and not entry.is_symlink() else entry.unlink()
    out.mkdir(exist_ok=True)
    (out / ".imported").touch()
    shutil.copytree(ROOT / "mod", out, dirs_exist_ok=True, ignore=shutil.ignore_patterns("target", ".horizon", "mod.wasm"))
    failed = []
    for name in dict.fromkeys(names):
        try:
            if not re.fullmatch(r"[a-z][a-z0-9_]{0,31}", name) or name in ("lumo", "catcher"):
                raise ValueError("names are lower case letters, digits and _, and not one the mod uses")
            add(out, pack, name)
        except (ValueError, KeyError, TypeError) as e:
            print(f"  {name}: skipped, {e}")
            failed.append(name)
    return failed

def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("pack", type=Path)
    args.add_argument("names", nargs="+", metavar="NAME")
    args = args.parse_args()
    failed = run(args.pack, args.names, ROOT / "local")
    print("Now: cd local && cargo horizon-mod build --wasm")
    sys.exit(bool(failed))

if __name__ == "__main__":
    main()
