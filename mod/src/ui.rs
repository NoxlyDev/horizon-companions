//! Client side: the party bar on the HUD, the summary screen and their input. It
//! only reads the synced party; every change is a `Request` the server decides on.
//! The look is this mod's own: everything is drawn from shapes, no GUI textures.

use std::sync::Mutex;

use mod_api::{
    ClientHost, DrawContext, GuiEntity, GuiEntityLook, GuiEntityView, Holder, PayloadCodec, VarInt,
};

use crate::{bout, data};
use crate::party::{Member, NAME_MAX, PARTY, Party, SIZE};

pub const SCREEN: &str = "companions";

/// What the client asks of the server.
#[derive(PayloadCodec, Debug, PartialEq)]
pub enum Request {
    Toggle { slot: VarInt },
    Swap { a: VarInt, b: VarInt },
    Rename { slot: VarInt, name: String },
    /// A battle with this creature first.
    Fight { slot: VarInt },
    Move { index: VarInt },
    Bring { slot: VarInt },
    Catch,
    Flee,
    /// The battle screen went away.
    Quit,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Info,
    Stats,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    Model,
    Slot(usize),
}

struct State {
    /// The party as of the last client tick: drawing hooks can't read attachments.
    party: Party,
    selected: usize,
    hidden: bool,
    size: [f32; 2],
    tab: Tab,
    yaw: f32,
    drag: Option<Drag>,
    /// The name being typed, while renaming.
    typing: Option<String>,
    close: bool,
    requests: Vec<Request>,
    /// How far each HUD slot has slid open, 0 to 1.
    open: [f32; SIZE],
}

static STATE: Mutex<State> = Mutex::new(State {
    party: Vec::new(),
    selected: 0,
    hidden: false,
    size: [0.0; 2],
    tab: Tab::Info,
    yaw: 25.0,
    drag: None,
    typing: None,
    close: false,
    requests: Vec::new(),
    open: [0.0; SIZE],
});

pub type Rect = [f32; 4];

pub const WHITE: u32 = 0xFFF4F6FA;
pub const MUTED: u32 = 0xFF9AA6B8;
pub const PANEL: u32 = 0xF0182030;
pub const INSET: u32 = 0xFF0F1522;
pub const EDGE: u32 = 0xFF34435C;
pub const ACCENT: u32 = 0xFFF2A93B;
pub const GOOD: u32 = 0xFF4CC46A;
pub const WARN: u32 = 0xFFE8C030;
pub const BAD: u32 = 0xFFDB4B3C;

// ---- state ----

/// Copies the synced party; run every client tick.
pub fn refresh(host: &mut dyn ClientHost) {
    let party = host
        .local_player()
        .and_then(|p| PARTY.key().get_existing(host.attachments(), Holder::Player(p.uuid())).ok())
        .flatten()
        .unwrap_or_default();
    set_party(party);
}

pub fn set_party(party: Party) {
    let mut s = STATE.lock().unwrap();
    s.selected = s.selected.min(party.len().saturating_sub(1));
    s.party = party;
}

pub fn select(down: bool) {
    let mut s = STATE.lock().unwrap();
    step(&mut s, down);
}

fn step(s: &mut State, down: bool) {
    let size = s.party.len();
    if size > 0 {
        s.selected = (s.selected + if down { 1 } else { size - 1 }) % size;
        s.typing = None;
    }
}

pub fn toggle_hidden() {
    let mut s = STATE.lock().unwrap();
    s.hidden = !s.hidden;
}

/// Asks to send out or call back the selected creature.
pub fn send_selected() {
    ask_toggle(&mut STATE.lock().unwrap());
}

fn ask_toggle(s: &mut State) {
    if s.selected < s.party.len() {
        let slot = VarInt(s.selected as i32);
        s.requests.push(Request::Toggle { slot });
    }
}

pub fn party() -> Party {
    STATE.lock().unwrap().party.clone()
}

pub fn selected() -> usize {
    STATE.lock().unwrap().selected
}

pub fn request(request: Request) {
    STATE.lock().unwrap().requests.push(request);
}

pub fn close() {
    STATE.lock().unwrap().close = true;
}

/// A fresh screen: nothing half-dragged or half-typed from the last time.
pub fn opened() {
    let mut s = STATE.lock().unwrap();
    s.drag = None;
    s.typing = None;
    s.close = false;
    s.yaw = 25.0;
}

pub fn take_requests() -> Vec<Request> {
    std::mem::take(&mut STATE.lock().unwrap().requests)
}

pub fn take_close() -> bool {
    std::mem::take(&mut STATE.lock().unwrap().close)
}

// ---- drawing helpers ----

/// A filled box with its corners nipped off.
pub fn block(draw: &mut dyn DrawContext, [x, y, w, h]: Rect, colour: u32) {
    draw.fill([x + 1.0, y, w - 2.0, 1.0], colour);
    draw.fill([x, y + 1.0, w, h - 2.0], colour);
    draw.fill([x + 1.0, y + h - 1.0, w - 2.0, 1.0], colour);
}

pub fn panel(draw: &mut dyn DrawContext, [x, y, w, h]: Rect, fill: u32, edge: u32) {
    // Only the rim, so the edge doesn't show through a see-through fill.
    draw.fill([x + 1.0, y, w - 2.0, 1.0], edge);
    draw.fill([x + 1.0, y + h - 1.0, w - 2.0, 1.0], edge);
    draw.fill([x, y + 1.0, 1.0, h - 2.0], edge);
    draw.fill([x + w - 1.0, y + 1.0, 1.0, h - 2.0], edge);
    draw.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], fill);
}

pub fn centred(draw: &mut dyn DrawContext, text: &str, [x, y, w, h]: Rect, colour: u32) {
    let left = (x + (w - draw.text_width(text)) / 2.0).floor();
    draw.text(text, [left, (y + (h - 8.0) / 2.0).floor()], colour, false);
}

/// `text`, cut with dots when wider than `room`.
pub fn fitted(draw: &dyn DrawContext, text: &str, room: f32) -> String {
    if draw.text_width(text) <= room {
        return text.to_owned();
    }
    let mut cut = text.to_owned();
    while cut.pop().is_some() {
        if draw.text_width(&format!("{cut}...")) <= room {
            break;
        }
    }
    format!("{cut}...")
}

fn health_bar(draw: &mut dyn DrawContext, member: &Member, at: [f32; 2], width: f32) {
    let part = (member.health / member.max_hp()).clamp(0.0, 1.0);
    let colour = if part > 0.5 {
        GOOD
    } else if part > 0.2 {
        WARN
    } else {
        BAD
    };
    draw.fill([at[0], at[1], width, 3.0], 0xFF05080E);
    // Something alive always shows a sliver.
    let filled = if part > 0.0 { (width * part).max(1.0) } else { 0.0 };
    draw.fill([at[0], at[1], filled, 3.0], colour);
}

/// The creature itself, as its own renderer draws it in the world.
fn portrait(draw: &mut dyn DrawContext, member: &Member, [x, y, w, h]: Rect, size: f32, yaw: f32) {
    let look = GuiEntityLook::Turned { yaw, pitch: 0.0 };
    let view = GuiEntityView::new([x, y, x + w, y + h], size, 0.0, look);
    let kind = GuiEntity::kind(member.species().id);
    if draw.entity(&kind, view).is_err() {
        centred(draw, "?", [x, y, w, h], MUTED);
    }
}

pub fn type_colour(name: &str) -> u32 {
    match name {
        "Grass" => 0xFF4C9A4A,
        "Fire" => 0xFFD0632C,
        "Water" => 0xFF3F7FC8,
        "Poison" => 0xFF8A4FA8,
        "Electric" => 0xFFB8921C,
        "Ice" => 0xFF4FA5B0,
        "Fighting" => 0xFFA84438,
        "Ground" => 0xFF9A7B42,
        "Flying" => 0xFF6C86C4,
        "Psychic" => 0xFFC04F80,
        "Bug" => 0xFF7F9230,
        "Rock" => 0xFF857A50,
        "Ghost" => 0xFF5F5490,
        "Dragon" => 0xFF5558C0,
        "Dark" => 0xFF554B48,
        "Steel" => 0xFF6E8794,
        "Fairy" => 0xFFC070A8,
        _ => 0xFF737A80,
    }
}

fn status(member: &Member) -> (&'static str, u32) {
    if member.health <= 0.0 {
        ("Pingsan", BAD)
    } else if member.out != 0 {
        ("Di luar", GOOD)
    } else {
        ("Di bola", MUTED)
    }
}

// ---- HUD ----

const HUD_STEP: f32 = 27.0;
const HUD_SHUT: f32 = 30.0;
const HUD_OPEN: f32 = 112.0;

/// The party down the left edge: a portrait and health for each, the selected one
/// slid open with its name, level and health in numbers.
pub fn hud(draw: &mut dyn DrawContext) {
    let mut s = STATE.lock().unwrap();
    if s.hidden || s.party.is_empty() {
        return;
    }
    let ease = 1.0 - (-0.7 * draw.game_time_delta_ticks().clamp(0.0, 5.0)).exp();
    let [_, height] = draw.size();
    let top = ((height - HUD_STEP * SIZE as f32) / 2.0).floor().max(2.0);
    for i in 0..SIZE {
        let y = top + i as f32 * HUD_STEP;
        let selected = i == s.selected;
        let target = if selected { 1.0 } else { 0.0 };
        s.open[i] += (target - s.open[i]) * ease;
        let Some(member) = s.party.get(i) else {
            block(draw, [0.0, y + 9.0, 5.0, 7.0], 0x70182030);
            continue;
        };
        let width = (HUD_SHUT + (HUD_OPEN - HUD_SHUT) * s.open[i]).round();
        let edge = if selected { ACCENT } else { EDGE };
        panel(draw, [-2.0, y, width + 2.0, 25.0], 0xC8182030, edge);
        portrait(draw, member, [2.0, y + 2.0, 24.0, 18.0], 17.0, 25.0);
        if member.health <= 0.0 {
            draw.fill([1.0, y + 1.0, 27.0, 23.0], 0xA0401010);
        }
        health_bar(draw, member, [3.0, y + 20.0], 22.0);
        if member.out != 0 {
            block(draw, [22.0, y + 2.0, 5.0, 5.0], GOOD);
        }
        // The words wait for the panel to be there, and never spill out of it.
        if s.open[i] > 0.3 && draw.push_clip([0.0, y, width - 1.0, 25.0]).is_ok() {
            let level = format!("Lv.{}", member.level);
            let name = fitted(&*draw, member.name(), HUD_OPEN - 36.0);
            draw.text(&name, [31.0, y + 4.0], WHITE, true);
            draw.text(&level, [31.0, y + 14.0], ACCENT, true);
            let hp = format!("{}/{}", member.health.ceil(), member.max_hp());
            let right = HUD_OPEN - 5.0 - draw.text_width(&hp);
            draw.text(&hp, [right, y + 14.0], MUTED, true);
            let _ = draw.pop_clip();
        }
    }
}

// ---- summary screen ----

const WIDTH: f32 = 316.0;
const HEIGHT: f32 = 186.0;

/// What is under a point of the screen.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Spot {
    Slot(usize),
    Tab(Tab),
    Model,
    Name,
    Send,
    Close,
}

/// Every place of the screen, from its size: drawing and clicks share it.
struct Layout {
    all: Rect,
    model: Rect,
    name: Rect,
    send: Rect,
    page: Rect,
    close: Rect,
}

impl Layout {
    fn new([width, height]: [f32; 2]) -> Self {
        let x = ((width - WIDTH) / 2.0).floor();
        let y = ((height - HEIGHT) / 2.0).floor();
        Self {
            all: [x, y, WIDTH, HEIGHT],
            model: [x + 6.0, y + 24.0, 100.0, 86.0],
            name: [x + 6.0, y + 113.0, 100.0, 14.0],
            send: [x + 6.0, y + 152.0, 100.0, 16.0],
            page: [x + 110.0, y + 24.0, 116.0, 144.0],
            close: [x + WIDTH - 18.0, y + 4.0, 13.0, 13.0],
        }
    }
    fn tab(&self, tab: Tab) -> Rect {
        let [x, y, ..] = self.all;
        let i = if tab == Tab::Info { 0.0 } else { 1.0 };
        [x + 110.0 + i * 59.0, y + 5.0, 57.0, 15.0]
    }
    fn slot(&self, i: usize) -> Rect {
        let [x, y, ..] = self.all;
        [x + 230.0, y + 24.0 + i as f32 * 24.0, 80.0, 23.0]
    }
    fn at(&self, point: [f32; 2]) -> Option<Spot> {
        let within = |[x, y, w, h]: Rect| {
            point[0] >= x && point[0] < x + w && point[1] >= y && point[1] < y + h
        };
        if let Some(i) = (0..SIZE).find(|i| within(self.slot(*i))) {
            return Some(Spot::Slot(i));
        }
        [
            (self.close, Spot::Close),
            (self.tab(Tab::Info), Spot::Tab(Tab::Info)),
            (self.tab(Tab::Stats), Spot::Tab(Tab::Stats)),
            (self.model, Spot::Model),
            (self.name, Spot::Name),
            (self.send, Spot::Send),
        ]
        .into_iter()
        .find(|(rect, _)| within(*rect))
        .map(|(_, spot)| spot)
    }
}

pub fn screen(draw: &mut dyn DrawContext, mouse: [f32; 2]) {
    let mut s = STATE.lock().unwrap();
    s.size = draw.size();
    let s = &*s;
    let at = Layout::new(s.size);
    let over = at.at(mouse);
    draw.fill([0.0, 0.0, s.size[0], s.size[1]], 0x90060A12);
    panel(draw, at.all, PANEL, EDGE);
    let [x, y, ..] = at.all;
    draw.fill([x + 1.0, y + 1.0, WIDTH - 2.0, 1.0], ACCENT);
    draw.text("Party", [x + 8.0, y + 8.0], WHITE, true);
    let count = format!("{}/{SIZE}", s.party.len());
    draw.text(&count, [x + 42.0, y + 8.0], MUTED, true);
    centred(draw, "x", at.close, if over == Some(Spot::Close) { BAD } else { MUTED });
    for (tab, label) in [(Tab::Info, "Info"), (Tab::Stats, "Stat")] {
        let on = s.tab == tab;
        let hot = over == Some(Spot::Tab(tab));
        block(draw, at.tab(tab), if on { EDGE } else { INSET });
        centred(draw, label, at.tab(tab), if on || hot { WHITE } else { MUTED });
        if on {
            let [tx, ty, tw, th] = at.tab(tab);
            draw.fill([tx, ty + th - 1.0, tw, 1.0], ACCENT);
        }
    }

    panel(draw, at.model, INSET, EDGE);
    panel(draw, at.page, INSET, EDGE);
    if let Some(member) = s.party.get(s.selected) {
        left_column(draw, s, member, &at, over);
        match s.tab {
            Tab::Info => info_page(draw, member, at.page),
            Tab::Stats => stats_page(draw, member, at.page),
        }
    } else {
        centred(draw, "Party kosong", at.model, MUTED);
        let [px, py, pw, _] = at.page;
        for (i, line) in ["Lempar lentera", "untuk menangkap."].iter().enumerate() {
            centred(draw, line, [px, py + 56.0 + i as f32 * 12.0, pw, 10.0], MUTED);
        }
    }

    let dragged = match s.drag {
        Some(Drag::Slot(i)) => Some(i),
        _ => None,
    };
    for i in 0..SIZE {
        let hot = over == Some(Spot::Slot(i));
        slot(draw, s, i, at.slot(i), hot, dragged == Some(i));
    }
    let hint = if s.typing.is_some() {
        "Enter simpan  -  Esc batal"
    } else {
        "Geser slot = tukar  -  R kirim  -  Esc tutup"
    };
    centred(draw, hint, [x, y + 171.0, WIDTH, 11.0], MUTED);
    // The carried slot goes last, over everything.
    if let Some(member) = dragged.and_then(|i| s.party.get(i)) {
        let ghost = [mouse[0] - 12.0, mouse[1] - 11.0, 24.0, 22.0];
        panel(draw, ghost, PANEL, ACCENT);
        portrait(draw, member, [ghost[0] + 1.0, ghost[1] + 1.0, 22.0, 20.0], 17.0, 25.0);
    }
}

fn left_column(
    draw: &mut dyn DrawContext,
    s: &State,
    member: &Member,
    at: &Layout,
    over: Option<Spot>,
) {
    let [mx, my, mw, mh] = at.model;
    portrait(draw, member, [mx + 2.0, my + 2.0, mw - 4.0, mh - 4.0], 58.0, s.yaw);
    let (word, colour) = status(member);
    draw.text(word, [mx + 4.0, my + 4.0], colour, true);

    let [nx, ny, nw, nh] = at.name;
    if let Some(typed) = &s.typing {
        panel(draw, at.name, INSET, ACCENT);
        draw.text(&format!("{typed}_"), [nx + 4.0, ny + 3.0], WHITE, false);
    } else {
        let hot = over == Some(Spot::Name);
        if hot {
            panel(draw, at.name, INSET, EDGE);
        }
        let label = if hot { "ubah".to_owned() } else { format!("Lv.{}", member.level) };
        let right = draw.text_width(&label);
        let name = fitted(&*draw, member.name(), nw - right - 12.0);
        draw.text(&name, [nx + 4.0, ny + 3.0], WHITE, true);
        draw.text(&label, [nx + nw - right - 4.0, ny + 3.0], ACCENT, true);
    }

    let mut left = nx;
    for name in member.species().types.split('/') {
        let width = draw.text_width(name) + 8.0;
        block(draw, [left, ny + nh + 2.0, width, 11.0], type_colour(name));
        centred(draw, name, [left, ny + nh + 2.0, width, 12.0], WHITE);
        left += width + 3.0;
    }
    health_bar(draw, member, [nx, ny + nh + 17.0], nw);

    let label = if member.out != 0 { "Panggil" } else { "Kirim" };
    let usable = member.out != 0 || member.health > 0.0;
    let hot = over == Some(Spot::Send) && usable;
    let fill = if hot { 0xFF465A7C } else { EDGE };
    panel(draw, at.send, fill, if hot { ACCENT } else { INSET });
    centred(draw, label, at.send, if usable { WHITE } else { MUTED });
}

fn info_page(draw: &mut dyn DrawContext, member: &Member, [x, y, w, _]: Rect) {
    let rows = [
        ("Spesies", member.species().name.to_owned()),
        ("Tipe", member.species().types.to_owned()),
        ("Level", member.level.to_string()),
        ("HP", format!("{}/{}", member.health.ceil(), member.max_hp())),
        ("Status", status(member).0.to_owned()),
        ("XP", format!("{}/{}", member.xp, bout::xp_needed(member.level))),
    ];
    for (i, (label, value)) in rows.iter().enumerate() {
        let top = y + 6.0 + i as f32 * 22.0;
        draw.text(label, [x + 6.0, top], MUTED, false);
        let value = fitted(&*draw, value, w - 12.0);
        draw.text(&value, [x + 6.0, top + 9.0], WHITE, false);
        if i + 1 < rows.len() {
            draw.fill([x + 6.0, top + 19.0, w - 12.0, 1.0], 0xFF1E293B);
        }
    }
}

/// The six stats as a hexagon of the species' strengths, with this one's values.
fn stats_page(draw: &mut dyn DrawContext, member: &Member, [x, y, w, _]: Rect) {
    // Round the clock from the top; the numbers index `Species::base`.
    const ROUND: [(&str, usize); 6] =
        [("HP", 0), ("Atk", 1), ("Def", 2), ("Spe", 5), ("SpD", 4), ("SpA", 3)];
    let species = member.species();
    let (cx, cy, radius) = (x + w / 2.0, y + 70.0, 34.0);
    let point = |i: usize, r: f32| {
        let angle = std::f32::consts::FRAC_PI_3 * (i % 6) as f32;
        [cx + r * angle.sin(), cy - r * angle.cos()]
    };
    let mut hexagon = |r: &dyn Fn(usize) -> f32, colour: u32| {
        for i in 0..6 {
            let (a, b) = (point(i, r(i)), point(i + 1, r((i + 1) % 6)));
            let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            draw.quad([[cx, cy], a, middle, b], colour);
        }
    };
    hexagon(&|_| radius, EDGE);
    hexagon(&|_| radius - 1.0, 0xFF182234);
    hexagon(&|_| radius / 2.0, 0xFF202D44);
    let reach = |i: usize| (species.base[ROUND[i].1] as f32 / 120.0).clamp(0.08, 1.0);
    hexagon(&|i| radius * reach(i), 0xD0F2A93B);
    for (i, (label, index)) in ROUND.iter().enumerate() {
        let [px, py] = point(i, radius + 13.0);
        // The side labels sit further out: words are wider than they are tall.
        let push = [0.0, 5.0, 5.0, 0.0, -5.0, -5.0][i];
        let value = data::stat(species, *index, member.level).to_string();
        let spot = [px + push - 15.0, py - 10.0, 30.0, 10.0];
        centred(draw, label, spot, MUTED);
        centred(draw, &value, [spot[0], spot[1] + 9.0, 30.0, 10.0], WHITE);
    }
    let total: i32 = species.base.iter().sum();
    centred(draw, &format!("Total dasar {total}"), [x, y + 130.0, w, 10.0], MUTED);
}

fn slot(draw: &mut dyn DrawContext, s: &State, i: usize, rect: Rect, hot: bool, carried: bool) {
    let [x, y, w, h] = rect;
    let Some(member) = s.party.get(i) else {
        panel(draw, rect, 0x60101826, 0x6034435C);
        centred(draw, "-", rect, EDGE);
        return;
    };
    let edge = if i == s.selected || (hot && matches!(s.drag, Some(Drag::Slot(_)))) {
        ACCENT
    } else if hot {
        MUTED
    } else {
        EDGE
    };
    panel(draw, rect, if hot { 0xFF24314A } else { INSET }, edge);
    if carried {
        return;
    }
    portrait(draw, member, [x + 2.0, y + 2.0, 20.0, h - 4.0], 15.0, 25.0);
    let name = fitted(&*draw, member.name(), w - 27.0);
    draw.text(&name, [x + 24.0, y + 3.0], WHITE, false);
    let colour = if member.health <= 0.0 { BAD } else { MUTED };
    draw.text(&member.level.to_string(), [x + 24.0, y + 12.0], colour, false);
    health_bar(draw, member, [x + 40.0, y + 14.0], w - 45.0);
    if member.out != 0 {
        block(draw, [x + 2.0, y + 2.0, 4.0, 4.0], GOOD);
    }
}

// ---- screen input ----

pub fn pressed(mouse: [f32; 2], button: i32) {
    if button != 0 {
        return;
    }
    let mut s = STATE.lock().unwrap();
    let spot = Layout::new(s.size).at(mouse);
    if spot != Some(Spot::Name) {
        finish_rename(&mut s);
    }
    match spot {
        Some(Spot::Slot(i)) if i < s.party.len() => {
            s.selected = i;
            s.drag = Some(Drag::Slot(i));
        }
        Some(Spot::Tab(tab)) => s.tab = tab,
        Some(Spot::Model) => s.drag = Some(Drag::Model),
        Some(Spot::Name) if s.typing.is_none() => {
            s.typing = s.party.get(s.selected).map(|m| m.name().to_owned());
        }
        Some(Spot::Send) => ask_toggle(&mut s),
        Some(Spot::Close) => s.close = true,
        _ => {}
    }
}

pub fn dragged(delta: [f32; 2]) {
    let mut s = STATE.lock().unwrap();
    if s.drag == Some(Drag::Model) {
        s.yaw = (s.yaw + delta[0] * 2.0).rem_euclid(360.0);
    }
}

pub fn released(mouse: [f32; 2]) {
    let mut s = STATE.lock().unwrap();
    let Some(Drag::Slot(a)) = s.drag.take() else {
        return;
    };
    if let Some(Spot::Slot(b)) = Layout::new(s.size).at(mouse) {
        if a != b && a < s.party.len() && b < s.party.len() {
            let (a, b) = (VarInt(a as i32), VarInt(b as i32));
            s.requests.push(Request::Swap { a, b });
            s.selected = b.0 as usize;
        }
    }
}

pub fn scrolled(amount: f64) {
    if amount != 0.0 {
        select(amount < 0.0);
    }
}

fn finish_rename(s: &mut State) {
    if let Some(name) = s.typing.take() {
        let changed = s.party.get(s.selected).is_some_and(|m| m.name() != name);
        if changed {
            let slot = VarInt(s.selected as i32);
            s.requests.push(Request::Rename { slot, name });
        }
    }
}

/// True when the key was ours.
pub fn key(key: &str) -> bool {
    let mut s = STATE.lock().unwrap();
    if s.typing.is_some() {
        match key {
            "key.keyboard.enter" | "key.keyboard.keypad.enter" => finish_rename(&mut s),
            "key.keyboard.escape" => s.typing = None,
            "key.keyboard.backspace" => {
                if let Some(typed) = &mut s.typing {
                    typed.pop();
                }
            }
            _ => {}
        }
        return true;
    }
    match key {
        "key.keyboard.up" => step(&mut s, false),
        "key.keyboard.down" => step(&mut s, true),
        "key.keyboard.left" => s.tab = Tab::Info,
        "key.keyboard.right" => s.tab = Tab::Stats,
        "key.keyboard.r" | "key.keyboard.enter" | "key.keyboard.keypad.enter" => {
            ask_toggle(&mut s);
        }
        "key.keyboard.m" => s.close = true,
        _ => return false,
    }
    true
}

pub fn typed(c: char) -> bool {
    let mut s = STATE.lock().unwrap();
    let Some(typed) = &mut s.typing else {
        return false;
    };
    if !c.is_control() && c != '\u{a7}' && typed.chars().count() < NAME_MAX {
        typed.push(c);
    }
    true
}

#[cfg(test)]
pub mod tests;
