"""Imports a made-up creature from a made-up pack. Run: python3 tools/test_import_pack.py [OUT]"""
import io, json, sys, tempfile, zipfile
from pathlib import Path
from PIL import Image
sys.path.insert(0, str(Path(__file__).parent))
import import_pack as ip

cube = lambda o, s, **k: {"origin": o, "size": s, "uv": [0, 0], **k}
GEO = {"minecraft:geometry": [{"description": {"texture_width": 32, "texture_height": 32}, "bones": [
    {"name": "Head", "parent": "body", "pivot": [0, 8, -4], "cubes": [cube([-2, 6, -8], [4, 4, 4], mirror=True)]},
    {"name": "body", "pivot": [0, 4, 0], "cubes": [cube([-3, 2, -4], [6, 6, 8], rotation=[10, 0, 0], pivot=[0, 4, 0])]},
    {"name": "leg", "parent": "body", "pivot": [2, 2, 0], "cubes": [
        {"origin": [1, 0, -1], "size": [2, 2, 2], "uv": {"north": {"uv": [0, 0], "uv_size": [2, 2]}}}]}]}]}
ANIM = {"animations": {
    "animation.pebblit.ground_idle": {"loop": True, "bones": {"body": {"position": [0, "math.sin(q.anim_time*180)*0.5", 0]}}},
    "animation.pebblit.ground_walk": {"animation_length": 1, "bones": {
        "leg": {"rotation": {"0.0": [30, 0, 0], "0.5": {"post": [-30, 0, 0], "lerp_mode": "catmullrom"}, "1.0": [30, 0, 0]}},
        "head": {"rotation": ["__import__('os').getcwd()", 0, 0]}}}}}

with tempfile.TemporaryDirectory() as tmp:
    pack = Path(tmp) / "pack.zip"
    png = io.BytesIO()
    Image.new("RGBA", (32, 32), "grey").save(png, "PNG")
    with zipfile.ZipFile(pack, "w") as z:
        z.writestr("a/pebblit.geo.json", json.dumps(GEO))
        z.writestr("b/pebblit.animation.json", json.dumps(ANIM))
        z.writestr("c/pebblit.png", png.getvalue())
        z.writestr("d/pebblit.json", json.dumps({"name": 'Peb"blit', "primaryType": "rock", "baseStats": {"hp": 70}}))
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(tmp) / "out"
    assert ip.run(pack, ["pebblit", "nobody", "../evil", "lumo"], out) == ["nobody", "../evil", "lumo"]
    assert ip.run(pack, ["pebblit"], out) == [], "importing again starts afresh"
    source = (out / "src/model.rs").read_text()
    assert "[Species; 2]" in source and 'name: "Pebblit"' in source and 'types: "Rock", base: [70, 50,' in source
    assert "__import__" not in source and "getcwd" not in source
    assert (out / "assets/companions/textures/entity/pebblit.png").exists()
    bones, clips = ip.convert("pebblit", GEO, ANIM["animations"])
    assert [b[0] for b in bones] == [-1, 0, 0] and bones[1][3], "parents first, head found"
    assert [len(b[4]) for b in bones] == [6, 6, 1]
    assert clips["idle"][0] == 2.0, "the sine's own length"
    legs = dict(clips["walk"][1])[2]
    assert legs[0][0] == -30 and abs(legs[len(legs) // 2][0] - 30) < 5
    mine = Path(tmp) / "mine"
    mine.mkdir()
    try:
        ip.run(pack, ["pebblit"], mine)
        raise AssertionError("overwrote a folder that isn't ours")
    except SystemExit:
        pass
print("ok")
