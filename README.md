# Horizon Companions

A creature-companion mod for [Horizon](https://github.com/horizon-rust/horizon), written in Rust and
built to WebAssembly. Catch creatures, keep a party of six and send them out to follow you.

**Status: early.** It builds and its tests pass, but this version has not been tried in the game yet.
The in-game text is in Indonesian.

## What works
- Party of six, saved on the player, with nicknames, levels and health that recovers over time
- Party bar on the HUD and a summary screen: info, stat chart, drag to swap, rename
- Bone-animated creatures (idle, walk, blink)
- Battle HUD: fighter cards, damage numbers, party pips, moves and swapping, by mouse or keys.
  For now it is a practice bout against a training dummy. It runs on the client with stand-in damage

## Not yet
Server-side battles, experience, evolution, natural spawning, sounds, storage beyond the party.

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
| N | practice battle |

## Build

    cd mod
    cargo horizon-mod build --wasm
    cargo +1.99.1 test --lib

To look at the UI without the game (needs Pillow and the DejaVu fonts):

    mkdir -p /tmp/ui && (cd mod && UI_DUMP=/tmp/ui cargo +1.99.1 test --lib)
    python3 tools/ui_preview.py /tmp/ui ui.png

`tools/sample_creature.py` makes Lumo, the sample creature: its model, animations, texture and icons.
Start there to add your own. A creature also needs an `entity_type` and a filled-lantern item in `mod/data`.

## Licence
MIT, code and art. Not affiliated with Mojang or the Horizon project.
