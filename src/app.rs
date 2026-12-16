use std::{
    f32::consts::TAU,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use glam::{IVec3, Vec2, Vec3, vec2};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{
        DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent,
    },
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, CursorIcon, Fullscreen, Window, WindowId},
};

use crate::{
    appearance::Appearance,
    camera::{Camera, Perspective},
    character::{Animation, HandPose, Motion},
    debug::DebugHud,
    feedback::Feedback,
    hud::{
        DeathAction, Hud, HudLayout, Inventory, InventoryDrag, Screen, SettingsMenu, SettingsPage,
    },
    input::Input,
    inventory::Slot,
    launcher::{Choice, Launcher},
    menu::{CharacterCreator, Credits, MainMenu, MenuAction, NetworkMenu, WorldCreator, WorldMenu},
    net::{Discovery, NetEvent, PlayerInfo, PlayerState, Session},
    player::Movement,
    render::{Backend, Frame, RemotePlayerView, Renderer},
    save::{CharacterProfile, Saves, WorldEntry, WorldProgress},
    scene::{BlockControls, GameMode, PlayerEvent, Scene, Terrain, WorldSettings},
    settings::{Action, Button, Settings, Slider, WindowMode},
};

const FIXED_STEP: f32 = 1.0 / 120.0;
const REMOTE_INTERP: f32 = 0.10;
const REMOTE_WALK_SPEED: f32 = 4.5;
const REMOTE_SPRINT_SPEED: f32 = 7.0;
const USAGE: &str = "Usage: rustorium [--backend vulkan|opengl]\nRun without arguments to choose a renderer in the launcher.";

pub fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let second = args.next();
    let backend = match (
        first.as_deref().and_then(|arg| arg.to_str()),
        second,
        args.next(),
    ) {
        (None, None, None) if first.is_none() => None,
        (Some("--help" | "-h"), None, None) => {
            println!("{USAGE}");
            return Ok(());
        }
        (Some("--backend"), Some(backend), None) => Some(
            backend
                .to_str()
                .context("renderer name must be UTF-8")?
                .parse()?,
        ),
        _ => bail!("{USAGE}"),
    };

    let event_loop = EventLoop::new().context("create event loop")?;
    let mut app = App {
        state: State::Starting(backend),
        error: None,
    };
    event_loop.run_app(&mut app).context("run event loop")?;
    app.error.map_or(Ok(()), Err)
}

enum State {
    Starting(Option<Backend>),
    Choosing(Box<Launcher>),
    Playing(Box<Game>),
    Stopped,
}

struct App {
    state: State,
    error: Option<anyhow::Error>,
}

impl App {
    fn stop(&mut self, event_loop: &ActiveEventLoop, error: Option<anyhow::Error>) {
        if let State::Playing(game) = &mut self.state {
            game.release_mouse();
        }
        self.state = State::Stopped;
        self.error = error;
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let State::Starting(backend) = self.state else {
            return;
        };
        let startup = match backend {
            Some(backend) => {
                Game::new(event_loop, backend).map(|game| State::Playing(Box::new(game)))
            }
            None => Launcher::new(event_loop).map(|launcher| State::Choosing(Box::new(launcher))),
        };
        match startup {
            Ok(state) => self.state = state,
            Err(error) => self.stop(event_loop, Some(error)),
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if let State::Playing(game) = &mut self.state {
            game.lose_focus();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match &mut self.state {
            State::Choosing(launcher) if id == launcher.window.id() => {
                match launcher.event(event) {
                    Ok(Choice::Select(backend)) => match Game::new(event_loop, backend) {
                        Ok(game) => self.state = State::Playing(Box::new(game)),
                        Err(error) => {
                            eprintln!("{error:#}");
                            launcher.show_failure(backend);
                        }
                    },
                    Ok(Choice::Exit) => self.stop(event_loop, None),
                    Ok(Choice::Continue) => {}
                    Err(error) => self.stop(event_loop, Some(error)),
                }
            }
            State::Playing(game) if id == game.window.id() => match game.event(event) {
                Ok(GameAction::Continue) => {}
                Ok(GameAction::Exit) => self.stop(event_loop, None),
                Err(error) => self.stop(event_loop, Some(error)),
            },
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let (State::Playing(game), DeviceEvent::MouseMotion { delta }) = (&mut self.state, event)
            && game.captured
        {
            game.input.mouse_motion(delta);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
        let State::Playing(game) = &self.state else {
            return;
        };
        if game.occluded {
            return;
        }
        // The volumetric clouds drift with the wind, so any screen that shows the sky
        // (gameplay, pause, inventory, death) needs continuous redraws even when paused.
        let now = Instant::now();
        let sky_visible = !game.hud.screen.shows_menu_background();
        let animating = game.world_running()
            || game.net.is_some()
            || sky_visible
            || game.renderer.ui_animating()
            || matches!(game.hud.screen, Screen::Credits(_) | Screen::Network(_))
            || game.feedback.is_animating(game.last_frame);
        let mut deadline = None;
        if animating {
            if let Some(interval) = game.frame_interval() {
                let next = game.last_frame + interval;
                if next > now {
                    deadline = Some(next);
                }
            }
            if deadline.is_none() {
                game.window.request_redraw();
            }
        } else if matches!(game.hud.screen, Screen::Game)
            && let Some(until) = game.hud.chat.recent_until
            && game.last_frame < until
        {
            if now >= until {
                game.window.request_redraw();
            } else {
                deadline = Some(until);
            }
        }
        if let Some(until) = deadline {
            event_loop.set_control_flow(ControlFlow::WaitUntil(until));
        }
    }
}

enum GameAction {
    Continue,
    Exit,
}

struct Game {
    window: Arc<Window>,
    renderer: Renderer,
    scene: Scene,
    feedback: Feedback,
    input: Input,
    hud: Hud,
    settings: Settings,
    saves: Saves,
    character: Option<CharacterProfile>,
    active_world: Option<WorldEntry>,
    perspective: Perspective,
    debug_hud: Option<DebugHud>,
    backend: Backend,
    captured: bool,
    occluded: bool,
    last_frame: Instant,
    windowed_size: PhysicalSize<u32>,
    accumulator: f32,
    net: Option<Session>,
    net_discovery: Option<Discovery>,
    net_joined: bool,
    remotes: Vec<RemoteAvatar>,
}

struct RemoteAvatar {
    info: PlayerInfo,
    state: Option<PlayerState>,
    previous: PlayerState,
    received: Instant,
    animation: Animation,
    last_feet: Vec3,
    last_step: Instant,
}

impl RemoteAvatar {
    fn new(info: PlayerInfo, state: Option<PlayerState>, now: Instant) -> Self {
        let (feet, yaw, pitch) = state.as_ref().map_or((Vec3::ZERO, 0.0, 0.0), |state| {
            (Vec3::from_array(state.feet), state.yaw, state.pitch)
        });
        Self {
            info,
            previous: state.clone().unwrap_or_default(),
            state,
            received: now,
            animation: Animation::new(vec2(yaw, pitch)),
            last_feet: feet,
            last_step: now,
        }
    }

    fn shown_at(&self, now: Instant) -> PlayerState {
        let Some(current) = &self.state else {
            return self.previous.clone();
        };
        let alpha = (now.saturating_duration_since(self.received).as_secs_f32() / REMOTE_INTERP)
            .clamp(0.0, 1.0);
        let mut shown = current.clone();
        shown.feet = Vec3::from_array(self.previous.feet)
            .lerp(Vec3::from_array(current.feet), alpha)
            .to_array();
        shown.yaw = lerp_angle(self.previous.yaw, current.yaw, alpha);
        shown.pitch = self.previous.pitch + (current.pitch - self.previous.pitch) * alpha;
        shown
    }

    fn apply_state(&mut self, state: PlayerState, now: Instant) {
        if self.state.is_none() {
            self.previous = state.clone();
            self.last_feet = Vec3::from_array(state.feet);
            self.animation = Animation::new(vec2(state.yaw, state.pitch));
        } else {
            self.previous = self.shown_at(now);
        }
        self.state = Some(state);
        self.received = now;
    }

    fn view(&mut self, now: Instant) -> Option<RemotePlayerView> {
        let shown = self.shown_at(now);
        let current = self.state.as_ref()?;
        let dt = now
            .saturating_duration_since(self.last_step)
            .as_secs_f32()
            .clamp(0.0, 0.1);
        let feet = Vec3::from_array(shown.feet);
        let mut delta = feet - self.last_feet;
        let mut speed = delta.length() / dt.max(1e-3);
        if speed > 32.0 {
            delta = Vec3::ZERO;
            speed = 0.0;
        }
        self.last_feet = feet;
        self.last_step = now;
        let stride = (speed / REMOTE_WALK_SPEED).clamp(0.0, 1.0);
        let run = ((speed - REMOTE_WALK_SPEED) / (REMOTE_SPRINT_SPEED - REMOTE_WALK_SPEED))
            .clamp(0.0, 1.0);
        self.animation.step(
            Motion {
                aim: vec2(shown.yaw, shown.pitch),
                travel: delta,
                stride,
                run,
                vertical_speed: current.velocity_y,
                grounded: current.grounded,
                flying: false,
                landing_speed: 0.0,
            },
            dt.max(1e-3),
        );
        let pose = self.animation.sample(1.0);
        let hands = HandPose::default().with_item(current.held);
        let joints = pose.body(feet, shown.yaw, shown.pitch, hands);
        let camera = Camera {
            eye: feet + Vec3::Y * 1.62,
            yaw: shown.yaw,
            pitch: shown.pitch,
            roll: 0.0,
        };
        let held_transform = hands.item_transform(&joints, false);
        let weapon_transform =
            pose.weapon_transform(&joints, camera, shown.yaw, shown.pitch, false, hands);
        Some(RemotePlayerView {
            appearance: self.info.appearance,
            joints,
            held: current.held,
            held_transform,
            weapon_transform,
        })
    }
}

fn lerp_angle(from: f32, to: f32, t: f32) -> f32 {
    let delta = (to - from + std::f32::consts::PI).rem_euclid(TAU) - std::f32::consts::PI;
    from + delta * t
}

impl Game {
    fn new(event_loop: &ActiveEventLoop, backend: Backend) -> Result<Self> {
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(game_title(backend, "Главное меню"))
                        .with_inner_size(LogicalSize::new(1120, 700))
                        .with_min_inner_size(LogicalSize::new(480, 320))
                        .with_visible(false),
                )
                .context("create game window")?,
        );
        let scene = Scene::demo();
        let settings = Settings::load();
        let windowed_size = {
            let size = window.inner_size();
            if size.width == 0 || size.height == 0 {
                PhysicalSize::new(1120, 700)
            } else {
                size
            }
        };
        let renderer = pollster::block_on(Renderer::new(window.clone(), backend, &scene.mesh()))
            .with_context(|| format!("initialize {} renderer", backend.name()))?;
        let mut game = Self {
            window,
            renderer,
            scene,
            feedback: Feedback::new(settings.volume()),
            input: Input::default(),
            hud: Hud::default(),
            settings,
            saves: Saves::open(),
            character: None,
            active_world: None,
            perspective: Perspective::default(),
            debug_hud: None,
            backend,
            captured: false,
            occluded: false,
            last_frame: Instant::now(),
            windowed_size,
            accumulator: 0.0,
            net: None,
            net_discovery: None,
            net_joined: false,
            remotes: Vec::new(),
        };
        game.window.set_visible(true);
        let mode = game.settings.window_mode;
        game.apply_window_mode(mode);
        let vsync = game.settings.vsync;
        game.renderer.set_vsync(vsync);
        game.window.request_redraw();
        Ok(game)
    }

    fn event(&mut self, event: WindowEvent) -> Result<GameAction> {
        match event {
            WindowEvent::CloseRequested => {
                self.finish_slider();
                return Ok(self.try_exit());
            }
            WindowEvent::RedrawRequested => self.redraw()?,
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    self.lose_focus();
                } else if self.settings.window_mode == WindowMode::Windowed {
                    self.windowed_size = size;
                }
                self.renderer.resize(size);
                self.refresh_ime_position();
                self.refresh_cursor();
                self.window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.refresh_ime_position();
                self.refresh_cursor();
                self.window.request_redraw();
            }
            WindowEvent::Focused(false) => self.lose_focus(),
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                if occluded {
                    self.lose_focus();
                } else {
                    self.window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.move_cursor(vec2(position.x as f32, position.y as f32));
            }
            WindowEvent::CursorLeft { .. } => self.clear_pointer(),
            WindowEvent::MouseInput { state, button, .. } => {
                return Ok(self.mouse_button(button, state));
            }
            WindowEvent::MouseWheel { delta, .. } if !self.scene.vitals().is_dead() => {
                let steps = wheel_steps(delta, self.window.scale_factor());
                match self.hud.screen {
                    Screen::Chat { .. } => {
                        self.hud
                            .chat
                            .scroll((steps.signum() * steps.abs().ceil()) as i32);
                        self.window.request_redraw();
                    }
                    Screen::Game | Screen::Inventory(_) if self.window.has_focus() => {
                        if self.scene.zoom_active() {
                            if self.scene.adjust_zoom(steps) {
                                self.window.request_redraw();
                            }
                        } else if self.hud.scroll_hotbar(delta, self.window.scale_factor()) {
                            self.window.request_redraw();
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if !self.scene.vitals().is_dead() => {
                return Ok(self.keyboard(event));
            }
            WindowEvent::Ime(event) => {
                match &mut self.hud.screen {
                    Screen::Chat { .. } => self.hud.chat.draft.ime(event),
                    Screen::Creator(creator) => creator.name.ime(event),
                    Screen::WorldCreator(creator) => creator.name.ime(event),
                    _ => return Ok(GameAction::Continue),
                }
                self.refresh_cursor();
                self.window.request_redraw();
            }
            _ => {}
        }
        Ok(GameAction::Continue)
    }

    fn keyboard(&mut self, event: KeyEvent) -> GameAction {
        let key = match event.physical_key {
            PhysicalKey::Code(key) => Some(key),
            PhysicalKey::Unidentified(_) => None,
        };
        let pressed = event.state.is_pressed();
        if key == Some(KeyCode::Escape) && pressed && !event.repeat {
            self.escape();
            return GameAction::Continue;
        }
        match &mut self.hud.screen {
            Screen::Chat { .. } => {
                if pressed {
                    match key {
                        Some(KeyCode::Enter | KeyCode::NumpadEnter)
                            if !event.repeat && self.hud.chat.draft.preedit.is_empty() =>
                        {
                            self.submit_chat()
                        }
                        Some(KeyCode::PageUp) => self.hud.chat.scroll(4),
                        Some(KeyCode::PageDown) => self.hud.chat.scroll(-4),
                        _ => self.hud.chat.draft.key(key, event.text.as_deref()),
                    }
                    self.window.request_redraw();
                }
                return GameAction::Continue;
            }
            Screen::Creator(creator) => {
                if pressed {
                    if matches!(key, Some(KeyCode::Enter | KeyCode::NumpadEnter)) && !event.repeat {
                        self.save_character();
                    } else {
                        creator.name.key(key, event.text.as_deref());
                    }
                    self.refresh_cursor();
                    self.window.request_redraw();
                }
                return GameAction::Continue;
            }
            Screen::Worlds(menu) => {
                if pressed && !event.repeat {
                    match key {
                        Some(KeyCode::Enter | KeyCode::NumpadEnter) => {
                            let selection = menu.selected;
                            self.activate_world(selection);
                        }
                        Some(KeyCode::ArrowUp) => menu.select_next(-1),
                        Some(KeyCode::ArrowDown | KeyCode::Tab) => menu.select_next(1),
                        Some(KeyCode::PageUp) => menu.turn_page(-1),
                        Some(KeyCode::PageDown) => menu.turn_page(1),
                        _ => {}
                    }
                    self.refresh_cursor();
                    self.window.request_redraw();
                }
                return GameAction::Continue;
            }
            Screen::Network(menu) => {
                if pressed && !event.repeat && !menu.connecting {
                    match key {
                        Some(KeyCode::Enter | KeyCode::NumpadEnter) => {
                            if let Some(index) = menu.selected {
                                self.join_network_world(index);
                            }
                        }
                        Some(KeyCode::ArrowUp) => menu.select_next(-1),
                        Some(KeyCode::ArrowDown | KeyCode::Tab) => menu.select_next(1),
                        Some(KeyCode::PageUp) => menu.turn_page(-1),
                        Some(KeyCode::PageDown) => menu.turn_page(1),
                        _ => {}
                    }
                    self.refresh_cursor();
                    self.window.request_redraw();
                }
                return GameAction::Continue;
            }
            Screen::WorldCreator(creator) => {
                if pressed {
                    if matches!(key, Some(KeyCode::Enter | KeyCode::NumpadEnter)) && !event.repeat {
                        self.create_world();
                    } else {
                        creator.name.key(key, event.text.as_deref());
                    }
                    self.refresh_cursor();
                    self.window.request_redraw();
                }
                return GameAction::Continue;
            }
            Screen::Menu(menu) => {
                if pressed && !event.repeat {
                    match key {
                        Some(KeyCode::Enter | KeyCode::NumpadEnter) => {
                            let menu = *menu;
                            return self.menu_action(menu, menu.selected);
                        }
                        Some(KeyCode::ArrowUp) => menu.select_next(-1),
                        Some(KeyCode::ArrowDown | KeyCode::Tab) => menu.select_next(1),
                        _ => {}
                    }
                    self.window.request_redraw();
                }
                return GameAction::Continue;
            }
            _ => {}
        }
        if let Some(key) = key {
            let button = Button::Key(key);
            if pressed && !event.repeat {
                if self.bind_key(button) {
                    return GameAction::Continue;
                }
                if matches!(self.hud.screen, Screen::Game)
                    && self.settings.bindings.action(button).is_none()
                    && (key == KeyCode::Slash || event.text.as_deref() == Some("/"))
                {
                    self.open_chat("/");
                    return GameAction::Continue;
                }
            }
            self.game_button(button, event.state, event.repeat);
        }
        GameAction::Continue
    }

    fn mouse_button(&mut self, button: MouseButton, state: ElementState) -> GameAction {
        let pressed = state.is_pressed();
        if self.scene.vitals().is_dead() {
            if pressed && button == MouseButton::Left {
                match self.hovered_death_action() {
                    Some(DeathAction::Respawn) => {
                        self.scene.respawn_player();
                        self.feedback.reset();
                        self.resume_game();
                    }
                    Some(DeathAction::Exit) => return self.try_exit(),
                    None => {}
                }
            }
            return GameAction::Continue;
        }
        let binding = Button::Mouse(button);
        if pressed && self.bind_key(binding) {
            return GameAction::Continue;
        }
        match self.hud.screen {
            Screen::Game => {
                if !self.captured && pressed && button == MouseButton::Left {
                    self.capture_mouse();
                } else {
                    self.game_button(binding, state, false);
                }
            }
            Screen::Inventory(_) if button == MouseButton::Left => self.inventory_button(state),
            Screen::Inventory(_) => self.game_button(binding, state, false),
            Screen::Menu(menu) if pressed && button == MouseButton::Left => {
                if let Some(action) = self
                    .hud
                    .cursor
                    .and_then(|p| self.layout().main_action_at(p, menu.in_game))
                {
                    return self.menu_action(menu, action);
                }
            }
            Screen::Credits(credits)
                if pressed
                    && button == MouseButton::Left
                    && self
                        .hud
                        .cursor
                        .is_some_and(|p| self.layout().credits_back().contains(p)) =>
            {
                self.set_screen(Screen::Menu(credits.menu));
            }
            Screen::Creator(_) if button == MouseButton::Left => self.creator_button(state),
            Screen::Worlds(_) if pressed && button == MouseButton::Left => self.worlds_click(),
            Screen::Network(_) if pressed && button == MouseButton::Left => self.network_click(),
            Screen::WorldCreator(_) if pressed && button == MouseButton::Left => {
                self.world_creator_click();
            }
            Screen::Settings(_) if button == MouseButton::Left => {
                if pressed {
                    self.settings_click();
                } else {
                    self.finish_slider();
                }
            }
            _ => {}
        }
        GameAction::Continue
    }

    fn menu_action(&mut self, mut menu: MainMenu, action: MenuAction) -> GameAction {
        menu.selected = action;
        match action {
            MenuAction::Play if menu.in_game => self.resume_game(),
            MenuAction::Play => self.open_saved_character(),
            MenuAction::Network if !menu.in_game => self.open_network(),
            MenuAction::Network => {}
            MenuAction::Settings => self.set_screen(Screen::Settings(SettingsMenu {
                menu,
                ..SettingsMenu::default()
            })),
            MenuAction::Credits => self.set_screen(Screen::Credits(Credits::open(menu))),
            MenuAction::SaveAndExit => self.leave_world(),
            MenuAction::Exit => return self.try_exit(),
        }
        GameAction::Continue
    }

    fn creator_button(&mut self, state: ElementState) {
        let layout = self.layout();
        let Some(point) = self.hud.cursor else { return };
        let Screen::Creator(creator) = &mut self.hud.screen else {
            return;
        };
        if !state.is_pressed() {
            creator.rotating = false;
        } else if layout.creator_back().contains(point) {
            self.close_character_creator();
        } else if layout.creator_save().contains(point) {
            self.save_character();
        } else if let Some((part, step)) = layout.creator_option_at(point) {
            creator.appearance.cycle(part, step);
            self.renderer.set_appearance(creator.appearance);
        } else if layout.creator_preview().contains(point) {
            creator.rotating = true;
        }
        self.refresh_cursor();
        self.window.request_redraw();
    }

    fn open_saved_character(&mut self) {
        match self.saves.load_character() {
            Ok(profile) => {
                self.character = profile;
                if self.character.is_some() {
                    self.open_worlds();
                } else {
                    self.edit_character(None);
                }
            }
            Err(error) => {
                eprintln!("Rustorium character: {error}");
                self.character = None;
                self.edit_character(Some("Не удалось загрузить персонажа."));
            }
        }
    }

    fn edit_character(&mut self, error: Option<&'static str>) {
        let mut creator = CharacterCreator {
            error,
            ..CharacterCreator::default()
        };
        if let Some(profile) = &self.character {
            creator.editing = true;
            creator.appearance = profile.appearance;
            creator.name.insert(&profile.name);
        }
        self.renderer.set_appearance(creator.appearance);
        self.set_screen(Screen::Creator(creator));
    }

    fn close_character_creator(&mut self) {
        if self.character.is_some() {
            self.open_worlds();
        } else {
            self.set_screen(Screen::default());
        }
    }

    fn save_character(&mut self) {
        let Screen::Creator(creator) = &mut self.hud.screen else {
            return;
        };
        if !creator.can_save() {
            return;
        }
        let profile = CharacterProfile {
            name: creator.name.text().trim().to_owned(),
            appearance: creator.appearance,
        };
        if let Err(error) = self.saves.save_character(&profile) {
            eprintln!("Rustorium character: {error}");
            creator.error = Some("Не удалось сохранить персонажа.");
            self.window.request_redraw();
            return;
        }
        self.character = Some(profile);
        self.open_worlds();
    }

    fn open_worlds(&mut self) {
        let Some(profile) = &self.character else {
            return;
        };
        let menu = match self.saves.worlds() {
            Ok(worlds) => WorldMenu::new(profile.name.clone(), worlds),
            Err(error) => {
                eprintln!("Rustorium worlds: {error}");
                let mut menu = WorldMenu::new(profile.name.clone(), Vec::new());
                menu.error = Some("Не удалось прочитать список миров.");
                menu
            }
        };
        self.renderer.set_appearance(profile.appearance);
        self.set_screen(Screen::Worlds(menu));
    }

    fn open_network(&mut self) {
        if self.character.is_none() {
            self.character = self.saves.load_character().ok().flatten();
        }
        self.net_discovery = Some(Discovery::new());
        self.set_screen(Screen::Network(NetworkMenu::new()));
    }

    fn close_network(&mut self) {
        self.net_discovery = None;
        if !self.net_joined {
            self.net = None;
        }
        self.set_screen(Screen::default());
    }

    fn network_click(&mut self) {
        let Some(point) = self.hud.cursor else { return };
        let layout = self.layout();
        let Screen::Network(menu) = &mut self.hud.screen else {
            return;
        };
        if menu.connecting {
            return;
        }
        if layout.network_back().contains(point) {
            self.close_network();
        } else if let Some(index) = layout.network_row_at(point, menu) {
            menu.selected = Some(index);
            self.join_network_world(index);
        } else if let Some(step) = [-1, 1]
            .into_iter()
            .find(|&step| layout.network_page_button(step).contains(point))
        {
            menu.turn_page(step);
        }
        self.refresh_cursor();
        self.window.request_redraw();
    }

    fn local_profile(&mut self) -> CharacterProfile {
        if self.character.is_none() {
            self.character = self.saves.load_character().ok().flatten();
        }
        self.character.clone().unwrap_or_else(|| CharacterProfile {
            name: "Игрок".into(),
            appearance: Appearance::default(),
        })
    }

    fn join_network_world(&mut self, index: usize) {
        if self.net.is_some() {
            return;
        }
        let world = match &self.hud.screen {
            Screen::Network(menu) => menu.worlds.get(index).cloned(),
            _ => None,
        };
        let Some(world) = world else {
            return;
        };
        let profile = self.local_profile();
        let preview = Scene::for_world(&world.settings);
        let held = preview.items.hotbar(0).map(|stack| stack.item);
        let initial = preview.net_state(held);
        match Session::join(world.addr, &profile.name, profile.appearance, &initial) {
            Ok(session) => {
                self.renderer.set_appearance(profile.appearance);
                self.net = Some(session);
                self.net_joined = false;
                self.remotes.clear();
                self.net_discovery = None;
                if let Screen::Network(menu) = &mut self.hud.screen {
                    menu.connecting = true;
                    menu.error = None;
                }
                self.window.request_redraw();
            }
            Err(error) => {
                eprintln!("Rustorium multiplayer join {}: {error}", world.addr);
                if let Screen::Network(menu) = &mut self.hud.screen {
                    menu.connecting = false;
                    menu.error = Some("Не удалось подключиться к миру.".into());
                }
                self.window.request_redraw();
            }
        }
    }

    fn worlds_click(&mut self) {
        let Some(point) = self.hud.cursor else { return };
        let layout = self.layout();
        let Screen::Worlds(menu) = &mut self.hud.screen else {
            return;
        };
        if layout.worlds_back().contains(point) {
            self.set_screen(Screen::default());
        } else if layout.worlds_character().contains(point) {
            self.edit_character(None);
        } else if layout.worlds_new().contains(point) {
            self.activate_world(None);
        } else if let Some(index) = layout.world_row_at(point, menu) {
            self.activate_world(Some(index));
        } else if let Some(step) = [-1, 1]
            .into_iter()
            .find(|&step| layout.worlds_page_button(step).contains(point))
        {
            menu.turn_page(step);
        }
        self.refresh_cursor();
        self.window.request_redraw();
    }

    fn activate_world(&mut self, index: Option<usize>) {
        let Some(index) = index else {
            self.set_screen(Screen::WorldCreator(WorldCreator::default()));
            return;
        };
        let Screen::Worlds(menu) = &mut self.hud.screen else {
            return;
        };
        let Some(world) = menu.worlds.get(index).cloned() else {
            return;
        };
        let mut scene = Scene::for_world(&world.settings);
        let progress = world
            .load_progress()
            .map_err(anyhow::Error::from)
            .and_then(|progress| {
                let Some(progress) = progress else {
                    return Ok(0);
                };
                scene.restore(progress.scene)?;
                Ok(progress.active_slot)
            });
        match progress {
            Ok(slot) => self.enter_world(world, scene, slot),
            Err(error) => {
                eprintln!("Rustorium world {}: {error:#}", world.settings.name);
                menu.selected = Some(index);
                menu.error = Some("Не удалось открыть сохранение мира.");
                self.window.request_redraw();
            }
        }
    }

    fn world_creator_click(&mut self) {
        let Some(point) = self.hud.cursor else { return };
        let layout = self.layout();
        let Screen::WorldCreator(creator) = &mut self.hud.screen else {
            return;
        };
        if layout.world_creator_back().contains(point) {
            self.open_worlds();
        } else if layout.world_creator_create().contains(point) {
            self.create_world();
        } else if let Some(terrain) = Terrain::ALL
            .into_iter()
            .find(|&option| layout.world_creator_terrain(option).contains(point))
        {
            creator.terrain = terrain;
        } else if let Some(mode) = GameMode::ALL
            .into_iter()
            .find(|&option| layout.world_creator_mode(option).contains(point))
        {
            creator.mode = mode;
        } else if layout.world_creator_multiplayer(false).contains(point) {
            creator.multiplayer = false;
        } else if layout.world_creator_multiplayer(true).contains(point) {
            creator.multiplayer = true;
        }
        self.refresh_cursor();
        self.window.request_redraw();
    }

    fn create_world(&mut self) {
        let Screen::WorldCreator(creator) = &mut self.hud.screen else {
            return;
        };
        let Some(settings) = creator.settings() else {
            return;
        };
        match self.saves.create_world(settings) {
            Ok(world) => {
                let scene = Scene::for_world(&world.settings);
                self.enter_world(world, scene, 0);
            }
            Err(error) => {
                eprintln!("Rustorium create world: {error}");
                creator.error = Some("Не удалось создать мир.");
                self.window.request_redraw();
            }
        }
    }

    fn enter_world(&mut self, world: WorldEntry, scene: Scene, slot: usize) {
        let settings = world.settings.clone();
        self.active_world = Some(world);
        self.setup_world(scene, slot);
        if settings.multiplayer {
            self.host_multiplayer(settings);
        } else {
            self.stop_network();
        }
        self.resume_game();
    }

    fn setup_world(&mut self, scene: Scene, slot: usize) {
        self.scene = scene;
        self.scene.set_player_id(0);
        self.renderer.update_world(&self.scene.mesh());
        self.hud.chat = Default::default();
        self.hud.select_hotbar_slot(slot);
        self.feedback.reset();
        self.perspective = Perspective::default();
        self.accumulator = 0.0;
    }

    fn host_multiplayer(&mut self, settings: WorldSettings) {
        self.stop_network();
        let profile = self.local_profile();
        self.renderer.set_appearance(profile.appearance);
        let info = PlayerInfo {
            id: 0,
            name: profile.name,
            appearance: profile.appearance,
        };
        let edits = self.scene.block_edits();
        match Session::host(settings, info, edits) {
            Ok(session) => {
                if let Some((addr, discovery)) = session.host_status() {
                    eprintln!("Rustorium multiplayer: TCP {addr}, LAN discovery: {discovery}");
                }
                self.net = Some(session);
                self.net_joined = true;
                let drops = self.scene.drops_snapshot();
                if let Some(session) = &mut self.net {
                    for drop in drops {
                        session.send_drop(drop);
                    }
                }
                self.hud.chat.push(
                    "Мир открыт для сетевой игры в локальной сети.",
                    true,
                    Instant::now(),
                );
            }
            Err(error) => {
                eprintln!("Rustorium multiplayer host: {error}");
                self.net = None;
                self.net_joined = false;
                self.hud.chat.push(
                    "Не удалось открыть мир для сетевой игры.",
                    true,
                    Instant::now(),
                );
            }
        }
    }

    fn stop_network(&mut self) {
        self.net = None;
        self.net_joined = false;
        self.remotes.clear();
    }

    fn save_active_world(&mut self) -> bool {
        let Some(world) = &self.active_world else {
            return true;
        };
        let result = world.save_progress(&WorldProgress {
            scene: self.scene.progress(),
            active_slot: self.hud.active_slot,
        });
        self.hud.save_failed = result.is_err();
        if let Err(error) = result {
            eprintln!("Rustorium save world: {error}");
            self.window.request_redraw();
        }
        !self.hud.save_failed
    }

    fn leave_world(&mut self) {
        if self.save_active_world() {
            self.stop_network();
            self.net_discovery = None;
            self.active_world = None;
            self.scene = Scene::demo();
            self.renderer.update_world(&self.scene.mesh());
            self.feedback.reset();
            self.perspective = Perspective::default();
            self.set_screen(Screen::default());
        }
    }

    fn try_exit(&mut self) -> GameAction {
        if self.save_active_world() {
            self.stop_network();
            GameAction::Exit
        } else {
            if self.captured {
                self.escape();
            }
            GameAction::Continue
        }
    }

    fn game_button(&mut self, button: Button, state: ElementState, repeat: bool) {
        if !matches!(self.hud.screen, Screen::Game | Screen::Inventory(_)) {
            return;
        }
        let Some(action) = self.settings.bindings.action(button) else {
            self.input.set_button_state(button, state);
            return;
        };
        if state.is_pressed() && !repeat {
            match action {
                Action::Inventory => {
                    if let Some(inventory) = self.hud.inventory() {
                        self.close_overlay(inventory.resume_play);
                    } else {
                        self.set_screen(Screen::Inventory(Inventory::open(self.captured)));
                    }
                    return;
                }
                Action::Chat if matches!(self.hud.screen, Screen::Game) => {
                    self.open_chat("");
                    return;
                }
                Action::Debug => {
                    if self.debug_hud.take().is_none() {
                        self.debug_hud = Some(DebugHud::new(
                            self.renderer.adapter_info().clone(),
                            &self.window,
                        ));
                    }
                    self.window.request_redraw();
                    return;
                }
                Action::Perspective => {
                    self.perspective = self.perspective.next();
                    self.window.request_redraw();
                    return;
                }
                Action::Zoom => {
                    self.scene.toggle_zoom();
                    self.window.request_redraw();
                    return;
                }
                _ => {}
            }
            if let Some(index) = action.hotbar_index() {
                self.hud.select_hotbar_slot(index);
                self.window.request_redraw();
                return;
            }
        }
        if self.captured
            && self.input.button(button, state, action, repeat)
            && action == Action::Jump
            && self.scene.items.is_admin()
            && self.input.jump_double_tap(Instant::now())
        {
            self.input.take(Action::Jump);
            self.scene.toggle_flight();
        }
    }

    fn escape(&mut self) {
        match &mut self.hud.screen {
            Screen::Game => self.set_screen(Screen::Menu(MainMenu {
                in_game: true,
                ..MainMenu::default()
            })),
            Screen::Inventory(inventory) => {
                let resume_play = inventory.resume_play;
                self.close_overlay(resume_play);
            }
            Screen::Chat { resume_play } => {
                let resume_play = *resume_play;
                self.close_overlay(resume_play);
            }
            Screen::Menu(menu) if menu.in_game => self.resume_game(),
            Screen::Menu(_) => {}
            Screen::Creator(_) => self.close_character_creator(),
            Screen::Worlds(_) => self.set_screen(Screen::default()),
            Screen::Network(_) => self.close_network(),
            Screen::WorldCreator(_) => self.open_worlds(),
            Screen::Credits(credits) => {
                let menu = credits.menu;
                self.set_screen(Screen::Menu(menu));
            }
            Screen::Settings(menu) if menu.binding.is_some() => {
                menu.binding = None;
                menu.invalid_key = false;
                self.window.request_redraw();
            }
            Screen::Settings(settings) => {
                let menu = settings.menu;
                self.finish_slider();
                self.set_screen(Screen::Menu(menu));
            }
        }
    }

    fn set_screen(&mut self, screen: Screen) {
        let was_accepting_text = self.hud.screen.accepts_text();
        let accepts_text = screen.accepts_text();
        self.hud.screen = screen;
        if !matches!(self.hud.screen, Screen::Game) {
            self.release_mouse();
        }
        if was_accepting_text != accepts_text {
            self.window.set_ime_allowed(accepts_text);
        }
        self.refresh_ime_position();
        self.refresh_title();
        self.refresh_cursor();
        self.window.request_redraw();
    }

    fn close_overlay(&mut self, resume_play: bool) {
        self.set_screen(Screen::Game);
        if resume_play {
            self.capture_mouse();
        } else {
            self.feedback.set_playing(false);
        }
    }

    fn resume_game(&mut self) {
        self.close_overlay(true);
    }

    fn open_chat(&mut self, initial: &str) {
        self.hud.chat.open(initial);
        self.set_screen(Screen::Chat {
            resume_play: self.captured,
        });
    }

    fn submit_chat(&mut self) {
        let Screen::Chat { resume_play } = self.hud.screen else {
            return;
        };
        let message = self.hud.chat.draft.take();
        let message = message.trim();
        let now = Instant::now();
        if !message.is_empty() {
            let name = self
                .character
                .as_ref()
                .map_or("", |profile| profile.name.as_str());
            self.hud
                .chat
                .push(format!("Вы ({name}): {message}"), false, now);
            if message.eq_ignore_ascii_case("/help") {
                self.hud.chat.push("/help — список команд", true, now);
                self.hud.chat.push(
                    "/admin — включить или выключить режим администратора",
                    true,
                    now,
                );
            } else if message.eq_ignore_ascii_case("/admin") {
                let enabled = self.scene.toggle_admin();
                if enabled {
                    self.feedback.reset();
                }
                let reply = if enabled {
                    "Режим администратора включён. Каталог открыт в инвентаре. Дважды нажмите клавишу прыжка для полёта."
                } else {
                    "Режим администратора выключен."
                };
                self.hud.chat.push(reply, true, now);
            } else if message.starts_with('/') {
                self.hud
                    .chat
                    .push("Неизвестная команда. Введите /help.", true, now);
            } else if let Some(session) = &mut self.net {
                session.send_chat(message);
            }
        }
        self.close_overlay(resume_play);
    }

    fn layout(&self) -> HudLayout {
        self.renderer
            .hud_layout(self.window.scale_factor(), self.scene.items.is_admin())
    }

    fn frame_interval(&self) -> Option<Duration> {
        let limit = self.settings.fps_limit();
        (limit > 0).then(|| Duration::from_secs_f32(1.0 / f32::from(limit)))
    }

    fn apply_window_mode(&mut self, mode: WindowMode) {
        match mode {
            WindowMode::Windowed => {
                self.window.set_fullscreen(None);
                self.window.set_decorations(true);
                let _ = self.window.request_inner_size(self.windowed_size);
            }
            WindowMode::Fullscreen => {
                self.window.set_decorations(true);
                let monitor = self.window.current_monitor();
                let video_mode = monitor.as_ref().and_then(|monitor| {
                    monitor.video_modes().find(|video| {
                        video.size() == monitor.size()
                            && Some(video.refresh_rate_millihertz())
                                == monitor.refresh_rate_millihertz()
                    })
                });
                let fullscreen = match video_mode {
                    Some(video) => Fullscreen::Exclusive(video),
                    None => Fullscreen::Borderless(monitor),
                };
                self.window.set_fullscreen(Some(fullscreen));
            }
            WindowMode::Borderless => {
                self.window.set_fullscreen(None);
                self.window.set_decorations(false);
                if let Some(monitor) = self.window.current_monitor() {
                    self.window.set_outer_position(monitor.position());
                    let _ = self.window.request_inner_size(monitor.size());
                }
            }
        }
    }

    fn refresh_ime_position(&self) {
        let field = match self.hud.screen {
            Screen::Chat { .. } => self.layout().chat_input,
            Screen::Creator(_) => self.layout().creator_name(),
            Screen::WorldCreator(_) => self.layout().world_creator_name(),
            _ => return,
        };
        self.window.set_ime_cursor_area(
            PhysicalPosition::new(field.origin.x as i32, field.origin.y as i32),
            PhysicalSize::new(field.size.x as u32, field.size.y as u32),
        );
    }

    fn inventory_button(&mut self, state: ElementState) {
        let layout = self.layout();
        let cursor = self.hud.cursor;
        let target = cursor.and_then(|point| layout.item_slot_at(point));
        let Some(inventory) = self.hud.inventory_mut() else {
            return;
        };
        if state.is_pressed() {
            inventory.drag =
                if let Some(slot) = target.filter(|&slot| self.scene.items.stack(slot).is_some()) {
                    Some(InventoryDrag::Slot(slot))
                } else if cursor.is_some_and(|point| layout.preview().contains(point)) {
                    Some(InventoryDrag::Preview)
                } else {
                    None
                };
            if inventory.drag.is_none() {
                if let Some(Slot::Hotbar(index)) = target {
                    self.hud.select_hotbar_slot(index);
                } else if self.scene.items.is_admin()
                    && let Some(item) = cursor.and_then(|point| layout.catalog_item_at(point))
                {
                    self.scene.items.choose_creative(self.hud.active_slot, item);
                }
            }
        } else if let Some(InventoryDrag::Slot(source)) = inventory.drag.take() {
            if cursor.is_some_and(|point| layout.trash_slot().contains(point)) {
                self.scene.items.discard_stack(source);
            } else if let Some(target) = target {
                if let Slot::Hotbar(index) = target
                    && source == target
                {
                    self.hud.select_hotbar_slot(index);
                } else {
                    self.scene.items.move_stack(source, target);
                }
            }
        }
        self.refresh_cursor();
        self.window.request_redraw();
    }

    fn bind_key(&mut self, button: Button) -> bool {
        let Screen::Settings(menu) = &mut self.hud.screen else {
            return false;
        };
        let Some(action) = menu.binding else {
            return false;
        };
        if button.assignable() {
            menu.binding = None;
            menu.invalid_key = false;
            self.settings.bindings.assign(action, button);
            self.save_settings();
        } else {
            menu.invalid_key = true;
        }
        self.window.request_redraw();
        true
    }

    fn settings_click(&mut self) {
        let Some(point) = self.hud.cursor else { return };
        let layout = self.layout();
        let Screen::Settings(menu) = &mut self.hud.screen else {
            return;
        };
        if layout.settings_back().contains(point) {
            let menu = menu.menu;
            self.finish_slider();
            self.set_screen(Screen::Menu(menu));
        } else if let Some(tab) = SettingsPage::ALL
            .into_iter()
            .find(|&tab| layout.settings_tab(tab).contains(point))
        {
            menu.page = tab;
        } else if let Some(slider) = menu
            .page
            .sliders()
            .iter()
            .copied()
            .find(|&slider| layout.slider_row(slider).contains(point))
        {
            menu.slider = Some(slider);
            self.move_slider(slider, point.x);
        } else if menu.page == SettingsPage::Graphics
            && let Some(mode) = WindowMode::ALL
                .into_iter()
                .find(|&mode| layout.settings_window_mode(mode).contains(point))
        {
            self.settings.window_mode = mode;
            self.apply_window_mode(mode);
            self.save_settings();
        } else if menu.page == SettingsPage::Graphics && layout.settings_vsync().contains(point) {
            self.settings.vsync = !self.settings.vsync;
            self.renderer.set_vsync(self.settings.vsync);
            self.save_settings();
        } else if menu.page == SettingsPage::Graphics && layout.settings_clouds().contains(point) {
            self.settings.clouds = !self.settings.clouds;
            self.save_settings();
        } else if menu.page == SettingsPage::Graphics
            && layout.settings_player_shadows().contains(point)
        {
            self.settings.player_shadows = !self.settings.player_shadows;
            self.save_settings();
        } else if menu.page == SettingsPage::Keys {
            menu.binding = Action::ALL
                .into_iter()
                .find(|&action| layout.key_row(action).contains(point));
            menu.invalid_key = false;
        }
        self.refresh_cursor();
        self.window.request_redraw();
    }

    fn move_slider(&mut self, slider: Slider, x: f32) {
        let track = self.layout().slider_track(slider);
        self.settings
            .set_fraction(slider, (x - track.origin.x) / track.size.x);
        self.feedback.set_volume(self.settings.volume());
    }

    fn finish_slider(&mut self) {
        if let Screen::Settings(menu) = &mut self.hud.screen
            && menu.slider.take().is_some()
        {
            self.save_settings();
        }
    }

    fn save_settings(&self) {
        if let Err(error) = self.settings.save() {
            eprintln!("Rustorium settings: {error}");
        }
    }

    fn move_cursor(&mut self, cursor: Vec2) {
        let scale = self.window.scale_factor() as f32;
        let previous = self.hud.cursor.replace(cursor);
        if let Some(previous) = previous {
            let yaw = match &mut self.hud.screen {
                Screen::Inventory(inventory)
                    if matches!(inventory.drag, Some(InventoryDrag::Preview)) =>
                {
                    Some(&mut inventory.yaw)
                }
                Screen::Creator(creator) if creator.rotating => Some(&mut creator.yaw),
                _ => None,
            };
            if let Some(yaw) = yaw {
                *yaw = (*yaw + (cursor.x - previous.x) * 0.018 / scale).rem_euclid(TAU);
            }
        }
        if let Screen::Settings(menu) = &self.hud.screen
            && let Some(slider) = menu.slider
        {
            self.move_slider(slider, cursor.x);
        }
        if !matches!(self.hud.screen, Screen::Game) || self.scene.vitals().is_dead() {
            self.refresh_cursor();
            self.window.request_redraw();
        }
    }

    fn refresh_cursor(&self) {
        let layout = self.layout();
        let cursor = self.hud.cursor;
        let icon = if self.scene.vitals().is_dead() {
            if self.hovered_death_action().is_some() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            }
        } else {
            match &self.hud.screen {
                Screen::Inventory(inventory) => {
                    if inventory.drag.is_some() {
                        CursorIcon::Grabbing
                    } else if let Some(point) = cursor {
                        match layout.item_slot_at(point) {
                            Some(slot) if self.scene.items.stack(slot).is_some() => {
                                CursorIcon::Grab
                            }
                            Some(Slot::Hotbar(_)) => CursorIcon::Pointer,
                            _ if layout.preview().contains(point) => CursorIcon::Grab,
                            _ if self.scene.items.is_admin()
                                && layout.catalog_item_at(point).is_some() =>
                            {
                                CursorIcon::Pointer
                            }
                            _ => CursorIcon::Default,
                        }
                    } else {
                        CursorIcon::Default
                    }
                }
                Screen::Menu(menu)
                    if cursor.is_some_and(|p| layout.main_action_at(p, menu.in_game).is_some()) =>
                {
                    CursorIcon::Pointer
                }
                Screen::Credits(_) if cursor.is_some_and(|p| layout.credits_back().contains(p)) => {
                    CursorIcon::Pointer
                }
                Screen::Creator(creator) => {
                    if creator.rotating {
                        CursorIcon::Grabbing
                    } else if let Some(point) = cursor {
                        if layout.creator_preview().contains(point) {
                            CursorIcon::Grab
                        } else if layout.creator_name().contains(point) {
                            CursorIcon::Text
                        } else if layout.creator_back().contains(point)
                            || creator.can_save() && layout.creator_save().contains(point)
                            || layout.creator_option_at(point).is_some()
                        {
                            CursorIcon::Pointer
                        } else {
                            CursorIcon::Default
                        }
                    } else {
                        CursorIcon::Default
                    }
                }
                Screen::Worlds(menu)
                    if cursor.is_some_and(|p| {
                        layout.worlds_back().contains(p)
                            || layout.worlds_character().contains(p)
                            || layout.worlds_new().contains(p)
                            || layout.world_row_at(p, menu).is_some()
                            || [-1, 1].into_iter().any(|step| {
                                menu.page_in_direction(step).is_some()
                                    && layout.worlds_page_button(step).contains(p)
                            })
                    }) =>
                {
                    CursorIcon::Pointer
                }
                Screen::Network(menu)
                    if !menu.connecting
                        && cursor.is_some_and(|p| {
                            layout.network_back().contains(p)
                                || layout.network_row_at(p, menu).is_some()
                                || [-1, 1].into_iter().any(|step| {
                                    menu.page_in_direction(step).is_some()
                                        && layout.network_page_button(step).contains(p)
                                })
                        }) =>
                {
                    CursorIcon::Pointer
                }
                Screen::WorldCreator(creator) => match cursor {
                    Some(p) if layout.world_creator_name().contains(p) => CursorIcon::Text,
                    Some(p)
                        if layout.world_creator_back().contains(p)
                            || creator.can_create()
                                && layout.world_creator_create().contains(p)
                            || Terrain::ALL
                                .into_iter()
                                .any(|option| layout.world_creator_terrain(option).contains(p))
                            || GameMode::ALL
                                .into_iter()
                                .any(|option| layout.world_creator_mode(option).contains(p))
                            || [false, true].into_iter().any(|enabled| {
                                layout.world_creator_multiplayer(enabled).contains(p)
                            }) =>
                    {
                        CursorIcon::Pointer
                    }
                    _ => CursorIcon::Default,
                },
                Screen::Settings(menu)
                    if cursor.is_some_and(|p| layout.settings_target_at(p, menu.page)) =>
                {
                    CursorIcon::Pointer
                }
                Screen::Chat { .. } if cursor.is_some_and(|p| layout.chat_input.contains(p)) => {
                    CursorIcon::Text
                }
                _ => CursorIcon::Default,
            }
        };
        self.window.set_cursor(icon);
    }

    fn hovered_death_action(&self) -> Option<DeathAction> {
        self.layout().death_action_at(self.hud.cursor?)
    }

    fn clear_pointer(&mut self) {
        self.hud.cursor = None;
        self.finish_slider();
        if let Some(inventory) = self.hud.inventory_mut() {
            inventory.drag = None;
        }
        if let Screen::Creator(creator) = &mut self.hud.screen {
            creator.rotating = false;
        }
        if !matches!(self.hud.screen, Screen::Game) || self.scene.vitals().is_dead() {
            self.refresh_cursor();
            self.window.request_redraw();
        }
    }

    fn lose_focus(&mut self) {
        match &mut self.hud.screen {
            Screen::Inventory(inventory) => inventory.resume_play = false,
            Screen::Chat { resume_play } => *resume_play = false,
            _ => {}
        }
        self.finish_slider();
        self.clear_pointer();
        self.release_mouse();
        self.feedback.set_playing(false);
        self.feedback.clear_death_sound();
    }

    fn refresh_title(&self) {
        let hint = if self.scene.vitals().is_dead() {
            "Вы погибли"
        } else {
            match &self.hud.screen {
                Screen::Game if self.captured => "Esc — пауза",
                Screen::Game => "Кликните по сцене, чтобы играть",
                Screen::Inventory(_) => "Инвентарь",
                Screen::Chat { .. } => "Чат",
                Screen::Menu(menu) if menu.in_game => "Пауза",
                Screen::Menu(_) => "Главное меню",
                Screen::Credits(_) => "Разработчики",
                Screen::Creator(creator) => creator.title(),
                Screen::Worlds(_) => "Миры",
                Screen::Network(_) => "Сетевая игра",
                Screen::WorldCreator(_) => "Создание мира",
                Screen::Settings(_) => "Настройки",
            }
        };
        let world_name = self
            .active_world
            .as_ref()
            .map(|world| world.settings.name.as_str())
            .or_else(|| {
                self.net
                    .as_ref()
                    .filter(|session| !session.is_host())
                    .map(|session| session.settings().name.as_str())
            });
        let hint = match world_name {
            Some(name) => format!("{name} — {hint}"),
            None => hint.to_owned(),
        };
        self.window.set_title(&game_title(self.backend, &hint));
    }

    fn capture_mouse(&mut self) {
        if self.captured
            || self.occluded
            || !self.window.has_focus()
            || self.scene.vitals().is_dead()
        {
            return;
        }
        if let Err(error) = self
            .window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
        {
            eprintln!("capture cursor: {error}");
            return;
        }
        self.captured = true;
        self.feedback.set_playing(true);
        self.window.set_cursor_visible(false);
        self.refresh_title();
        self.last_frame = Instant::now();
        if let Some(hud) = &mut self.debug_hud {
            hud.reset_fps();
        }
        self.window.request_redraw();
    }

    fn release_mouse(&mut self) {
        if !self.captured {
            return;
        }
        let overlay_keeps_world =
            matches!(self.hud.screen, Screen::Inventory(_) | Screen::Chat { .. });
        self.captured = false;
        if !overlay_keeps_world {
            self.feedback.set_playing(false);
        }
        self.input.clear();
        self.scene.stop_mining();
        self.scene.stop_aiming();
        if let Err(error) = self.window.set_cursor_grab(CursorGrabMode::None) {
            eprintln!("release cursor: {error}");
        }
        self.window.set_cursor_visible(true);
        self.refresh_title();
        self.window.request_redraw();
    }

    fn world_running(&self) -> bool {
        self.captured || matches!(self.hud.screen, Screen::Inventory(_) | Screen::Chat { .. })
    }

    fn poll_network(&mut self, now: Instant) {
        if let Screen::Network(menu) = &mut self.hud.screen
            && let Some(discovery) = &mut self.net_discovery
            && discovery.poll(now)
        {
            menu.set_worlds(discovery.worlds());
        }
        if self.net.is_none() {
            return;
        }
        let local = if self.net_joined {
            let held = self
                .scene
                .items
                .hotbar(self.hud.active_slot)
                .map(|stack| stack.item);
            Some(self.scene.net_state(held))
        } else {
            None
        };
        let events = {
            let Some(session) = self.net.as_mut() else {
                return;
            };
            let events = session.poll(now, local.as_ref());
            if !session.is_host()
                && let Some(local) = &local
            {
                session.send_state(local, now);
            }
            events
        };
        for event in events {
            self.handle_net_event(event, now);
            if self.net.is_none() {
                break;
            }
        }
    }

    fn handle_net_event(&mut self, event: NetEvent, now: Instant) {
        match event {
            NetEvent::Welcome {
                you,
                settings,
                players,
                edits,
                drops,
            } => {
                if self.net_joined {
                    return;
                }
                let mut scene = Scene::for_world(&settings);
                for (cell, block) in edits {
                    scene.network_edit(IVec3::from_array(cell), block);
                }
                self.setup_world(scene, 0);
                self.scene.set_player_id(you);
                for drop in drops {
                    self.scene.add_drop(drop);
                }
                self.active_world = None;
                self.remotes.clear();
                for snapshot in players {
                    if snapshot.info.id == you {
                        continue;
                    }
                    self.remotes
                        .push(RemoteAvatar::new(snapshot.info, snapshot.state, now));
                }
                self.net_joined = true;
                self.hud
                    .chat
                    .push("Подключение к сетевому миру установлено.", true, now);
                self.resume_game();
            }
            NetEvent::PlayerJoined(info) => {
                if !self.remotes.iter().any(|avatar| avatar.info.id == info.id) {
                    self.hud
                        .chat
                        .push(format!("{} присоединился к игре.", info.name), true, now);
                    self.remotes.push(RemoteAvatar::new(info, None, now));
                    self.window.request_redraw();
                }
            }
            NetEvent::PlayerLeft(id) => {
                if let Some(index) = self.remotes.iter().position(|avatar| avatar.info.id == id) {
                    let avatar = self.remotes.remove(index);
                    self.hud
                        .chat
                        .push(format!("{} покинул игру.", avatar.info.name), true, now);
                    self.window.request_redraw();
                }
            }
            NetEvent::PlayerState(state) => {
                if let Some(avatar) = self
                    .remotes
                    .iter_mut()
                    .find(|avatar| avatar.info.id == state.id)
                {
                    avatar.apply_state(state, now);
                }
            }
            NetEvent::BlockEdit { cell, block } => {
                if self.scene.network_edit(IVec3::from_array(cell), block) {
                    self.renderer.update_world(&self.scene.mesh());
                    self.window.request_redraw();
                }
            }
            NetEvent::Chat { from, text } => {
                self.hud.chat.push(format!("{from}: {text}"), false, now);
                self.window.request_redraw();
            }
            NetEvent::DropSpawned(drop) => {
                if self.scene.add_drop(drop) {
                    self.window.request_redraw();
                }
            }
            NetEvent::DropTaken(id) => {
                if self.scene.remove_drop(id) {
                    self.window.request_redraw();
                }
            }
            NetEvent::Disconnected(reason) => {
                let joining = !self.net_joined;
                self.stop_network();
                if joining {
                    if self.net_discovery.is_none() {
                        self.net_discovery = Some(Discovery::new());
                    }
                    if let Screen::Network(menu) = &mut self.hud.screen {
                        menu.connecting = false;
                        menu.error = Some(format!("Соединение не установлено: {reason}"));
                    }
                } else {
                    self.hud
                        .chat
                        .push(format!("Сетевое соединение потеряно: {reason}"), true, now);
                }
                self.window.request_redraw();
            }
            NetEvent::Rejected(reason) => {
                self.stop_network();
                if self.net_discovery.is_none() {
                    self.net_discovery = Some(Discovery::new());
                }
                if let Screen::Network(menu) = &mut self.hud.screen {
                    menu.connecting = false;
                    menu.error = Some(reason);
                } else {
                    self.hud
                        .chat
                        .push(format!("Сервер отклонил подключение: {reason}"), true, now);
                }
                self.window.request_redraw();
            }
        }
    }

    fn redraw(&mut self) -> Result<()> {
        if self.occluded {
            return Ok(());
        }
        let now = Instant::now();
        let elapsed = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        if let Screen::Credits(credits) = self.hud.screen
            && credits.finished(now)
        {
            self.set_screen(Screen::Menu(credits.menu));
        }
        self.poll_network(now);
        if self.world_running() {
            self.simulate(elapsed, now);
            self.renderer.update_drops(&self.scene.drop_mesh());
            let (weapon_vertices, weapon_indices) = self.scene.weapon_drop_mesh();
            self.renderer
                .update_weapon_drops(&weapon_vertices, &weapon_indices);
        }
        let interpolation = if self.scene.vitals().is_dead() {
            1.0
        } else {
            self.accumulator / FIXED_STEP
        };
        let mut target = self
            .captured
            .then(|| self.scene.block_target(interpolation))
            .flatten();
        if self.captured {
            if self.input.take(Action::Drop) {
                let all = self.input.held_button(Button::Key(KeyCode::ControlLeft))
                    || self.input.held_button(Button::Key(KeyCode::ControlRight));
                if let Some(drop) = self.scene.drop_hotbar(self.hud.active_slot, all)
                    && let Some(session) = &mut self.net
                {
                    session.send_drop(drop);
                }
            }
            let controls = BlockControls {
                slot: self.hud.active_slot,
                attack_held: self.input.held(&self.settings.bindings, Action::Attack),
                attack_pressed: self.input.take(Action::Attack),
                place_pressed: self.input.take(Action::Place),
                aim_held: self.input.held(&self.settings.bindings, Action::Place)
                    && self
                        .scene
                        .items
                        .hotbar(self.hud.active_slot)
                        .is_some_and(|stack| stack.item.is_rifle()),
                first_person: self.perspective == Perspective::FirstPerson,
            };
            let edit = self.scene.interact(target, controls, elapsed);
            if edit.changed {
                self.renderer.update_world(&self.scene.mesh());
                target = self.scene.block_target(interpolation);
            }
            if let Some((cell, block)) = edit.edit
                && let Some(session) = &mut self.net
            {
                session.send_block_edit(cell, block);
            }
            if let Some(session) = &mut self.net {
                for drop in edit.drops {
                    session.send_drop(drop);
                }
            }
            if let Some(block) = edit.impact {
                self.feedback.react(PlayerEvent::BlockImpact(block), now);
            }
            if edit.inventory_full {
                self.hud.chat.push("Нет места в инвентаре.", true, now);
            }
        }

        let player = self.scene.player_view(
            self.perspective,
            interpolation,
            self.renderer.aspect_ratio(),
        );
        self.renderer
            .update_effects(&self.scene.effects().vertices(player.camera.basis()));
        let debug_text = self.debug_hud.as_ref().map(|hud| {
            hud.text(
                self.backend.name(),
                &self.renderer.adapter_info().name,
                player.position,
                self.captured,
            )
        });
        let remote_views = self
            .remotes
            .iter_mut()
            .filter_map(|avatar| avatar.view(now))
            .collect::<Vec<_>>();
        let presented = self.renderer.draw(
            &self.window,
            Frame {
                player: &player,
                hud: &self.hud,
                items: &self.scene.items,
                settings: &self.settings,
                remotes: &remote_views,
                reticle: self.captured
                    && (player.first_person || !matches!(self.perspective, Perspective::Front)),
                highlight: target.map(|hit| hit.cell),
                mining_progress: self.scene.mining_progress(),
                debug_text: debug_text.as_deref(),
                effects: self.feedback.effects(now),
                now,
            },
        )?;
        if presented
            && self.captured
            && let Some(hud) = &mut self.debug_hud
        {
            hud.frame_presented();
        }
        Ok(())
    }

    fn simulate(&mut self, elapsed: f32, now: Instant) {
        self.scene
            .look(self.input.take_mouse_delta(), self.settings.sensitivity());
        if self.input.take(Action::Spawn) {
            self.scene.return_to_spawn();
            self.feedback.reset();
        }
        let movement = Movement {
            direction: self.input.movement(&self.settings.bindings),
            sprint: self.input.held(&self.settings.bindings, Action::Sprint),
            ascend: self.input.held(&self.settings.bindings, Action::Jump),
            descend: self.input.held(&self.settings.bindings, Action::Descend),
            ..Movement::default()
        };
        self.accumulator += elapsed;
        while self.accumulator >= FIXED_STEP {
            self.accumulator -= FIXED_STEP;
            let controls = Movement {
                jump: self.input.take(Action::Jump),
                ..movement
            };
            if let Some(event) = self.scene.step(controls, FIXED_STEP) {
                self.feedback.react(event, now);
                if matches!(event, PlayerEvent::Died) {
                    self.accumulator = 0.0;
                    self.release_mouse();
                    self.refresh_cursor();
                    break;
                }
            }
        }
        let removed = self.scene.take_removed_drops();
        if let Some(session) = &mut self.net {
            for id in removed {
                session.send_take(id);
            }
        }
    }
}

fn wheel_steps(delta: MouseScrollDelta, scale_factor: f64) -> f32 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => y,
        MouseScrollDelta::PixelDelta(position) => {
            (position.to_logical::<f64>(scale_factor).y / 40.0) as f32
        }
    }
}

fn game_title(backend: Backend, hint: &str) -> String {
    format!("Rustorium — {} — {hint}", backend.name())
}
