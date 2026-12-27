//! The rules of a battle, with no game in them: who acts, what it does, and the
//! steps a client plays back. The server runs one `Bout` a battle (`duel.rs`).
//! The rules are this mod's own.

use mod_api::{PayloadCodec, VarInt};

use crate::data::{self, Species};

pub const MAX_LEVEL: i32 = 100;

#[derive(Clone, Copy)]
pub struct Move {
    pub name: &'static str,
    pub kind: &'static str,
    pub power: i32,
    /// Uses in one battle.
    pub most: i32,
    /// Chance to land, in percent.
    pub hit: i32,
}

/// The move that goes with each element.
const OWN: [(&str, &str); 17] = [
    ("Grass", "Cambuk Sulur"),
    ("Fire", "Semburan Bara"),
    ("Water", "Pancuran Deras"),
    ("Electric", "Sengatan Kilat"),
    ("Ice", "Hujan Es Tajam"),
    ("Fighting", "Tinju Beruntun"),
    ("Poison", "Uap Beracun"),
    ("Ground", "Gulungan Tanah"),
    ("Flying", "Sayatan Angin"),
    ("Psychic", "Tekanan Batin"),
    ("Bug", "Gigitan Kawanan"),
    ("Rock", "Lemparan Batu"),
    ("Ghost", "Bisikan Kelam"),
    ("Dragon", "Napas Naga"),
    ("Dark", "Sergapan Malam"),
    ("Steel", "Hantaman Baja"),
    ("Fairy", "Debu Cahaya"),
];

/// Which elements each is strong against. The reverse is weak.
const STRONG: [(&str, &[&str]); 17] = [
    ("Grass", &["Water", "Ground"]),
    ("Fire", &["Grass", "Ice"]),
    ("Water", &["Fire", "Rock"]),
    ("Electric", &["Water", "Steel"]),
    ("Ice", &["Flying", "Dragon"]),
    ("Fighting", &["Ice", "Dark"]),
    ("Poison", &["Fairy", "Bug"]),
    ("Ground", &["Electric", "Poison"]),
    ("Flying", &["Fighting", "Grass"]),
    ("Psychic", &["Fighting", "Poison"]),
    ("Bug", &["Psychic", "Grass"]),
    ("Rock", &["Bug", "Fire"]),
    ("Ghost", &["Psychic", "Normal"]),
    ("Dragon", &["Fairy", "Electric"]),
    ("Dark", &["Ghost", "Dragon"]),
    ("Steel", &["Rock", "Ghost"]),
    ("Fairy", &["Dark", "Steel"]),
];

/// Three plain moves and the one of the creature's first element.
pub fn moves(types: &str) -> [Move; 4] {
    let first = types.split('/').next().unwrap_or_default();
    let own = OWN.iter().find(|(kind, _)| *kind == first).unwrap_or(&("Normal", "Tenaga Dalam"));
    let make = |name, kind, power, most, hit| Move { name, kind, power, most, hit };
    [
        make("Hantam", "Normal", 8, 30, 100),
        make(own.1, own.0, 11, 15, 95),
        make("Seruduk", "Normal", 14, 8, 85),
        make("Pamungkas", "Normal", 20, 3, 70),
    ]
}

/// How well an element does against a creature's: 1 is plain.
pub fn effect(kind: &str, against: &str) -> f32 {
    let beats = |a: &str, b: &str| STRONG.iter().any(|(k, list)| *k == a && list.contains(&b));
    against
        .split('/')
        .map(|other| match (beats(kind, other), beats(other, kind)) {
            (true, false) => 1.5,
            (false, true) => 0.7,
            _ => 1.0,
        })
        .product()
}

/// Experience from this level to the next.
pub fn xp_needed(level: i32) -> i32 {
    20 + level * level * 2
}

/// The chance to catch a creature: better the more it is hurt, worse with level.
pub fn catch_chance(health: f32, max: f32, level: i32) -> f32 {
    let hurt = 1.0 - (health / max.max(1.0)).clamp(0.0, 1.0);
    (0.25 + 0.7 * hurt - 0.004 * level as f32).clamp(0.05, 0.95)
}

/// A small generator (xorshift): the rules must not reach for the system's.
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Self {
        let mut dice = Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..4 {
            dice.roll();
        }
        dice
    }
    /// 0 up to, never at, 1.
    pub fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u32 << 24) as f32
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.roll() < p
    }
}

/// What a step shows, besides its line of text.
#[derive(PayloadCodec, Clone, Debug, PartialEq)]
pub enum Effect {
    Say,
    /// One of the two now has this much health.
    Hit { mine: bool, health: f32 },
    /// The creature of this party slot comes in.
    Enter { slot: VarInt },
    /// The player's choice, with the uses left of each move.
    Turn { turn: VarInt, uses: Vec<VarInt> },
    /// Somebody has to come in for the one that fell.
    MustSwap,
    Over,
}

#[derive(PayloadCodec, Clone, Debug, PartialEq)]
pub struct Step {
    pub text: String,
    pub effect: Effect,
}

pub struct Unit {
    /// None for the training dummy, whose stats are fixed.
    pub species: Option<&'static Species>,
    pub name: String,
    pub types: &'static str,
    pub level: i32,
    pub health: f32,
    pub xp: i32,
    uses: [i32; 4],
}

impl Unit {
    pub fn new(species: &'static Species, name: &str, level: i32, health: f32, xp: i32) -> Self {
        Self {
            species: Some(species),
            name: name.to_owned(),
            types: species.types,
            level,
            health,
            xp,
            uses: moves(species.types).map(|m| m.most),
        }
    }
    pub fn dummy(level: i32) -> Self {
        let mut dummy = Self {
            species: None,
            name: "Boneka Latihan".into(),
            types: "Normal",
            level,
            health: 0.0,
            xp: 0,
            uses: moves("Normal").map(|m| m.most),
        };
        dummy.health = dummy.max();
        dummy
    }
    fn stat(&self, index: usize) -> f32 {
        match self.species {
            Some(species) => data::stat(species, index, self.level) as f32,
            None => (if index == 0 { 30 + self.level * 2 } else { 6 + self.level * 2 / 3 }) as f32,
        }
    }
    pub fn max(&self) -> f32 {
        self.stat(0)
    }
    /// Adds experience; the levels gained.
    fn learn(&mut self, xp: i32) -> i32 {
        let before = self.level;
        self.xp += xp;
        while self.level < MAX_LEVEL && self.xp >= xp_needed(self.level) {
            self.xp -= xp_needed(self.level);
            let old = self.max();
            self.level += 1;
            self.health += self.max() - old;
        }
        if self.level >= MAX_LEVEL {
            self.xp = 0;
        }
        self.level - before
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Move(usize),
    Swap(usize),
    Catch,
    Flee,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Outcome {
    Won,
    Lost,
    Fled,
    Caught,
}

pub struct Bout {
    pub party: Vec<Unit>,
    pub slot: usize,
    pub foe: Unit,
    pub practice: bool,
    pub outcome: Option<Outcome>,
    turn: i32,
    must_swap: bool,
    dice: Dice,
}

impl Bout {
    pub fn new(party: Vec<Unit>, slot: usize, foe: Unit, practice: bool, seed: u64) -> Self {
        let dice = Dice::new(seed);
        Self { party, slot, foe, practice, outcome: None, turn: 1, must_swap: false, dice }
    }

    fn me(&self) -> &Unit {
        &self.party[self.slot]
    }

    /// Asks the player again: the last step of anything that isn't the end.
    fn ask(&self) -> Step {
        if self.must_swap {
            return Step { text: "Siapa yang maju?".into(), effect: Effect::MustSwap };
        }
        let uses = self.me().uses.map(VarInt).to_vec();
        Step {
            text: format!("Apa yang dilakukan {}?", self.me().name),
            effect: Effect::Turn { turn: VarInt(self.turn), uses },
        }
    }

    pub fn begin(&self) -> Vec<Step> {
        let text = if self.practice {
            "Latihan dimulai!".to_owned()
        } else {
            format!("{} liar menghadang!", self.foe.name)
        };
        vec![Step { text, effect: Effect::Say }, self.ask()]
    }

    /// Turns a choice down without costing a turn.
    pub fn refuse(&self, why: &str) -> Vec<Step> {
        vec![Step { text: why.to_owned(), effect: Effect::Say }, self.ask()]
    }

    /// Whether the choice is allowed now. The client is not to be trusted.
    fn allowed(&self, action: Action) -> bool {
        match action {
            Action::Swap(i) => i != self.slot && self.party.get(i).is_some_and(|u| u.health > 0.0),
            _ if self.must_swap => false,
            Action::Move(i) => self.me().uses.get(i).is_some_and(|n| *n > 0),
            Action::Catch => !self.practice,
            Action::Flee => true,
        }
    }

    /// Whether a catch could be tried now, before a lantern is spent on it.
    pub fn may_catch(&self) -> bool {
        self.outcome.is_none() && self.allowed(Action::Catch)
    }

    /// Plays one turn.
    pub fn act(&mut self, action: Action) -> Vec<Step> {
        if self.outcome.is_some() {
            return Vec::new();
        }
        if !self.allowed(action) {
            return self.refuse("Tidak bisa sekarang.");
        }
        let mut steps = Vec::new();
        let forced = std::mem::take(&mut self.must_swap);
        let mut say = |steps: &mut Vec<Step>, text: String| {
            steps.push(Step { text, effect: Effect::Say });
        };
        let mut foe_acted = false;
        match action {
            Action::Move(i) => {
                // The faster goes first; the player on a tie.
                if self.foe.stat(5) > self.me().stat(5) {
                    self.foe_moves(&mut steps);
                    foe_acted = true;
                }
                if self.me().health > 0.0 {
                    self.strike(true, i, &mut steps);
                }
            }
            Action::Swap(i) => {
                self.slot = i;
                let effect = Effect::Enter { slot: VarInt(i as i32) };
                steps.push(Step { text: format!("Maju, {}!", self.me().name), effect });
                // Coming in for a fallen one costs no turn.
                foe_acted = forced;
            }
            Action::Catch => {
                say(&mut steps, "Lentera dilempar...".into());
                let chance = catch_chance(self.foe.health, self.foe.max(), self.foe.level);
                if self.dice.chance(chance) {
                    self.outcome = Some(Outcome::Caught);
                    let text = format!("{} tertangkap!", self.foe.name);
                    steps.push(Step { text, effect: Effect::Over });
                    return steps;
                }
                say(&mut steps, format!("{} lepas!", self.foe.name));
            }
            Action::Flee => {
                let faster = self.me().stat(5) >= self.foe.stat(5);
                if self.practice || self.dice.chance(if faster { 0.9 } else { 0.55 }) {
                    self.outcome = Some(Outcome::Fled);
                    steps.push(Step { text: "Kamu berhasil kabur.".into(), effect: Effect::Over });
                    return steps;
                }
                say(&mut steps, "Gagal kabur!".into());
            }
        }
        if self.foe.health <= 0.0 {
            self.win(&mut steps);
            return steps;
        }
        if !foe_acted {
            self.foe_moves(&mut steps);
        }
        if self.me().health <= 0.0 {
            say(&mut steps, format!("{} pingsan!", self.me().name));
            if self.party.iter().all(|u| u.health <= 0.0) {
                self.outcome = Some(Outcome::Lost);
                steps.push(Step { text: "Semua pingsan. Kamu kalah.".into(), effect: Effect::Over });
                return steps;
            }
            self.must_swap = true;
        }
        if !forced {
            self.turn += 1;
        }
        steps.push(self.ask());
        steps
    }

    fn win(&mut self, steps: &mut Vec<Step>) {
        self.outcome = Some(Outcome::Won);
        steps.push(Step { text: format!("{} tumbang!", self.foe.name), effect: Effect::Say });
        if !self.practice {
            let xp = 10 + self.foe.level * 8;
            let me = &mut self.party[self.slot];
            let gained = me.learn(xp);
            steps.push(Step { text: format!("{} dapat {xp} XP.", me.name), effect: Effect::Say });
            if gained > 0 {
                let text = format!("{} naik ke level {}!", me.name, me.level);
                steps.push(Step { text, effect: Effect::Say });
            }
        }
        steps.push(Step { text: "Kamu menang!".into(), effect: Effect::Over });
    }

    fn foe_moves(&mut self, steps: &mut Vec<Step>) {
        let left: Vec<usize> = (0..4).filter(|i| self.foe.uses[*i] > 0).collect();
        // Out of everything, it still has the plain one.
        let pick = (self.dice.roll() * left.len() as f32) as usize;
        self.strike(false, left.get(pick).copied().unwrap_or(0), steps);
    }

    /// One side uses its move `i` on the other.
    fn strike(&mut self, mine: bool, i: usize, steps: &mut Vec<Step>) {
        let (roll, spread) = (self.dice.roll(), self.dice.roll());
        let me = &mut self.party[self.slot];
        let (by, to) = if mine { (me, &mut self.foe) } else { (&mut self.foe, me) };
        let used = moves(by.types)[i];
        by.uses[i] = (by.uses[i] - 1).max(0);
        let text = format!("{} memakai {}!", by.name, used.name);
        if roll * 100.0 >= used.hit as f32 {
            steps.push(Step { text, effect: Effect::Say });
            steps.push(Step { text: "Meleset!".into(), effect: Effect::Say });
            return;
        }
        // Plain moves hit with the body, the others with the element.
        let (attack, defence) = if used.kind == "Normal" { (1, 2) } else { (3, 4) };
        let strong = effect(used.kind, to.types);
        let own = if by.types.split('/').any(|t| t == used.kind) { 1.2 } else { 1.0 };
        let damage = used.power as f32
            * (0.35 + 0.03 * by.level as f32)
            * (by.stat(attack) / to.stat(defence).max(1.0)).clamp(0.4, 2.5)
            * strong
            * own
            * (0.9 + 0.2 * spread);
        to.health = (to.health - damage.round().max(1.0)).max(0.0);
        // The foe's health is the player's `mine: false`.
        steps.push(Step { text, effect: Effect::Hit { mine: !mine, health: to.health } });
        if strong != 1.0 {
            let text = if strong > 1.0 { "Sangat ampuh!" } else { "Kurang ampuh..." };
            steps.push(Step { text: text.into(), effect: Effect::Say });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SPECIES;

    fn unit(level: i32) -> Unit {
        let mut unit = Unit::new(&SPECIES[0], "Uji", level, 0.0, 0);
        unit.health = unit.max();
        unit
    }

    fn bout(levels: &[i32], foe: i32, seed: u64) -> Bout {
        let party = levels.iter().map(|l| unit(*l)).collect();
        Bout::new(party, 0, unit(foe), false, seed)
    }

    /// Any move with uses left, as the foe picks its own; else a swap.
    fn play(b: &mut Bout) -> usize {
        let mut dice = Dice::new(b.dice.0 ^ 0xABCD);
        for turns in 1..500 {
            let from = (dice.roll() * 4.0) as usize;
            let action = (0..4)
                .map(|i| Action::Move((i + from) % 4))
                .chain((0..6).map(Action::Swap))
                .find(|a| b.allowed(*a))
                .unwrap_or(Action::Flee);
            let steps = b.act(action);
            let last = &steps.last().unwrap().effect;
            assert_eq!(b.outcome.is_some(), *last == Effect::Over);
            if b.outcome.is_some() {
                return turns;
            }
            let asks = matches!(last, Effect::Turn { .. } | Effect::MustSwap);
            assert!(asks, "a turn always ends by asking");
        }
        panic!("never ends");
    }

    #[test]
    fn bouts_end_and_the_stronger_mostly_wins() {
        let (mut won, mut turns) = (0, 0);
        for seed in 0..300 {
            let mut b = bout(&[14], 9, seed);
            turns += play(&mut b);
            won += (b.outcome == Some(Outcome::Won)) as i32;
        }
        assert!(won > 240, "{won} of 300");
        assert!((3..=12).contains(&(turns / 300)), "{} turns a bout", turns / 300);
        let even = (0..300).filter(|seed| {
            let mut b = bout(&[10], 10, *seed);
            play(&mut b);
            b.outcome == Some(Outcome::Won)
        });
        let even = even.count();
        assert!((90..=230).contains(&even), "{even} of 300 when even");
        println!("stronger {won}, even {even}, turns {}", turns / 300);
    }

    #[test]
    fn a_fall_forces_a_free_swap() {
        let mut b = bout(&[5, 5], 60, 1);
        while !b.must_swap {
            b.act(Action::Move(0));
        }
        let turn = b.turn;
        assert_eq!(b.act(Action::Move(0)).last().unwrap().effect, Effect::MustSwap);
        assert_eq!(b.act(Action::Flee).last().unwrap().effect, Effect::MustSwap);
        b.act(Action::Swap(0));
        assert_eq!(b.slot, 0, "the fallen one can't come back");
        let steps = b.act(Action::Swap(1));
        assert_eq!((b.slot, b.turn), (1, turn));
        assert!(steps.iter().all(|s| !matches!(s.effect, Effect::Hit { .. })));
        play(&mut b);
        assert_eq!(b.outcome, Some(Outcome::Lost));
        assert!(b.act(Action::Move(0)).is_empty(), "over is over");
    }

    #[test]
    fn choices_out_of_range_cost_nothing() {
        let mut b = bout(&[9], 9, 3);
        for bad in [Action::Move(4), Action::Move(usize::MAX), Action::Swap(0), Action::Swap(9)] {
            let steps = b.act(bad);
            assert!(matches!(steps.last().unwrap().effect, Effect::Turn { .. }));
        }
        assert_eq!((b.turn, b.foe.health), (1, b.foe.max()));
        b.party[0].uses[3] = 0;
        assert!(!b.allowed(Action::Move(3)));
    }

    #[test]
    fn winning_teaches_and_practice_does_not() {
        let mut b = bout(&[5], 30, 2);
        b.foe.health = 1.0;
        b.party[0].health = 500.0;
        b.party[0].learn(0);
        play(&mut b);
        assert_eq!(b.outcome, Some(Outcome::Won));
        assert!(b.party[0].level > 5, "250 XP is some levels at 5");
        assert!(b.party[0].xp < xp_needed(b.party[0].level));

        let mut b = Bout::new(vec![unit(5)], 0, Unit::dummy(5), true, 2);
        assert!(!b.may_catch());
        b.foe.health = 1.0;
        b.party[0].health = 500.0;
        play(&mut b);
        assert_eq!((b.party[0].level, b.party[0].xp), (5, 0));
        assert!(unit(MAX_LEVEL).learn(1_000_000) == 0);
    }

    #[test]
    fn elements_and_chances() {
        assert_eq!(effect("Water", "Fire"), 1.5);
        assert_eq!(effect("Fire", "Water"), 0.7);
        assert_eq!(effect("Normal", "Fire"), 1.0);
        assert!((effect("Fire", "Grass/Ice") - 2.25).abs() < 1e-5);
        for (kind, list) in STRONG {
            assert!(moves(kind)[1].kind == kind && !list.contains(&kind));
        }
        assert!(catch_chance(1.0, 40.0, 10) > catch_chance(40.0, 40.0, 10));
        let mut dice = Dice::new(0);
        let mean = (0..10_000).map(|_| dice.roll()).sum::<f32>() / 10_000.0;
        assert!((mean - 0.5).abs() < 0.02);
    }
}
