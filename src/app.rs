use std::{f32::consts::TAU, sync::Arc, time::Instant};

use anyhow::{Context, Result, bail};
use glam::{Vec2, vec2};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{
        DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent,
    },
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, CursorIcon, Window, WindowId},
};

use crate::{
    camera::Perspective,
    debug::DebugHud,
    feedback::Feedback,
    hud::{
        DeathAction, Hud, HudLayout, Inventory, InventoryDrag, Screen, SettingsMenu, SettingsPage,
    },
    input::Input,
    inventory::Slot,
    launcher::{Choice, Launcher},
    menu::{CharacterCreator, Credits, MainMenu, MenuAction, WorldCreator, WorldMenu},
    player::Movement,
    render::{Backend, Frame, Renderer},
    save::{CharacterProfile, Saves, WorldEntry, WorldProgress},
    scene::{BlockControls, GameMode, PlayerEvent, Scene, Terrain},
    settings::{Action, Button, Settings, Slider},
};

const FIXED_STEP: f32 = 1.0 / 120.0;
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
        if let State::Playing(game) = &self.state
            && !game.occluded
        {
            if game.world_running()
                || matches!(game.hud.screen, Screen::Credits(_))
                || game.feedback.is_animating(game.last_frame)
            {
                game.window.request_redraw();
            } else if matches!(game.hud.screen, Screen::Game)
                && let Some(until) = game.hud.chat.recent_until
                && game.last_frame < until
            {
                if Instant::now() >= until {
                    game.window.request_redraw();
                } else {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(until));
                }
            }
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
    accumulator: f32,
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
        let renderer = pollster::block_on(Renderer::new(window.clone(), backend, &scene.mesh()))
            .with_context(|| format!("initialize {} renderer", backend.name()))?;
        window.set_visible(true);
        window.request_redraw();
        Ok(Self {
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
            accumulator: 0.0,
        })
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
        self.scene = scene;
        self.active_world = Some(world);
        self.renderer.update_world(&self.scene.mesh());
        self.hud.chat = Default::default();
        self.hud.select_hotbar_slot(slot);
        self.feedback.reset();
        self.perspective = Perspective::default();
        self.accumulator = 0.0;
        self.resume_game();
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
            }
        }
        self.close_overlay(resume_play);
    }

    fn layout(&self) -> HudLayout {
        self.renderer
            .hud_layout(self.window.scale_factor(), self.scene.items.is_admin())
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
                                .any(|option| layout.world_creator_mode(option).contains(p)) =>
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
                Screen::WorldCreator(_) => "Создание мира",
                Screen::Settings(_) => "Настройки",
            }
        };
        let hint = match &self.active_world {
            Some(world) => format!("{} — {hint}", world.settings.name),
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
                self.scene.drop_hotbar(self.hud.active_slot, all);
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
        let presented = self.renderer.draw(
            &self.window,
            Frame {
                player: &player,
                hud: &self.hud,
                items: &self.scene.items,
                settings: &self.settings,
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
