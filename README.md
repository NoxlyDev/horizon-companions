# Horizon Companions

A creature-companion mod for [Horizon](https://github.com/horizon-rust/horizon), written in Rust and
built to WebAssembly. Catch creatures, keep a party of six and send them out to follow you.

**Status: early.** It builds and its tests pass, but this version has not been tried in the game yet.
The in-game text is in Indonesian.

## What works
- Party of six, saved on the player, with nicknames, levels and health that recovers over time
- Party bar on the HUD and a summary screen: info, stat chart, drag to swap, rename
- Bone-animated creatures (idle, walk, blink)
- Turn-based battles, decided on the server: elements, accuracy, limited moves, swapping, fleeing,
  experience and levels. Health and experience stay after the battle
- Catching by chance: the more a creature is hurt, the better. In battle or with a thrown lantern
- Battle HUD: fighter cards, damage numbers, party pips, by mouse or keys

## Not yet
Battles between players, evolution, natural spawning, sounds, storage beyond the party, and animating
the creatures in the world during a battle.

## Try it
Needs Horizon nightly 2026-12-25 or later (Minecraft 26.4.1). Put `companions.hmod` in the instance's
`horizon-mods/`, turn it on in the launcher, then in a world with cheats:

    /summon companions:lumo
    /give @s companions:catcher 16

| Key | Does |
|---|---|
| R | send out / call back |
| Up, Down | choose a slot |
| M | summary |
| O | show / hide the party bar |
| N | battle the nearest wild creature within 10 blocks, or practise on a dummy |

## Build

    cd mod
    cargo horizon-mod build --wasm
    cargo +1.99.1 test --lib

To look at the UI without the game (needs Pillow and the DejaVu fonts):

    mkdir -p /tmp/ui && (cd mod && UI_DUMP=/tmp/ui cargo +1.99.1 test --lib)
    python3 tools/ui_preview.py /tmp/ui ui.png

`tools/sample_creature.py` makes Lumo, the sample creature: its model, animations, texture and icons.
Start there to add your own. A creature also needs an `entity_type` and a filled-lantern item in `mod/data`.

## Import creatures from a pack you own
The repository ships only its own sample creature. The importer reads Bedrock-format models and
animations from a `.jar` or `.zip` on your computer and adds them to a local copy of the mod:

    python3 tools/import_pack.py path/to/pack.jar name another_name
    cd local
    cargo horizon-mod build --wasm

It looks for `name.geo.json`, `name.png`, and if they exist `name.animation.json` and a `name.json`
with `baseStats`. Animations used are idle, walk and blink. GUI art, sounds and moves are not imported.

`local/` is ignored by git. What you build there contains the pack's files, so the pack's licence and
the rights to its characters decide what you may do with it: keep it to yourself unless they allow
sharing, and don't commit it here.

Test the importer with `python3 tools/test_import_pack.py`.

## Code
`bout.rs` is the rules, with no game in them; `duel.rs` runs battles on the server; `battle.rs` is the
HUD and only plays what the server sends. `party.rs` keeps the party, `ui.rs` draws its bar and screen.

## Licence
MIT, code and art in this repository. Not affiliated with Mojang or the Horizon project.
