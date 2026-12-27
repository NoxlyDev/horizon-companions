//! Creature companions for Horizon: caught into a party, sent out and called back.
//! A wolf is underneath each.
mod battle;
mod bout;
mod data;
mod duel;
mod model;
mod party;
mod render;
mod stats;
mod ui;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use mod_api::{
    self, AttachmentCodec, AttachmentError, AttachmentType, ClientHost, ClientTickPreEvent, Hooks,
    Compound, EntityJoinLevelEvent, Flow, GuiRenderPostEvent, Hand, HearsProjectileImpactsEvent,
    Holder, Host, HostSide, HostTransaction, Identifier, InteractionResult,
    ItemPlace, ItemResource, ItemStack, KeyConflictContext, KeyRegistration, PayloadId, PlayerLoggedInEvent, PlayerLoggedOutEvent,
    ProjectileImpactEvent, Registrar, RegisterEntityRenderersEvent, RegistrationContext,
    RightClickBlockEvent, ScreenCharTypedPreEvent, ScreenKeyPressedPreEvent, ScreenMouseButtonReleasedPreEvent, ScreenMouseDraggedPreEvent, ScreenMouseScrolledPreEvent, ScreenMouseButtonPressedPreEvent,
    ScreenRenderPostEvent, ServerHost, ServerTickEvent, ServerTickPhase, Tag, Text, ToServer,
    VarInt,
};

use bout::Action;
use model::SPECIES;
use ui::Request;

const BALL: &str = "companions:catcher";
/// Default keys; Controls can rebind them.
const KEYS: [(&str, &str); 6] = [
    ("send", "key.keyboard.r"),
    ("slot_up", "key.keyboard.up"),
    ("slot_down", "key.keyboard.down"),
    ("summary", "key.keyboard.m"),
    ("hide", "key.keyboard.o"),
    ("battle", "key.keyboard.n"),
];

/// Marks an entity sent out of a party: it is never loaded back from disk.
pub static OWNED: AttachmentType<i32> = AttachmentType {
    namespace: "companions",
    name: "owned",
    default: || 0,
    codec: Some(AttachmentCodec {
        encode: |v| Ok([("owned".into(), Tag::Int(*v))].into()),
        decode: |data: &Compound| match data.get(&"owned".into()) {
            Some(Tag::Int(v)) => Ok(*v),
            _ => Err(AttachmentError::Decode),
        },
    }),
    copy_on_death: false,
    sync: false,
};

static REQUEST: OnceLock<ToServer<Request>> = OnceLock::new();
pub static TICKS: AtomicU64 = AtomicU64::new(0);

fn stack(host: &dyn ServerHost, id: &str) -> Option<ItemStack> {
    let key = host.item_key(&Identifier::parse(id).ok()?)?;
    ItemStack::new(key, 1)
}

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        for (id, key) in KEYS {
            let mut mapping = KeyRegistration::new(id, key);
            mapping.label = format!("key.companions.{id}");
            registrar.register_key_mapping(mapping.context(KeyConflictContext::InGame));
        }
        let mut payloads = registrar.payload_handlers();
        let mut view = payloads.registrar("1");
        let token = view.play_to_server_typed::<Request>(
            PayloadId("companions:party".into()),
            |value, cx| {
                let player = cx.player().map_err(|e| format!("{e:?}"))?;
                let host = cx.server_host().map_err(|e| format!("{e:?}"))?;
                // A negative slot becomes one no party has.
                let slot = |v: &VarInt| usize::try_from(v.0).unwrap_or(usize::MAX);
                match &value {
                    Request::Toggle { slot: s } => party::toggle(host, player, slot(s)),
                    Request::Swap { a, b } => party::swap(host, player, slot(a), slot(b)),
                    Request::Rename { slot: s, name } => {
                        party::rename(host, player, slot(s), name);
                    }
                    Request::Fight { slot: s } => duel::start(host, player, slot(s)),
                    Request::Move { index } => duel::act(host, player, Action::Move(slot(index))),
                    Request::Bring { slot: s } => duel::act(host, player, Action::Swap(slot(s))),
                    Request::Catch => duel::act(host, player, Action::Catch),
                    Request::Flee => duel::act(host, player, Action::Flee),
                    Request::Quit => duel::end(host, player.uuid(), None),
                }
                Ok(())
            },
        );
        let _ = REQUEST.set(token);
        let update = view.play_to_client_typed::<duel::Update>(
            PayloadId("companions:battle".into()),
            |value, _| {
                battle::receive(value);
                Ok(())
            },
        );
        let _ = duel::UPDATE.set(update);
    }

    fn register_entity_renderers(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterEntityRenderersEvent<'_>,
    ) {
        for species in &SPECIES {
            event
                .renderers
                .register(species.id.into(), Arc::new(render::Renderer(species)));
        }
    }

    fn hears_projectile_impacts(&self, _: &dyn Host, event: &mut HearsProjectileImpactsEvent) {
        event.hears = true;
    }

    /// A ball that hits a wild creature puts it in the thrower's party; with the
    /// party full (or no player thrower) it drops as a filled ball.
    fn projectile_impact(
        &self,
        host: &mut dyn ServerHost,
        event: &mut ProjectileImpactEvent<'_>,
    ) -> Flow {
        if event.kind != BALL {
            return Flow::Continue;
        }
        let Some((index, species)) = SPECIES
            .iter()
            .enumerate()
            .find(|(_, s)| s.id == event.entity_kind)
        else {
            return Flow::Continue;
        };
        let Some(target) = event.entity.and_then(|id| host.entity(id)) else {
            return Flow::Continue;
        };
        let id = target.id();
        if matches!(OWNED.has(host, Holder::Entity(id)), Ok(true)) {
            // Somebody's: the ball just bounces off.
            return Flow::Continue;
        }
        if target.uuid(host).is_some_and(duel::fighting) {
            return Flow::Continue;
        }
        let level_number = stats::level_of(host, target);
        let health = host.living(target).and_then(|l| l.health(host)).unwrap_or(1.0);
        let owner = host
            .entity(event.owner)
            .and_then(|e| e.uuid(host))
            .and_then(|uuid| host.player(uuid));
        // The same odds as in a battle: tire it out first.
        let chance = bout::catch_chance(health, stats::max_hp(species, level_number), level_number);
        let seed = TICKS.load(Ordering::Relaxed) ^ u64::from(event.projectile) << 32;
        if !bout::Dice::new(seed).chance(chance) {
            if let Some(ball) = host.entity(event.projectile) {
                ball.discard(host);
            }
            if let Some(player) = owner {
                let line = format!("{} lepas! Lemahkan dulu lewat battle.", species.name);
                let _ = player.tell(host, Text::literal(line));
            }
            event.cancelled = true;
            return Flow::Cancel;
        }
        let joins = owner.filter(|p| party::load(host, p.uuid()).len() < party::SIZE);
        let drop = if joins.is_none() {
            let Some(level) = host.level(event.dimension) else {
                return Flow::Continue;
            };
            let Some(mut ball) = stack(host, species.filled) else {
                return Flow::Continue;
            };
            stats::write_ball(host, &mut ball, level_number, health);
            let Some(at) = target.position(host) else {
                return Flow::Continue;
            };
            Some((level, at.map(|v| v.floor() as i32), ball))
        } else {
            None
        };
        if !target.discard(host) {
            return Flow::Continue;
        }
        if let Some(player) = joins {
            let mut members = party::load(host, player.uuid());
            members.push(party::Member::new(index, level_number, health));
            party::save(host, player.uuid(), members);
        } else if let Some((level, pos, ball)) = drop {
            let _ = level.pop_resource(host, pos, ball);
        }
        if let Some(ball) = host.entity(event.projectile) {
            ball.discard(host);
        }
        event.cancelled = true;
        let line = format!("{} Lv.{level_number} tertangkap.", species.name);
        let _ = host.messages().broadcast(Text::literal(line));
        Flow::Cancel
    }

    /// Wild creatures get a level as they join. One that was sent out of a party
    /// is not loaded back: its party keeps it.
    fn entity_join_level(
        &self,
        host: &mut dyn ServerHost,
        event: &mut EntityJoinLevelEvent<'_>,
    ) -> Flow {
        let Some(species) = SPECIES.iter().find(|s| s.id == event.kind) else {
            return Flow::Continue;
        };
        let id = event.entity;
        if event.loaded_from_disk && matches!(OWNED.has(host, Holder::Entity(id)), Ok(true)) {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if matches!(stats::LEVEL.has(host, Holder::Entity(id)), Ok(false)) {
            if let Some(entity) = host.entity(id) {
                stats::set_level(host, entity, species, species.name, stats::wild_level(id), None);
            }
        }
        Flow::Continue
    }

    /// Nothing is out when a player arrives.
    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        let mut members = party::load(host, event.player);
        for member in &mut members {
            member.out = 0;
        }
        party::save(host, event.player, members);
    }

    fn player_logged_out(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedOutEvent<'_>) {
        duel::end(host, event.player, None);
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if !matches!(event.phase, ServerTickPhase::ServerTickEnd { .. }) {
            return;
        }
        let ticks = TICKS.fetch_add(1, Ordering::Relaxed);
        if ticks % 10 != 0 {
            return;
        }
        duel::tick(host);
        // In the ball, one health point every five seconds.
        for player in host.players().server_players() {
            party::tick(host, player, ticks % 100 == 0);
        }
    }

    /// A filled ball used on a block joins the party.
    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        let HostSide::Server(host) = host else {
            return Flow::Continue;
        };
        if !open_ball(host, event.click.player, event.click.hand, event) {
            return Flow::Continue;
        }
        *event.cancellation_result = InteractionResult::Consume;
        Flow::Cancel
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        ui::refresh(host);
        // Clicks only arrive with no screen open, on whatever keys Controls has.
        if host.consume_click(ui::SCREEN, "send") {
            ui::send_selected();
        }
        if host.consume_click(ui::SCREEN, "slot_up") {
            ui::select(false);
        }
        if host.consume_click(ui::SCREEN, "slot_down") {
            ui::select(true);
        }
        if host.consume_click(ui::SCREEN, "hide") {
            ui::toggle_hidden();
        }
        if host.consume_click(ui::SCREEN, "summary") {
            battle::stop();
            ui::opened();
            host.mod_screen_open(ui::SCREEN);
        }
        // The server answers with the battle, or says in chat why there is none.
        if host.consume_click(ui::SCREEN, "battle") {
            ui::request(Request::Fight { slot: VarInt(ui::selected() as i32) });
        }
        if battle::take_open() {
            ui::opened();
            host.mod_screen_open(ui::SCREEN);
        }
        battle::tick(ours(host));
        if ui::take_close() {
            host.mod_screen_close(ui::SCREEN);
        }
        let requests = ui::take_requests();
        if let Some(token) = REQUEST.get() {
            for request in &requests {
                let _ = token.send(host, request);
            }
        }
    }

    /// The bar belongs to the world view: not over screens, F1 or F3.
    fn gui_render_post(&self, host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        if host.playing() && !event.gui_hidden && !host.debug_overlay_visible() {
            ui::hud(&mut *event.batch);
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if ours(host) {
            if battle::active() {
                battle::screen(&mut *event.draw, event.screen.mouse);
            } else {
                ui::screen(&mut *event.draw, event.screen.mouse);
            }
        }
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if !ours(host) {
            return Flow::Continue;
        }
        if !battle::active() {
            ui::pressed(event.screen.mouse, event.button);
        } else if battle::pressed(event.screen.mouse, event.button) {
            ui::close();
        }
        Flow::Cancel
    }

    fn screen_mouse_dragged_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseDraggedPreEvent<'_>,
    ) -> Flow {
        if !ours(host) {
            return Flow::Continue;
        }
        if !battle::active() {
            ui::dragged(event.delta);
        }
        Flow::Cancel
    }

    fn screen_mouse_button_released_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonReleasedPreEvent<'_>,
    ) -> Flow {
        if !ours(host) {
            return Flow::Continue;
        }
        if !battle::active() {
            ui::released(event.screen.mouse);
        }
        Flow::Cancel
    }

    fn screen_mouse_scrolled_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseScrolledPreEvent<'_>,
    ) -> Flow {
        if !ours(host) {
            return Flow::Continue;
        }
        if !battle::active() {
            ui::scrolled(event.scroll[1]);
        }
        Flow::Cancel
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if ours(host) && battle::active() {
            // Every key is the battle's: no Escape out of the middle of a turn.
            if battle::key(event.key) {
                ui::close();
            }
            return Flow::Cancel;
        }
        if ours(host) && ui::key(event.key) { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_char_typed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenCharTypedPreEvent<'_>,
    ) -> Flow {
        if ours(host) && ui::typed(event.c) { Flow::Cancel } else { Flow::Continue }
    }
}

/// Our own screen is the open one.
fn ours(host: &dyn ClientHost) -> bool {
    host.mod_screen() == Some(ui::SCREEN)
}

/// Takes the filled ball from the hand into the party. False when the click isn't
/// ours or the party is full.
fn open_ball(
    host: &mut dyn ServerHost,
    player: u128,
    hand: Hand,
    event: &RightClickBlockEvent<'_>,
) -> bool {
    let Some(held) = event.click.stack else {
        return false;
    };
    let item = held.item().id(host);
    let Some(index) = SPECIES.iter().position(|s| s.filled == item) else {
        return false;
    };
    let mut members = party::load(host, player);
    if members.len() >= party::SIZE || duel::busy(player) {
        return false;
    }
    let (level, health) = stats::read_ball(held).unwrap_or_else(|| {
        let level = stats::wild_level(members.len() as u32 + 1);
        (level, stats::max_hp(&SPECIES[index], level))
    });
    let resource = ItemResource::of(held);
    let place = ItemPlace::PlayerHand { player, hand };
    let taken = host
        .transaction(|host, tx| match place.extract(host, tx, &resource, 1) {
            1 => Ok(()),
            _ => Err(()),
        })
        .is_ok();
    if taken {
        members.push(party::Member::new(index, level, health));
        party::save(host, player, members);
    }
    taken
}
