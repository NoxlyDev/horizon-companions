//! The battle HUD: two fighter cards, a message box and a menu, over the world.
//! It plays the steps the server sends (`duel.rs`) and sends back one choice at a
//! time; no rule is decided here. The look is this mod's own.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use mod_api::{DrawContext, GuiEntity, GuiEntityLook, GuiEntityView};

use crate::bout::{Effect, Step, moves};
use crate::duel::{Start, Update};
use crate::party::{Member, Party, SIZE};
use crate::ui::{
    self,
    ACCENT, BAD, EDGE, GOOD, INSET, MUTED, PANEL, Rect, Request, WARN, WHITE, block, centred, fitted, panel,
    type_colour,
};
use mod_api::VarInt;

/// Ticks each message stays before the next step.
const STEP: u32 = 24;
/// Ticks to wait for the server before letting the player choose again.
const PATIENCE: u32 = 100;

struct Fighter {
    kind: String,
    name: String,
    level: i32,
    types: String,
    health: f32,
    max: f32,
    /// The health the bar shows, sliding towards the real one.
    shown: f32,
    /// Ticks left of the flash after a hit.
    hurt: u32,
    /// How far the card still has to slide in, 1 to 0.
    enter: f32,
    /// The last damage taken and how many ticks its number has floated.
    popup: Option<(f32, f32)>,
}

/// Ticks a damage number floats.
const FLOAT: f32 = 22.0;

impl Fighter {
    fn of(member: &Member) -> Self {
        Self {
            kind: member.species().id.to_owned(),
            name: member.name().to_owned(),
            level: member.level,
            types: member.species().types.to_owned(),
            health: member.health,
            max: member.max_hp(),
            shown: member.health,
            hurt: 0,
            enter: 1.0,
            popup: None,
        }
    }
    fn hit(&mut self, left: f32) {
        self.popup = Some(((self.health - left).max(0.0), 0.0));
        self.health = left;
        self.hurt = 10;
    }
    /// Moves what is only for the eye, by the frame rather than the tick.
    fn animate(&mut self, ticks: f32) {
        self.enter = (self.enter - ticks / 8.0).max(0.0);
        self.popup = self.popup.map(|(n, age)| (n, age + ticks)).filter(|(_, age)| *age < FLOAT);
    }
    fn tick(&mut self) {
        self.hurt = self.hurt.saturating_sub(1);
        let step = (self.max / 30.0).max(0.2);
        self.shown += (self.health - self.shown).clamp(-step, step);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Menu {
    Root,
    Moves,
    Swap,
}

struct Battle {
    party: Party,
    slot: usize,
    me: Fighter,
    foe: Fighter,
    /// Uses left of each move of the one fighting.
    uses: Vec<VarInt>,
    turn: i32,
    practice: bool,
    log: Vec<String>,
    menu: Menu,
    cursor: usize,
    steps: VecDeque<Step>,
    wait: u32,
    /// Ticks since a choice went to the server, until it answers.
    sent: Option<u32>,
    must_swap: bool,
    over: bool,
    size: [f32; 2],
    age: u32,
}

static BATTLE: Mutex<Option<Battle>> = Mutex::new(None);
/// A battle has begun: the next client tick opens the screen.
static OPEN: AtomicBool = AtomicBool::new(false);

/// One entry of the menu now open.
struct Choice {
    label: String,
    note: String,
    /// The line over the menu while it is pointed at.
    about: String,
    colour: u32,
    usable: bool,
}

impl Battle {
    /// None when the party the client knows has no such slot.
    fn new(party: Party, start: &Start) -> Option<Self> {
        let slot = usize::try_from(start.slot.0).ok()?;
        let me = Fighter::of(party.get(slot)?);
        let foe = Fighter {
            kind: start.kind.clone(),
            name: start.name.clone(),
            level: start.level.0,
            types: start.types.clone(),
            health: start.health,
            max: start.max.max(1.0),
            shown: start.health,
            hurt: 0,
            enter: 1.0,
            popup: None,
        };
        Some(Self {
            slot,
            me,
            foe,
            party,
            uses: Vec::new(),
            practice: start.practice,
            log: Vec::new(),
            turn: 1,
            menu: Menu::Root,
            cursor: 0,
            steps: VecDeque::new(),
            wait: 0,
            sent: None,
            must_swap: false,
            over: false,
            size: [0.0; 2],
            age: 0,
        })
    }

    fn busy(&self) -> bool {
        self.wait > 0 || !self.steps.is_empty() || self.sent.is_some_and(|t| t < PATIENCE)
    }

    /// Sends a choice and waits for what comes of it.
    fn send(&mut self, request: Request) {
        ui::request(request);
        self.sent = Some(0);
        self.open(Menu::Root);
    }

    fn choices(&self) -> Vec<Choice> {
        let choice = |label: &str, note: String, about: &str, colour, usable| Choice {
            label: label.to_owned(),
            note,
            about: about.to_owned(),
            colour,
            usable,
        };
        if self.over {
            return vec![choice("Selesai", String::new(), "Kembali ke dunia", ACCENT, true)];
        }
        let (catch, flee) = if self.practice {
            ("Tidak bisa di latihan", "Akhiri latihan")
        } else {
            ("Pakai satu lentera", "Bisa gagal")
        };
        match self.menu {
            Menu::Root => vec![
                choice("Serang", String::new(), "Pilih jurus", BAD, true),
                choice("Ganti", String::new(), "Tukar yang maju", GOOD, self.party.len() > 1),
                choice("Tangkap", String::new(), catch, WARN, !self.practice),
                choice("Kabur", String::new(), flee, MUTED, true),
            ],
            Menu::Moves => moves(&self.me.types)
                .iter()
                .zip(&self.uses)
                .map(|(m, left)| {
                    let uses = format!("{}/{}", left.0, m.most);
                    let about = format!("{} {}  Kena {}%", m.kind, m.power, m.hit);
                    choice(m.name, uses, &about, type_colour(m.kind), left.0 > 0)
                })
                .collect(),
            Menu::Swap => self
                .party
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let usable = i != self.slot && m.health > 0.0;
                    let note = format!("{}/{}", m.health.ceil(), m.max_hp());
                    let about = if i == self.slot {
                        "Sedang maju".to_owned()
                    } else if m.health <= 0.0 {
                        "Pingsan".to_owned()
                    } else {
                        format!("Lv.{}  {}", m.level, m.species().types)
                    };
                    choice(m.name(), note, &about, if usable { GOOD } else { EDGE }, usable)
                })
                .collect(),
        }
    }

    fn open(&mut self, menu: Menu) {
        self.menu = menu;
        let usable = self.choices().iter().position(|c| c.usable);
        self.cursor = usable.unwrap_or(0);
    }

    /// Takes choice `i`; false when the battle screen should close.
    fn choose(&mut self, i: usize) -> bool {
        if self.over {
            return false;
        }
        if self.busy() || !self.choices().get(i).is_some_and(|c| c.usable) {
            return true;
        }
        self.cursor = i;
        match (self.menu, i) {
            (Menu::Root, 0) => self.open(Menu::Moves),
            (Menu::Root, 1) => self.open(Menu::Swap),
            (Menu::Root, 2) => self.send(Request::Catch),
            // Practice just closes, which tells the server too.
            (Menu::Root, _) if self.practice => return false,
            (Menu::Root, _) => self.send(Request::Flee),
            (Menu::Moves, _) => self.send(Request::Move { index: VarInt(i as i32) }),
            (Menu::Swap, _) => self.send(Request::Bring { slot: VarInt(i as i32) }),
        }
        true
    }

    /// Whether a submenu is open that can be left.
    fn can_go_back(&self) -> bool {
        !self.over && !self.busy() && self.menu != Menu::Root && !self.must_swap
    }

    /// Back one menu; false to leave. A real battle is only left by fleeing, or
    /// when the server has stopped answering.
    fn back(&mut self) -> bool {
        if self.over || self.sent.is_some_and(|t| t >= PATIENCE) {
            return false;
        }
        if self.busy() || self.must_swap {
            return true;
        }
        if self.menu != Menu::Root {
            self.open(Menu::Root);
            return true;
        }
        self.cursor = 3;
        !self.practice
    }

    fn tick(&mut self) {
        self.age += 1;
        self.me.tick();
        self.foe.tick();
        self.sent = self.sent.map(|t| t + 1);
        self.wait = self.wait.saturating_sub(1);
        if self.wait > 0 {
            return;
        }
        let Some(Step { text, effect }) = self.steps.pop_front() else {
            return;
        };
        self.log.push(text);
        self.wait = STEP;
        match effect {
            Effect::Say => {}
            Effect::Hit { mine: false, health } => self.foe.hit(health),
            Effect::Hit { mine: true, health } => {
                self.me.hit(health);
                self.party[self.slot].health = health;
            }
            Effect::Enter { slot } => {
                let slot = usize::try_from(slot.0).unwrap_or(usize::MAX);
                if let Some(member) = self.party.get(slot) {
                    self.me = Fighter::of(member);
                    self.slot = slot;
                }
            }
            Effect::Turn { turn, uses } => {
                self.turn = turn.0;
                self.uses = uses;
                self.must_swap = false;
                self.wait = 0;
                self.open(Menu::Root);
            }
            Effect::MustSwap => {
                self.must_swap = true;
                self.wait = 0;
                self.open(Menu::Swap);
            }
            Effect::Over => {
                self.over = true;
                self.wait = 0;
                self.cursor = 0;
            }
        }
    }
}

// ---- drawing ----

struct Layout {
    foe: Rect,
    me: Rect,
    log: Rect,
    menu: Rect,
    /// Over the menu: what the pointed-at choice does, and the way back.
    about: Rect,
    back: Rect,
}

impl Layout {
    fn new([width, height]: [f32; 2]) -> Self {
        let w = (width - 12.0).min(360.0);
        let x = ((width - w) / 2.0).floor();
        let y = height - 72.0;
        let log = (w * 0.44).floor();
        Self {
            foe: [x + w - 148.0, 10.0, 148.0, 38.0],
            // Never wider than the log, or it would run into the line over the menu.
            me: [x, y - 43.0, log.min(148.0), 38.0],
            log: [x, y, log, 66.0],
            menu: [x + log + 4.0, y, w - log - 4.0, 66.0],
            about: [x + log + 4.0, y - 19.0, w - log - 64.0, 16.0],
            back: [x + w - 57.0, y - 19.0, 57.0, 16.0],
        }
    }

    /// Two columns, as many rows as it takes.
    fn choice(&self, i: usize, count: usize) -> Rect {
        let [x, y, w, h] = self.menu;
        if count == 1 {
            return [x + 4.0, y + 4.0, w - 8.0, h - 8.0];
        }
        let rows = count.div_ceil(2).max(2) as f32;
        let (cw, ch) = (((w - 11.0) / 2.0).floor(), ((h - 5.0 - 3.0 * rows) / rows).floor());
        let (column, row) = ((i % 2) as f32, (i / 2) as f32);
        [x + 4.0 + column * (cw + 3.0), y + 4.0 + row * (ch + 3.0), cw, ch]
    }
}

fn within(point: [f32; 2], [x, y, w, h]: Rect) -> bool {
    point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
}

/// `text` in lines no wider than `room`.
fn wrapped(draw: &dyn DrawContext, text: &str, room: f32) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let line = lines.last_mut().unwrap();
        let longer = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
        if line.is_empty() || draw.text_width(&longer) <= room {
            *line = longer;
        } else {
            lines.push(word.to_owned());
        }
    }
    lines
}

/// A fighter's card. `mine` has its health in numbers and comes in from the left,
/// the other from the right.
fn card(draw: &mut dyn DrawContext, fighter: &Fighter, rect: Rect, mine: bool) {
    let [x, y, w, h] = rect;
    let yaw = if mine { 25.0 } else { -25.0 };
    let away = (fighter.enter * fighter.enter * 220.0).round();
    let x = if mine { x - away } else { x + away };
    // A hit shakes the card and lights its rim.
    let shake = [0.0, 1.5, 0.0, -1.5][fighter.hurt as usize % 4];
    let x = x + shake;
    let edge = if fighter.hurt > 0 { BAD } else { EDGE };
    panel(draw, [x, y, w, h], 0xE0182030, edge);
    let face = [x + 3.0, y + 3.0, 32.0, h - 6.0];
    block(draw, face, INSET);
    let view = GuiEntityView::new(
        [face[0], face[1], face[0] + face[2], face[1] + face[3]],
        if fighter.max > 0.0 && fighter.kind.starts_with("minecraft:") { 14.0 } else { 24.0 },
        0.0,
        GuiEntityLook::Turned { yaw, pitch: 0.0 },
    );
    if draw.entity(&GuiEntity::kind(&fighter.kind), view).is_err() {
        centred(draw, "?", face, MUTED);
    }
    let (left, room) = (x + 39.0, w - 44.0);
    let level = format!("Lv.{}", fighter.level);
    let level_width = draw.text_width(&level);
    let name = fitted(&*draw, &fighter.name, room - level_width - 4.0);
    draw.text(&name, [left, y + 5.0], WHITE, true);
    draw.text(&level, [left + room - level_width, y + 5.0], ACCENT, true);

    // The colour drops at once; the pale part shows what was just lost.
    let share = |health: f32| (health / fighter.max).clamp(0.0, 1.0);
    let part = share(fighter.health);
    let colour = if part > 0.5 {
        GOOD
    } else if part > 0.2 {
        WARN
    } else {
        BAD
    };
    draw.fill([left, y + 16.0, room, 5.0], 0xFF05080E);
    draw.fill([left, y + 16.0, room * share(fighter.shown), 5.0], 0xFFE9DCC4);
    draw.fill([left, y + 16.0, room * part, 5.0], colour);
    let mut tag = left;
    for kind in fighter.types.split('/') {
        block(draw, [tag, y + 26.0, 10.0, 6.0], type_colour(kind));
        tag += 13.0;
    }
    if mine {
        let hp = format!("{}/{}", fighter.shown.ceil(), fighter.max);
        let right = left + room - draw.text_width(&hp);
        draw.text(&hp, [right, y + 25.0], MUTED, true);
    }
    if let Some((amount, age)) = fighter.popup {
        // Rises beside the card, on its inner side, fading at the end.
        let text = format!("-{}", amount.ceil());
        let part = age / FLOAT;
        let alpha = ((1.0 - part) * 2.0).clamp(0.05, 1.0);
        let left = if mine { x + w + 6.0 } else { x - draw.text_width(&text) * 1.5 - 6.0 };
        let argb = ((alpha * 255.0) as u32) << 24 | 0xFF8A70;
        draw.text_scaled(&text, [left, y + 14.0 - part * 14.0], argb, true, 1.5);
    }
}

/// A row of pips, one a slot: standing, fallen, and the one fighting.
fn pips(draw: &mut dyn DrawContext, b: &Battle, [x, y]: [f32; 2]) {
    for i in 0..SIZE {
        let (colour, tall) = match b.party.get(i) {
            None => (0x80182030, 3.0),
            Some(m) if m.health <= 0.0 => (BAD, 3.0),
            Some(_) if i == b.slot => (ACCENT, 5.0),
            Some(_) => (GOOD, 3.0),
        };
        draw.fill([x + i as f32 * 11.0, y + 5.0 - tall, 9.0, tall], colour);
    }
}

pub fn screen(draw: &mut dyn DrawContext, mouse: [f32; 2]) {
    let mut battle = BATTLE.lock().unwrap();
    let Some(b) = battle.as_mut() else {
        return;
    };
    b.size = draw.size();
    let at = Layout::new(b.size);
    let ticks = draw.game_time_delta_ticks().clamp(0.0, 5.0);
    b.me.animate(ticks);
    b.foe.animate(ticks);
    card(draw, &b.foe, at.foe, false);
    card(draw, &b.me, at.me, true);
    pips(draw, b, [at.me[0] + 1.0, at.me[1] - 8.0]);
    let turn = format!("Giliran {}", b.turn);
    let badge = [at.me[0], 10.0, draw.text_width(&turn) + 12.0, 15.0];
    panel(draw, badge, PANEL, EDGE);
    centred(draw, &turn, badge, WHITE);

    // The newest message bright at the bottom, the ones before it dim above.
    panel(draw, at.log, PANEL, EDGE);
    let [x, y, w, h] = at.log;
    let mut bottom = y + h - 13.0;
    'log: for (age, text) in b.log.iter().rev().enumerate() {
        for line in wrapped(&*draw, text, w - 12.0).iter().rev() {
            if bottom < y + 4.0 {
                break 'log;
            }
            draw.text(line, [x + 6.0, bottom], if age == 0 { WHITE } else { MUTED }, false);
            bottom -= 10.0;
        }
        bottom -= 3.0;
    }

    panel(draw, at.menu, PANEL, EDGE);
    if b.busy() {
        let dots = ".".repeat(1 + (b.age / 6 % 3) as usize);
        centred(draw, &dots, at.menu, MUTED);
        return;
    }
    let choices = b.choices();
    // One thing is lit at a time: what the mouse is on, else where the keys are.
    let pointed = (0..choices.len()).find(|i| within(mouse, at.choice(*i, choices.len())));
    let focus = pointed.unwrap_or(b.cursor);
    if let Some(choice) = choices.get(focus) {
        panel(draw, at.about, PANEL, EDGE);
        let line = fitted(&*draw, &choice.about, at.about[2] - 12.0);
        draw.text(&line, [at.about[0] + 6.0, at.about[1] + 4.0], MUTED, false);
    }
    if b.can_go_back() {
        let hot = within(mouse, at.back);
        panel(draw, at.back, PANEL, if hot { ACCENT } else { EDGE });
        centred(draw, "< Kembali", at.back, if hot { WHITE } else { MUTED });
    }
    for (i, choice) in choices.iter().enumerate() {
        let rect = at.choice(i, choices.len());
        let [cx, cy, cw, ch] = rect;
        let on = choice.usable && i == focus;
        panel(draw, rect, if on { 0xFF2B3A56 } else { INSET }, if on { ACCENT } else { EDGE });
        let colour = if choice.usable { choice.colour } else { EDGE };
        draw.fill([cx + 1.0, cy + 1.0, 3.0, ch - 2.0], colour);
        let words = if choice.usable { WHITE } else { MUTED };
        // Tall buttons put the note below the name; low ones have it alongside.
        let below = ch >= 24.0 && !choice.note.is_empty();
        let note = draw.text_width(&choice.note);
        let room = if below || choice.note.is_empty() { cw - 11.0 } else { cw - 15.0 - note };
        let label = fitted(&*draw, &choice.label, room);
        let middle = (cy + (ch - 8.0) / 2.0).floor();
        let top = if below { cy + 4.0 } else { middle };
        draw.text(&label, [cx + 8.0, top], words, false);
        let spot = if below { [cx + 8.0, cy + 14.0] } else { [cx + cw - note - 4.0, middle] };
        draw.text(&choice.note, spot, MUTED, false);
    }
}

// ---- control ----

pub fn active() -> bool {
    BATTLE.lock().unwrap().is_some()
}

/// Leaves the battle for another screen; the server ends it too.
pub fn stop() {
    if BATTLE.lock().unwrap().take().is_some_and(|b| !b.over) {
        ui::request(Request::Quit);
    }
}

/// What the server says: a battle's beginning, or the next steps of it.
pub fn receive(update: Update) {
    let mut battle = BATTLE.lock().unwrap();
    if let Some(start) = &update.start {
        *battle = Battle::new(ui::party(), start);
        if battle.is_none() {
            ui::request(Request::Quit);
            return;
        }
        OPEN.store(true, Ordering::Relaxed);
    }
    if let Some(b) = battle.as_mut() {
        b.sent = None;
        b.steps.extend(update.steps);
    }
}

pub fn take_open() -> bool {
    OPEN.swap(false, Ordering::Relaxed)
}

/// A client tick; `open` says whether our screen is still up.
pub fn tick(open: bool) {
    let mut battle = BATTLE.lock().unwrap();
    if let Some(b) = battle.as_mut() {
        b.tick();
        // Closed by something else, such as dying. The first ticks are for opening.
        if !open && b.age > 5 {
            if !b.over {
                ui::request(Request::Quit);
            }
            *battle = None;
        }
    }
}

/// True when the screen should close.
pub fn pressed(mouse: [f32; 2], button: i32) -> bool {
    let mut battle = BATTLE.lock().unwrap();
    let Some(b) = battle.as_mut().filter(|_| button == 0) else {
        return false;
    };
    let count = b.choices().len();
    let at = Layout::new(b.size);
    if b.can_go_back() && within(mouse, at.back) {
        b.back();
        return false;
    }
    let hit = (0..count).find(|i| within(mouse, at.choice(*i, count)));
    hit.is_some_and(|i| !b.choose(i))
}

/// True when the screen should close.
pub fn key(key: &str) -> bool {
    let mut battle = BATTLE.lock().unwrap();
    let Some(b) = battle.as_mut() else {
        return false;
    };
    let count = b.choices().len();
    let to = match key {
        "key.keyboard.left" | "key.keyboard.a" => b.cursor.checked_sub(1),
        "key.keyboard.right" | "key.keyboard.d" => Some(b.cursor + 1),
        "key.keyboard.up" | "key.keyboard.w" => b.cursor.checked_sub(2),
        "key.keyboard.down" | "key.keyboard.s" => Some(b.cursor + 2),
        "key.keyboard.enter" | "key.keyboard.keypad.enter" | "key.keyboard.space" => {
            return !b.choose(b.cursor);
        }
        "key.keyboard.escape" | "key.keyboard.backspace" => return !b.back(),
        _ => None,
    };
    if let Some(to) = to.filter(|to| *to < count) {
        b.cursor = to;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{dump, member, middle};

    fn with<T>(f: impl FnOnce(&mut Battle) -> T) -> T {
        f(BATTLE.lock().unwrap().as_mut().unwrap())
    }

    fn settle() {
        for _ in 0..500 {
            tick(true);
        }
        assert!(!with(|b| b.busy()));
    }

    /// Nothing overlaps or leaves the screen at the smallest and larger GUI sizes.
    #[test]
    fn the_layout_fits() {
        for size in [[320.0, 240.0], [427.0, 240.0], [640.0, 360.0], [960.0, 540.0]] {
            let at = Layout::new(size);
            let boxes = [at.foe, at.me, at.log, at.menu, at.about, at.back];
            for (i, [x, y, w, h]) in boxes.into_iter().enumerate() {
                assert!(x >= 0.0 && y >= 0.0 && x + w <= size[0] && y + h <= size[1]);
                for [x2, y2, w2, h2] in &boxes[i + 1..] {
                    let apart = x + w <= *x2 || x2 + w2 <= x || y + h <= *y2 || y2 + h2 <= y;
                    assert!(apart, "{i} overlaps at {size:?}");
                }
            }
        }
    }

    fn begin(practice: bool, party: &[Member], slot: usize) {
        ui::set_party(party.to_vec());
        ui::take_requests();
        let start = Start {
            slot: VarInt(slot as i32),
            practice,
            kind: "minecraft:armor_stand".into(),
            name: "Lawan Uji".into(),
            types: "Normal".into(),
            level: VarInt(9),
            health: 40.0,
            max: 40.0,
        };
        receive(Update { start: Some(start), steps: vec![say("Mulai!"), turn(1, 30)] });
        assert!(take_open() && !take_open());
        settle();
    }

    fn step(text: &str, effect: Effect) -> Step {
        Step { text: text.into(), effect }
    }
    fn say(text: &str) -> Step {
        step(text, Effect::Say)
    }
    fn turn(turn: i32, first: i32) -> Step {
        let uses = [first, 15, 8, 3].map(VarInt).to_vec();
        step("Apa yang dilakukan Lumo?", Effect::Turn { turn: VarInt(turn), uses })
    }
    fn answer(steps: Vec<Step>) {
        receive(Update { start: None, steps });
    }

    /// One test: the state is shared. `ui`'s is too, so its lock comes first.
    #[test]
    fn plays_what_the_server_says() {
        let _alone = crate::ui::tests::ALONE.lock().unwrap();
        let party =
            [member(0, 12, 0.0, 0, ""), member(0, 9, 0.4, 0, ""), member(0, 15, 1.0, 0, "")];
        begin(false, &party, 1);
        dump("battle_root", |c| screen(c, [0.0, 0.0]));

        // Menus: Escape and the button go back, and never out of a real battle.
        let at = Layout::new([427.0, 240.0]);
        assert!(!key("key.keyboard.enter"));
        assert_eq!(with(|b| b.menu), Menu::Moves);
        dump("battle_moves", |c| screen(c, [0.0, 0.0]));
        assert!(!key("key.keyboard.escape"));
        assert_eq!(with(|b| b.menu), Menu::Root);
        key("key.keyboard.enter");
        assert!(!pressed(middle(at.back), 0));
        assert_eq!(with(|b| b.menu), Menu::Root);
        assert!(!key("key.keyboard.escape"), "only fleeing leaves");
        assert!(ui::take_requests().is_empty());

        // One choice goes out once, and the menu waits for the answer.
        pressed(middle(at.choice(0, 4)), 0);
        pressed(middle(at.choice(1, 4)), 0);
        pressed(middle(at.choice(1, 4)), 0);
        assert_eq!(ui::take_requests(), [Request::Move { index: VarInt(1) }]);
        tick(true);
        assert!(with(|b| b.busy()));
        answer(vec![
            step("Lumo memakai Sengatan Kilat!", Effect::Hit { mine: false, health: 24.0 }),
            step("Lawan Uji memakai Hantam!", Effect::Hit { mine: true, health: 0.0 }),
            say("Lumo pingsan!"),
            step("Siapa yang maju?", Effect::MustSwap),
        ]);
        for _ in 0..8 {
            tick(true);
        }
        dump("battle_hit", |c| screen(c, [0.0, 0.0]));
        settle();
        assert_eq!(with(|b| (b.foe.health, b.foe.shown, b.party[1].health)), (24.0, 24.0, 0.0));

        // A fall forces a swap that can't be backed out of.
        assert!(!key("key.keyboard.escape"));
        assert_eq!(with(|b| b.menu), Menu::Swap);
        dump("battle_swap", |c| screen(c, [0.0, 0.0]));
        key("key.keyboard.enter");
        assert_eq!(ui::take_requests(), [Request::Bring { slot: VarInt(2) }]);
        answer(vec![step("Maju, Lumo!", Effect::Enter { slot: VarInt(2) }), turn(2, 0)]);
        settle();
        assert_eq!(with(|b| (b.slot, b.me.level, b.turn, b.must_swap)), (2, 15, 2, false));
        key("key.keyboard.enter");
        assert_eq!(with(|b| b.cursor), 1, "a move with no uses is passed over");
        key("key.keyboard.escape");

        // No answer: after a while the player may choose again, or leave.
        key("key.keyboard.right");
        key("key.keyboard.down");
        key("key.keyboard.enter");
        assert_eq!(ui::take_requests(), [Request::Flee]);
        for _ in 0..PATIENCE {
            tick(true);
        }
        assert!(!with(|b| b.busy()));
        answer(vec![step("Kamu menang!", Effect::Over)]);
        settle();
        dump("battle_over", |c| screen(c, [0.0, 0.0]));
        assert!(key("key.keyboard.enter"), "and it closes");
        tick(false);
        assert!(!active() && ui::take_requests().is_empty());

        // Practice can be walked out of; the server hears of it.
        begin(true, &party, 1);
        assert!(key("key.keyboard.escape"));
        tick(false);
        assert!(!active());
        assert_eq!(ui::take_requests(), [Request::Quit]);
    }
}
