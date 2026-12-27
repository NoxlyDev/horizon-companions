//! Runs the UI against a recording canvas: checks the input logic, and writes what
//! was drawn to $UI_DUMP for tools/ui_preview.py.
use std::fmt::Write;

use mod_api::{GuiClipRefusal, GuiEntityError};

use super::*;

/// Held by each test that uses the shared state.
pub static ALONE: Mutex<()> = Mutex::new(());

pub struct Canvas {
    size: [f32; 2],
    out: String,
}

impl DrawContext for Canvas {
    fn size(&self) -> [f32; 2] {
        self.size
    }
    fn fill(&mut self, r: [f32; 4], argb: u32) {
        writeln!(self.out, "fill\t{argb}\t{} {} {} {}", r[0], r[1], r[2], r[3]).unwrap();
    }
    fn quad(&mut self, p: [[f32; 2]; 4], argb: u32) {
        let points: Vec<_> = p.iter().flatten().map(f32::to_string).collect();
        writeln!(self.out, "quad\t{argb}\t{}", points.join(" ")).unwrap();
    }
    fn text(&mut self, text: &str, at: [f32; 2], argb: u32, _: bool) {
        writeln!(self.out, "text\t{argb}\t{} {}\t{text}", at[0], at[1]).unwrap();
    }
    fn text_scaled(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool, _: f32) {
        self.text(text, at, argb, shadow);
    }
    fn text_width(&self, text: &str) -> f32 {
        // The game font's usual advance is 6, with a few narrow letters.
        let wide = |c| match c {
            'i' | '.' | '!' | '\'' | ',' | '|' => 2.0,
            'l' => 3.0,
            't' | 'I' | ' ' => 4.0,
            'f' | 'k' => 5.0,
            _ => 6.0,
        };
        text.chars().map(wide).sum()
    }
    fn push_clip(&mut self, _: [f32; 4]) -> Result<(), GuiClipRefusal> {
        Ok(())
    }
    fn pop_clip(&mut self) -> Result<(), GuiClipRefusal> {
        Ok(())
    }
    fn game_time_delta_ticks(&self) -> f32 {
        5.0
    }
    fn entity(&mut self, _: &GuiEntity, v: GuiEntityView) -> Result<(), GuiEntityError> {
        let r = v.rect;
        writeln!(self.out, "entity\t{}\t{} {} {} {}", v.size, r[0], r[1], r[2], r[3]).unwrap();
        Ok(())
    }
}

pub fn member(species: usize, level: i32, part: f32, out: u128, nick: &str) -> Member {
    let mut m = Member { species, level, xp: 0, health: 0.0, out, nick: nick.into() };
    m.health = (m.max_hp() * part).floor();
    m
}

pub fn dump(name: &str, draw: impl Fn(&mut Canvas)) {
    let mut canvas = Canvas { size: [427.0, 240.0], out: String::new() };
    draw(&mut canvas);
    assert!(!canvas.out.is_empty());
    if let Ok(dir) = std::env::var("UI_DUMP") {
        std::fs::write(format!("{dir}/{name}.txt"), canvas.out).unwrap();
    }
}

pub fn middle([x, y, w, h]: Rect) -> [f32; 2] {
    [x + w / 2.0, y + h / 2.0]
}

/// One test: the state is shared.
#[test]
fn draws_and_takes_input() {
    let _alone = ALONE.lock().unwrap();
    dump("empty", |c| screen(c, [0.0, 0.0]));
    set_party(vec![
        member(0, 12, 1.0, 0, ""),
        member(0, 9, 0.4, 7, "Si Panjang Nama X"),
        member(0, 15, 0.1, 0, ""),
        member(0, 5, 0.0, 0, ""),
    ]);
    let at = Layout::new([427.0, 240.0]);
    dump("info", |c| screen(c, middle(at.slot(2))));
    dump("hud", |c| {
        for _ in 0..4 {
            c.out.clear();
            hud(c);
        }
    });

    // Choosing, then dragging one slot on another asks for a swap and follows it.
    pressed(middle(at.slot(0)), 0);
    released(middle(at.slot(0)));
    assert!(take_requests().is_empty());
    pressed(middle(at.slot(0)), 0);
    dump("drag", |c| screen(c, middle(at.slot(2))));
    released(middle(at.slot(2)));
    assert_eq!(take_requests(), [Request::Swap { a: VarInt(0), b: VarInt(2) }]);
    assert_eq!(STATE.lock().unwrap().selected, 2);
    // An empty slot is no place to drop on.
    pressed(middle(at.slot(1)), 0);
    released(middle(at.slot(5)));
    assert!(take_requests().is_empty());

    pressed(middle(at.tab(Tab::Stats)), 0);
    dump("stats", |c| screen(c, middle(at.send)));
    pressed(middle(at.send), 0);
    assert_eq!(take_requests(), [Request::Toggle { slot: VarInt(1) }]);

    // Renaming: letters go to the name, not to shortcuts; Escape drops it.
    pressed(middle(at.name), 0);
    assert!(key("key.keyboard.r") && typed('r'));
    assert!(key("key.keyboard.escape"));
    assert!(take_requests().is_empty());
    assert!(!key("key.keyboard.escape"), "the next Escape closes the screen");
    pressed(middle(at.name), 0);
    for _ in 0..20 {
        key("key.keyboard.backspace");
    }
    "Api\u{a7} Kecil".chars().for_each(|c| {
        typed(c);
    });
    dump("rename", |c| screen(c, middle(at.name)));
    key("key.keyboard.enter");
    let name = "Api Kecil".to_owned();
    assert_eq!(take_requests(), [Request::Rename { slot: VarInt(1), name }]);

    select(false);
    select(false);
    assert_eq!(STATE.lock().unwrap().selected, 3, "wraps round");
    set_party(vec![member(0, 5, 1.0, 0, "")]);
    assert_eq!(STATE.lock().unwrap().selected, 0, "a shorter party keeps a valid slot");
}
