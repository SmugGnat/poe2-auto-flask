#![cfg_attr(windows, windows_subsystem = "windows")]
// Slint runs on the main thread. The shared Rust backend owns automation.

#[cfg(windows)]
use std::cell::Cell;
use std::cell::RefCell;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
#[cfg(windows)]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, SystemTime};

use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::{
    CloseRequestResponse, ComponentHandle, ModelRc, PhysicalPosition, PhysicalSize, SharedString,
};

use poe2_auto_flask::launch::LaunchOptions;
#[cfg(any(windows, test))]
use poe2_auto_flask::runtime::{BackendStatus, Connection};
use poe2_auto_flask::{config, game, input, poe1, profiles};
#[cfg(windows)]
mod backend_host;
#[cfg(windows)]
mod desktop;
mod input_ui;
#[cfg(windows)]
mod rules_ui;
#[cfg(windows)]
mod skill_names;
mod tray;
#[cfg(any(windows, test))]
mod updates;

use config::{Config, FlaskConfig, PercentRange, TimeRange};
use game::Game;
use input::AutomationKey;
use poe1::config::{skill_binding, MinimumRarity, NearbyRule, UniqueConditions};
use poe1::types::{FlaskType, UniqueFlask, UTILITY_TYPES};
use profiles::{
    ProfileEdit, ProfileInfo, ProfileStore, SkillSections, WindowGeometry, UI_SCALE_OPTIONS,
};

slint::include_modules!();

fn window_position(geometry: WindowGeometry) -> Option<PhysicalPosition> {
    Some(PhysicalPosition::new(geometry.x?, geometry.y?))
}

fn fit_window_geometry(
    geometry: WindowGeometry,
    origin: PhysicalPosition,
    size: PhysicalSize,
) -> WindowGeometry {
    let width = geometry.width.min(size.width);
    let height = geometry.height.min(size.height);
    let fit = |position: Option<i32>, origin: i32, available: u32| {
        let end = i64::from(origin) + i64::from(available);
        let position = position.map_or(i64::from(origin) + i64::from(available / 2), i64::from);
        position.clamp(i64::from(origin), end) as i32
    };
    let position = window_position(geometry);
    WindowGeometry {
        x: Some(fit(position.map(|p| p.x), origin.x, size.width - width)),
        y: Some(fit(position.map(|p| p.y), origin.y, size.height - height)),
        width,
        height,
    }
}

fn valid_window_geometry(geometry: &WindowGeometry) -> bool {
    (1..=10000).contains(&geometry.width) && (1..=10000).contains(&geometry.height)
}

fn load_window_geometry(store: &mut ProfileStore) -> io::Result<Option<WindowGeometry>> {
    let legacy = store.root().join("window-state.toml");
    let mut geometry = store.settings().ui.window.filter(valid_window_geometry);
    if geometry.is_none() {
        geometry = fs::read_to_string(&legacy)
            .ok()
            .and_then(|text| toml::from_str::<WindowGeometry>(&text).ok())
            .filter(valid_window_geometry);
        if let Some(geometry) = geometry {
            let mut settings = store.settings().ui.clone();
            settings.window = Some(geometry);
            store.save_ui_settings(settings)?;
        }
    }
    // A successful settings save precedes removing the old file. If saving
    // fails, the only copy of the user's placement remains intact.
    if geometry.is_some() {
        let _ = fs::remove_file(legacy);
    }
    Ok(geometry)
}

fn restore_window_geometry(ui: &AppWindow, saved: Option<WindowGeometry>) {
    let window = ui.window();
    let Some(Some((geometry, can_position))) = window.with_winit_window(|native| {
        let initial_size = native.inner_size();
        let geometry = saved.unwrap_or(WindowGeometry {
            x: None,
            y: None,
            width: initial_size.width,
            height: initial_size.height,
        });
        let can_position = native.outer_position().is_ok();
        let monitor = if can_position {
            window_position(geometry).and_then(|position| {
                native.available_monitors().find(|monitor| {
                    let origin = monitor.position();
                    let size = monitor.size();
                    let x = i64::from(position.x) - i64::from(origin.x);
                    let y = i64::from(position.y) - i64::from(origin.y);
                    (0..i64::from(size.width)).contains(&x)
                        && (0..i64::from(size.height)).contains(&y)
                })
            })
        } else {
            None
        };
        let monitor = monitor
            .or_else(|| native.current_monitor())
            .or_else(|| native.primary_monitor())
            .or_else(|| native.available_monitors().next())?;
        let origin = monitor.position();
        let size = monitor.size();
        Some((
            fit_window_geometry(
                geometry,
                PhysicalPosition::new(origin.x, origin.y),
                PhysicalSize::new(size.width, size.height),
            ),
            can_position,
        ))
    }) else {
        return;
    };

    let size = PhysicalSize::new(geometry.width, geometry.height);
    if window.size() != size {
        window.set_size(size);
    }
    if can_position {
        if let Some(position) = window_position(geometry) {
            window.set_position(position);
        }
    }
}

#[cfg(windows)]
fn round_window_corners(window: &slint::Window, last_frame: &Cell<Option<(u32, u32, i32)>>) {
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    window.with_winit_window(|native| {
        if native.is_minimized() == Some(true) {
            return;
        }
        let Ok(handle) = native.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        let size = native.outer_size();
        let diameter = if native.is_maximized() {
            0
        } else {
            (20.0 * native.scale_factor()).round() as i32
        };
        let frame = (size.width, size.height, diameter);
        if last_frame.get() == Some(frame) || size.width == 0 || size.height == 0 {
            return;
        }
        last_frame.set(Some(frame));
        // The region shapes the opaque Win32 window. A successful call takes ownership.
        unsafe {
            let region = if diameter == 0 {
                std::ptr::null_mut()
            } else {
                CreateRoundRectRgn(
                    0,
                    0,
                    size.width as i32,
                    size.height as i32,
                    diameter,
                    diameter,
                )
            };
            // Slint paints the resize; avoid a separate synchronous native
            // erase before that frame, particularly during first mapping.
            if (diameter > 0 && region.is_null()) || SetWindowRgn(hwnd, region, 0) == 0 {
                last_frame.set(None);
                if !region.is_null() {
                    DeleteObject(region);
                }
            }
        }
    });
}

fn bind_window_events(ui: &AppWindow, presentation: Rc<Presentation>) {
    use winit::event::WindowEvent;
    use winit::keyboard::Key;
    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

    let weak = ui.as_weak();
    let visibility_ui = ui.as_weak();
    let mut modifiers = winit::keyboard::ModifiersState::empty();
    let mut input_recorder = input_ui::Recorder::default();
    #[cfg(windows)]
    let last_frame = Cell::new(None);
    ui.window().on_winit_window_event(move |_window, event| {
        if matches!(
            event,
            WindowEvent::Occluded(_) | WindowEvent::Resized(_) | WindowEvent::Focused(true)
        ) {
            if let Some(ui) = visibility_ui.upgrade() {
                let occluded = matches!(event, WindowEvent::Occluded(true));
                let open = ui.window().is_visible() && !_window.is_minimized();
                #[cfg(windows)]
                presentation.set_open(&ui, open);
                presentation.set_active(&ui, open && !occluded);
            }
        }
        if let Some(ui) = visibility_ui.upgrade() {
            match event {
                WindowEvent::Focused(true) | WindowEvent::Occluded(false) => {
                    #[cfg(windows)]
                    desktop::repaint(ui.window());
                    ui.set_dirty_settings(presentation.editor.borrow().is_dirty(&ui));
                }
                #[cfg(windows)]
                WindowEvent::Focused(false) => {
                    let weak = ui.as_weak();
                    let activity = presentation.clone();
                    // WM_ACTIVATE can arrive before Wine's foreground HWND
                    // changes. Check once after the handoff has settled.
                    slint::Timer::single_shot(Duration::from_millis(60), move || {
                        if let Some(ui) = weak.upgrade() {
                            activity.game_focused(&ui);
                        }
                    });
                }
                WindowEvent::MouseInput {
                    state: winit::event::ElementState::Pressed,
                    ..
                }
                | WindowEvent::KeyboardInput { .. }
                    if !ui.get_presentation_active() && !_window.is_minimized() =>
                {
                    presentation.set_active(&ui, true);
                }
                _ => {}
            }
        }
        if let WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } = event
        {
            if let Some(ui) = weak.upgrade() {
                if input_recorder.handle(&ui, event, modifiers) {
                    return EventResult::PreventDefault;
                }
            }
        }
        match event {
            WindowEvent::ModifiersChanged(changed) => modifiers = changed.state(),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state.is_pressed() => {
                let Some(ui) = weak.upgrade() else {
                    return EventResult::Propagate;
                };
                let fields = ui.global::<FieldInputState>();
                let replacement = if fields.get_skill_focused() {
                    // Use the base key for chords such as Shift+1, which normally types '!'.
                    match event.key_without_modifiers() {
                        Key::Character(base) => Some(SharedString::from(base.as_str())),
                        _ => None,
                    }
                } else if fields.get_numeric_focused()
                    && modifiers.is_empty()
                    && !matches!(&event.logical_key, Key::Character(_))
                {
                    numpad_digit(event.physical_key).map(SharedString::from)
                } else {
                    None
                };
                if let Some(text) = replacement {
                    ui.window()
                        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text });
                    return EventResult::PreventDefault;
                }
            }
            #[cfg(windows)]
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                round_window_corners(_window, &last_frame);
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

fn numpad_digit(key: winit::keyboard::PhysicalKey) -> Option<char> {
    use winit::keyboard::{KeyCode, PhysicalKey};
    match key {
        PhysicalKey::Code(KeyCode::Numpad0) => Some('0'),
        PhysicalKey::Code(KeyCode::Numpad1) => Some('1'),
        PhysicalKey::Code(KeyCode::Numpad2) => Some('2'),
        PhysicalKey::Code(KeyCode::Numpad3) => Some('3'),
        PhysicalKey::Code(KeyCode::Numpad4) => Some('4'),
        PhysicalKey::Code(KeyCode::Numpad5) => Some('5'),
        PhysicalKey::Code(KeyCode::Numpad6) => Some('6'),
        PhysicalKey::Code(KeyCode::Numpad7) => Some('7'),
        PhysicalKey::Code(KeyCode::Numpad8) => Some('8'),
        PhysicalKey::Code(KeyCode::Numpad9) => Some('9'),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiskState {
    settings: Option<(u64, SystemTime)>,
    profiles: Vec<(String, u64, SystemTime)>,
    profile_dir: Option<(u64, SystemTime)>,
}

fn disk_file_state(path: &Path) -> Option<(u64, SystemTime)> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

struct Editor {
    #[cfg(windows)]
    rule_selection: rules_ui::Selection,
    #[cfg(windows)]
    binding_owner: Option<rules_ui::BindingOwner>,
    #[cfg(windows)]
    rule_preview: rules_ui::Preview,
    #[cfg(any(windows, test))]
    backend_status: Option<BackendStatus>,
    #[cfg(any(windows, test))]
    presentation_failure: Option<poe2_auto_flask::runtime::ReadFailure>,
    store: ProfileStore,
    game: Game,
    profiles: Vec<ProfileInfo>,
    edit: ProfileEdit,
    saved_config: Config,
    utility: FlaskType,
    observed_disk: DiskState,
    last_window_geometry: Option<WindowGeometry>,
}

impl Editor {
    fn open(root: PathBuf, legacy: &Path) -> io::Result<Self> {
        let (mut store, _) = ProfileStore::open(root, legacy)?;
        let last_window_geometry = load_window_geometry(&mut store)?;
        // run() applies explicit/Steam selection next; backend detection can
        // update this fallback once the editor has no unsaved draft.
        let game = Game::Poe1;
        store.select_game(game)?;
        let profiles = store.list_profiles(game)?;
        let id = store.active_profile_id().to_string();
        let edit = store.profile_for_edit(game, &id)?;
        let saved_config = edit.config.clone();
        let mut editor = Self {
            #[cfg(windows)]
            rule_selection: rules_ui::Selection::default(),
            #[cfg(windows)]
            binding_owner: None,
            #[cfg(windows)]
            rule_preview: rules_ui::Preview::default(),
            #[cfg(any(windows, test))]
            backend_status: None,
            #[cfg(any(windows, test))]
            presentation_failure: None,
            store,
            game,
            profiles,
            edit,
            saved_config,
            utility: UTILITY_TYPES[0],
            observed_disk: DiskState {
                settings: None,
                profiles: Vec::new(),
                profile_dir: None,
            },
            last_window_geometry,
        };
        editor.observed_disk = editor.current_disk_state();
        Ok(editor)
    }

    #[cfg(any(windows, test))]
    fn update_backend_state(&mut self, ui: &AppWindow) {
        if !ui.window().is_visible()
            || ui
                .window()
                .with_winit_window(|w| w.is_minimized() == Some(true))
                .unwrap_or(false)
        {
            return;
        }
        let Some(state) = self.backend_status.clone() else {
            ui.set_life_sampled_threshold(SharedString::default());
            ui.set_mana_sampled_threshold(SharedString::default());
            return;
        };
        if let Some(game) = state.game {
            if game != self.game && self.ensure_clean(ui).is_ok() {
                let result = self.store.select_game(game).and_then(|()| {
                    self.game = game;
                    self.reload_selected()
                });
                match result {
                    Ok(()) => self.update_ui(ui),
                    Err(error) => status_error(ui, format!("Game profile: {error}")),
                }
            }
        }
        self.update_recovery_samples(ui, &state);
        let waiting = state.reason.starts_with("WAITING");
        let connected = state.connection == Connection::Connected;
        let game_name = match state.game.unwrap_or(self.game) {
            Game::Poe1 => "Path of Exile",
            Game::Poe2 => "Path of Exile 2",
        };
        ui.set_backend_game_name(game_name.into());
        ui.set_backend_connected(connected);
        ui.set_backend_failed(
            state.connection == Connection::Failed || state.config_error.is_some(),
        );
        ui.set_backend_enabled(state.connection == Connection::Connected && state.enabled);
        ui.set_choose_game_open(state.connection == Connection::ChoosingGame);
        let reason = state
            .reason
            .strip_prefix("PAUSED (")
            .and_then(|reason| reason.strip_suffix(')'))
            .map(|reason| format!("Paused · {reason}"))
            .unwrap_or_else(|| state.reason.clone());
        let mut connection_detail = match state.connection {
            Connection::Starting => "Starting helper".to_owned(),
            Connection::Waiting => format!("Waiting for {game_name}"),
            Connection::ChoosingGame => "Choose the running game".to_owned(),
            Connection::Validating => "Waiting for game state".to_owned(),
            Connection::Failed => format!("Helper error\n{}", state.reason),
            Connection::Exited => "Game disconnected".to_owned(),
            Connection::Connected => format!("Connected to {game_name}"),
        };
        let error_label = if let Some(error) = &state.config_error {
            connection_detail = format!("Settings could not be loaded\n{error}");
            "Settings could not be loaded"
        } else if state.connection == Connection::Failed {
            "Helper error"
        } else if state.game.is_some_and(|game| game != self.game) {
            "Finish edits to switch game"
        } else {
            ""
        };
        let automation_failure = state.read_failure.as_ref();
        let display_failure = self.presentation_failure.as_ref().filter(|_| connected);
        let failure_detail = |failure: &poe2_auto_flask::runtime::ReadFailure| {
            let mut detail = format!("{}\n{}", failure.stage, failure.reason);
            if let Some(first) = &failure.first_reason {
                detail.push_str(&format!("\nInitial failure: {first}"));
            }
            detail
        };
        if let Some(failure) = automation_failure {
            connection_detail.push_str(&format!(
                "\nGame data unavailable\n{}",
                failure_detail(failure)
            ));
        }
        if let Some(failure) = display_failure {
            connection_detail.push_str(&format!(
                "\nLive display unavailable\n{}",
                failure_detail(failure)
            ));
        }
        let warning = automation_failure
            .filter(|failure| failure.persistent)
            .map(|failure| {
                (
                    if state.enabled {
                        "Automation paused"
                    } else {
                        "Game data unavailable"
                    },
                    failure,
                )
            })
            .or_else(|| {
                display_failure
                    .filter(|failure| failure.persistent)
                    .map(|failure| ("Live display unavailable", failure))
            });
        let warning = warning.filter(|_| error_label.is_empty());
        if warning.is_none() && ui.get_backend_warning() {
            let tooltip = ui.global::<StatusTooltipState>();
            if tooltip.get_text() == ui.get_backend_warning_detail() {
                tooltip.set_visible(false);
            }
        }
        ui.set_backend_warning(warning.is_some());
        ui.set_backend_warning_title(warning.map_or("", |(title, _)| title).into());
        ui.set_backend_warning_reason(
            warning
                .map_or_else(String::new, |(_, failure)| {
                    failure.reason.replace(['\r', '\n'], " ")
                })
                .into(),
        );
        ui.set_backend_warning_detail(status_tooltip(
            &warning.map_or_else(String::new, |(title, failure)| {
                format!("{title}\n{}", failure_detail(failure))
            }),
        ));
        ui.set_backend_error(error_label.into());
        ui.set_backend_detail(status_tooltip(&connection_detail));
        let automation_detail = if state.connection == Connection::Failed {
            "Automation disabled\nThe helper is stopped.".to_owned()
        } else if state.connection != Connection::Connected {
            format!("Automation disabled\n{connection_detail}")
        } else if let Some(failure) = automation_failure {
            format!(
                "Automation {}\n{reason}\n{}",
                if state.enabled {
                    "enabled · paused"
                } else {
                    "disabled"
                },
                failure_detail(failure)
            )
        } else if state.enabled && (state.reason.starts_with("PAUSED") || waiting) {
            format!("Automation enabled\n{reason}")
        } else {
            format!(
                "Automation {}\nPress {} while the game is focused to {}.",
                if state.enabled { "enabled" } else { "disabled" },
                ui.get_automation_key(),
                if state.enabled { "disable" } else { "enable" }
            )
        };
        ui.set_backend_automation_detail(status_tooltip(&automation_detail));
    }

    #[cfg(any(windows, test))]
    fn update_recovery_samples(&self, ui: &AppWindow, state: &BackendStatus) {
        let matches_editor = state.connection == Connection::Connected
            && state.enabled
            && state.game == Some(self.game)
            && state.config_error.is_none()
            && state.read_failure.is_none()
            && state.applied.as_ref().is_some_and(|applied| {
                applied.profile_id.as_deref() == Some(self.edit.info.id.as_str())
                    && applied.config == self.saved_config
            });
        let [life, mana] = state.recovery_thresholds;
        let sample_text = |value: Option<f32>, flask: &FlaskConfig| {
            value
                .filter(|value| {
                    matches_editor
                        && flask.enabled
                        && flask.random_threshold.enabled
                        && (1.0..=99.0).contains(value)
                })
                .map_or_else(SharedString::default, |value| value.to_string().into())
        };
        ui.set_life_sampled_threshold(sample_text(life, &self.saved_config.health));
        ui.set_mana_sampled_threshold(sample_text(mana, &self.saved_config.mana));
    }

    fn update_profile_list(&self, ui: &AppWindow) {
        ui.set_profile_names(profile_labels(&self.profiles));
        ui.set_profile_index(
            self.profiles
                .iter()
                .position(|p| p.id == self.edit.info.id)
                .unwrap_or(0) as i32,
        );
        ui.set_profile_action_index(ui.get_profile_index());
        ui.set_profile_create_source_index(ui.get_profile_index());
        ui.set_profile_action_name(self.edit.info.name.as_str().into());
    }

    fn move_profile(&mut self, ui: &AppWindow, from: usize, to: usize) -> io::Result<()> {
        let (Some(profile), Some(target)) = (self.profiles.get(from), self.profiles.get(to)) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Profile no longer exists",
            ));
        };
        self.store
            .move_profile(self.game, &profile.id, &target.id)?;
        self.profiles = self.store.list_profiles(self.game)?;
        // Updating only the list keeps unsaved fields and the active ID intact.
        self.update_profile_list(ui);
        self.observed_disk.settings = disk_file_state(&self.store.root().join("settings.toml"));
        Ok(())
    }

    fn update_ui(&mut self, ui: &AppWindow) {
        ui.set_app_version(poe2_auto_flask::VERSION.into());
        ui.set_profile_rename_open(false);
        ui.set_profile_create_open(false);
        ui.set_profile_create_duplicate(false);
        ui.set_profile_delete_open(false);
        ui.set_profile_reset_open(false);
        self.observed_disk = self.current_disk_state();
        ui.set_game_index(if self.game == Game::Poe1 { 0 } else { 1 });
        if self.game == Game::Poe2 && ui.get_page() == 1 {
            ui.set_page(0);
        }
        self.update_profile_list(ui);
        ui.set_profile_id(self.edit.info.id.as_str().into());
        ui.set_profile_display(self.edit.info.name.as_str().into());
        ui.set_config_location(self.store.root().display().to_string().into());
        ui.set_rename_to(self.edit.info.name.as_str().into());
        ui.set_utility_names(ModelRc::from(
            UTILITY_TYPES.map(|kind| SharedString::from(kind.name())),
        ));
        ui.set_utility_index(
            UTILITY_TYPES
                .iter()
                .position(|x| *x == self.utility)
                .unwrap_or(0) as i32,
        );
        self.update_values(ui);
        ui.set_dirty_settings(false);
    }

    fn update_values(&self, ui: &AppWindow) {
        let c = &self.edit.config;
        ui.set_automation_key(self.store.settings().automation_key.label().into());
        ui.set_hideout(c.general.enable_in_hideout);
        ui.set_life_enabled(c.health.enabled);
        ui.set_life_threshold(c.health.threshold_percent.to_string().into());
        ui.set_life_advanced(recovery_advanced(c.health));
        ui.set_life_expanded(self.store.settings().ui.life_expanded);
        ui.set_life_sampled_threshold(SharedString::default());
        ui.set_mana_enabled(c.mana.enabled);
        ui.set_mana_threshold(c.mana.threshold_percent.to_string().into());
        ui.set_mana_advanced(recovery_advanced(c.mana));
        ui.set_mana_expanded(self.store.settings().ui.mana_expanded);
        ui.set_mana_sampled_threshold(SharedString::default());
        ui.set_hide_on_close(self.store.settings().ui.hide_to_tray_on_close);
        let scale_index = UI_SCALE_OPTIONS
            .iter()
            .position(|&scale| scale == self.store.settings().ui.scale_percent)
            .unwrap_or_default() as i32;
        ui.set_ui_scale_index(scale_index);
        let sections = self.store.settings().ui.skills;
        ui.set_molten_expanded(sections.molten_shell_expanded);
        ui.set_blood_expanded(sections.blood_rage_expanded);
        ui.set_offering_expanded(sections.spirit_offering_expanded);
        ui.set_bone_offering_expanded(sections.bone_offering_expanded);
        ui.set_steel_expanded(sections.steelskin_expanded);
        ui.set_bladefall_expanded(sections.bladefall_of_trarthus_expanded);
        ui.set_convocation_expanded(sections.convocation_expanded);
        ui.set_focus_expanded(sections.focus_expanded);
        ui.set_immortal_expanded(sections.immortal_call_expanded);
        ui.set_quicksilver_ms((c.poe1.quicksilver_min_run_ms as i32).to_string().into());
        ui.set_writhing_enabled(c.poe1.unique.writhing_jar);
        let writhing = c
            .poe1
            .unique_conditions
            .get(&UniqueFlask::WrithingJar)
            .and_then(|entry| entry.nearby);
        let writhing_rule = writhing.unwrap_or_default();
        ui.set_writhing_nearby(writhing.is_some_and(|rule| rule.enabled));
        ui.set_writhing_radius(f32::from(writhing_rule.radius));
        ui.set_writhing_count((writhing_rule.minimum_count as i32).to_string().into());
        ui.set_writhing_rarity(rarity_index(writhing_rule.minimum_rarity));
        let ms = &c.poe1.skills.molten_shell;
        ui.set_molten_enabled(ms.enabled);
        ui.set_molten_key(ms.key.as_str().into());
        ui.set_molten_life((ms.threshold_percent as i32).to_string().into());
        ui.set_molten_shield(ms.shield_threshold_percent.to_string().into());
        let steel = &c.poe1.skills.steelskin;
        ui.set_steel_enabled(steel.enabled);
        ui.set_steel_key(steel.key.as_str().into());
        ui.set_steel_life(steel.threshold_percent.to_string().into());
        ui.set_steel_shield(steel.shield_threshold_percent.to_string().into());
        let call = &c.poe1.skills.immortal_call;
        ui.set_immortal_enabled(call.enabled);
        ui.set_immortal_key(call.key.as_str().into());
        ui.set_immortal_life(call.threshold_percent.to_string().into());
        ui.set_immortal_shield(call.shield_threshold_percent.to_string().into());
        let bladefall = &c.poe1.skills.bladefall_of_trarthus;
        ui.set_bladefall_enabled(bladefall.enabled);
        ui.set_bladefall_key(bladefall.key.as_str().into());
        let convocation = &c.poe1.skills.convocation;
        ui.set_convocation_enabled(convocation.enabled);
        ui.set_convocation_key(convocation.key.as_str().into());
        let focus = &c.poe1.skills.focus;
        ui.set_focus_enabled(focus.enabled);
        ui.set_focus_key(focus.key.as_str().into());
        ui.set_focus_life(focus.threshold_percent.to_string().into());
        ui.set_focus_shield(focus.shield_threshold_percent.to_string().into());
        let blood = &c.poe1.skills.blood_rage;
        ui.set_blood_enabled(blood.enabled);
        ui.set_blood_key(blood.key.as_str().into());
        ui.set_blood_life((blood.min_life_percent as i32).to_string().into());
        ui.set_blood_nearby(blood.require_nearby_monsters);
        ui.set_blood_radius(f32::from(blood.nearby_radius));
        ui.set_blood_count((blood.nearby_minimum_count as i32).to_string().into());
        let offering = &c.poe1.skills.spirit_offering;
        ui.set_offering_enabled(offering.enabled);
        ui.set_offering_key(offering.key.as_str().into());
        ui.set_offering_radius(f32::from(offering.nearby_radius));
        ui.set_offering_count((offering.nearby_minimum_count as i32).to_string().into());
        let bone = &c.poe1.skills.bone_offering;
        ui.set_bone_offering_enabled(bone.enabled);
        ui.set_bone_offering_key(bone.key.as_str().into());
        ui.set_bone_offering_radius(f32::from(bone.nearby_radius));
        ui.set_bone_offering_count(bone.nearby_minimum_count.to_string().into());
        self.update_utility(ui);
        #[cfg(windows)]
        rules_ui::refresh(self, ui);
    }

    fn update_utility(&self, ui: &AppWindow) {
        let config = &self.edit.config.poe1;
        ui.set_utility_enabled_entries(ModelRc::from(
            UTILITY_TYPES.map(|kind| config.utility.enabled(kind)),
        ));
        ui.set_utility_enabled(config.utility.enabled(self.utility));
        let nearby = config.nearby.get(&self.utility).copied();
        let rule = nearby.unwrap_or_default();
        ui.set_utility_nearby(nearby.is_some_and(|rule| rule.enabled));
        ui.set_utility_radius(f32::from(rule.radius));
        ui.set_utility_count((rule.minimum_count as i32).to_string().into());
        ui.set_utility_rarity(rarity_index(rule.minimum_rarity));
    }

    fn collect_utility(&mut self, ui: &AppWindow) -> io::Result<()> {
        // Commit the old flask's draft before the selector changes. Work on
        // a clone so invalid inputs cannot partially mutate the profile.
        let mut proposed = self.edit.config.clone();
        apply_selected_utility(&mut proposed, self.utility, ui)?;
        self.edit.config = proposed;
        Ok(())
    }

    fn change_utility(&mut self, ui: &AppWindow, index: usize) -> io::Result<bool> {
        let next = *UTILITY_TYPES
            .get(index)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Unknown utility flask"))?;
        if next == self.utility {
            return Ok(false);
        }

        self.collect_utility(ui)?;
        self.utility = next;
        // The Slint selection is read-only until this method accepts it.
        // Only now reveal the chosen flask's own enabled/nearby/radius/rule.
        ui.set_utility_index(index as i32);
        self.update_utility(ui);
        Ok(true)
    }

    fn snapshot(&self, ui: &AppWindow) -> io::Result<Config> {
        let draft = self.collect_draft(ui)?;
        let validation = draft.validate(self.game);
        #[cfg(windows)]
        if validation.is_err() {
            rules_ui::check_edited_binding(&draft, self.binding_owner.as_ref())?;
        }
        validation?;
        Ok(draft)
    }

    fn collect_draft(&self, ui: &AppWindow) -> io::Result<Config> {
        let mut c = self.edit.config.clone();
        let life_options = ui.get_life_advanced();
        apply_recovery_config(
            &mut c.health,
            "Life",
            ui.get_life_enabled(),
            &ui.get_life_threshold(),
            &life_options,
        )?;
        if c.health.enabled {
            c.health.critical_enabled = life_options.critical_enabled;
            if life_options.critical_enabled {
                c.health.critical_percent =
                    parse_percent(&life_options.critical_percent, "Critical Life")?;
            }
        }
        apply_recovery_config(
            &mut c.mana,
            "Mana",
            ui.get_mana_enabled(),
            &ui.get_mana_threshold(),
            &ui.get_mana_advanced(),
        )?;
        c.general.enable_in_hideout = ui.get_hideout();
        if self.game == Game::Poe1 {
            apply_selected_utility(&mut c, self.utility, ui)?;
            if c.poe1.utility.quicksilver {
                let running =
                    parse_integer(&ui.get_quicksilver_ms(), "Quicksilver running", 0, 5000)?;
                if running != 0 && running < 100 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Quicksilver running must be 0 or 100–5000 ms",
                    ));
                }
                c.poe1.quicksilver_min_run_ms = running as u64;
            }
            c.poe1.unique.writhing_jar = ui.get_writhing_enabled();
            let gate = ui.get_writhing_nearby();
            if gate && c.poe1.unique.writhing_jar {
                c.poe1.unique_conditions.insert(
                    UniqueFlask::WrithingJar,
                    UniqueConditions {
                        nearby: Some(NearbyRule {
                            enabled: gate,
                            radius: ui.get_writhing_radius() as u16,
                            minimum_count: parse_integer(
                                &ui.get_writhing_count(),
                                "Writhing Jar enemies",
                                1,
                                512,
                            )? as u16,
                            minimum_rarity: rarity(ui.get_writhing_rarity()),
                        }),
                    },
                );
            } else if let Some(rule) = c
                .poe1
                .unique_conditions
                .get_mut(&UniqueFlask::WrithingJar)
                .and_then(|entry| entry.nearby.as_mut())
            {
                rule.enabled = gate;
            }
            let ms = &mut c.poe1.skills.molten_shell;
            ms.enabled = ui.get_molten_enabled();
            if ms.enabled {
                update_skill_key(&mut ms.key, &ui.get_molten_key());
                ms.threshold_percent =
                    parse_integer(&ui.get_molten_life(), "Molten Shell Life", 1, 99)? as u8;
                ms.shield_threshold_percent =
                    parse_integer(&ui.get_molten_shield(), "Molten Shell Shield", 0, 99)? as u8;
            }

            let steel = &mut c.poe1.skills.steelskin;
            steel.enabled = ui.get_steel_enabled();
            if steel.enabled {
                update_skill_key(&mut steel.key, &ui.get_steel_key());
                steel.threshold_percent =
                    parse_integer(&ui.get_steel_life(), "Steelskin Life", 1, 99)? as u8;
                steel.shield_threshold_percent =
                    parse_integer(&ui.get_steel_shield(), "Steelskin Shield", 0, 99)? as u8;
            }
            let call = &mut c.poe1.skills.immortal_call;
            call.enabled = ui.get_immortal_enabled();
            if call.enabled {
                update_skill_key(&mut call.key, &ui.get_immortal_key());
                call.threshold_percent =
                    parse_integer(&ui.get_immortal_life(), "Immortal Call Life", 1, 99)? as u8;
                call.shield_threshold_percent =
                    parse_integer(&ui.get_immortal_shield(), "Immortal Call Shield", 0, 99)? as u8;
            }
            let bladefall = &mut c.poe1.skills.bladefall_of_trarthus;
            bladefall.enabled = ui.get_bladefall_enabled();
            if bladefall.enabled {
                update_skill_key(&mut bladefall.key, &ui.get_bladefall_key());
            }
            let convocation = &mut c.poe1.skills.convocation;
            convocation.enabled = ui.get_convocation_enabled();
            if convocation.enabled {
                update_skill_key(&mut convocation.key, &ui.get_convocation_key());
            }

            let focus = &mut c.poe1.skills.focus;
            focus.enabled = ui.get_focus_enabled();
            if focus.enabled {
                update_skill_key(&mut focus.key, &ui.get_focus_key());
                focus.threshold_percent =
                    parse_integer(&ui.get_focus_life(), "Focus Life", 0, 99)? as u8;
                focus.shield_threshold_percent =
                    parse_integer(&ui.get_focus_shield(), "Focus Shield", 0, 99)? as u8;
            }

            let blood = &mut c.poe1.skills.blood_rage;
            blood.enabled = ui.get_blood_enabled();
            if blood.enabled {
                update_skill_key(&mut blood.key, &ui.get_blood_key());
                blood.min_life_percent =
                    parse_integer(&ui.get_blood_life(), "Blood Rage Life", 1, 100)? as u8;
                blood.require_nearby_monsters = ui.get_blood_nearby();
                if blood.require_nearby_monsters {
                    blood.nearby_radius = ui.get_blood_radius() as u16;
                    blood.nearby_minimum_count =
                        parse_integer(&ui.get_blood_count(), "Blood Rage enemies", 1, 512)? as u16;
                }
            }

            let offering = &mut c.poe1.skills.spirit_offering;
            offering.enabled = ui.get_offering_enabled();
            if offering.enabled {
                update_skill_key(&mut offering.key, &ui.get_offering_key());
                offering.nearby_radius = ui.get_offering_radius() as u16;
                offering.nearby_minimum_count =
                    parse_integer(&ui.get_offering_count(), "Spirit Offering corpses", 1, 512)?
                        as u16;
            }
            let bone = &mut c.poe1.skills.bone_offering;
            bone.enabled = ui.get_bone_offering_enabled();
            if bone.enabled {
                update_skill_key(&mut bone.key, &ui.get_bone_offering_key());
                bone.nearby_radius = ui.get_bone_offering_radius() as u16;
                bone.nearby_minimum_count = parse_integer(
                    &ui.get_bone_offering_count(),
                    "Bone Offering corpses",
                    1,
                    512,
                )? as u16;
            }
        }
        Ok(c)
    }

    fn is_dirty(&self, ui: &AppWindow) -> bool {
        self.snapshot(ui).map_or(true, |c| c != self.saved_config)
    }

    fn ensure_clean(&self, ui: &AppWindow) -> io::Result<()> {
        if self.snapshot(ui)? != self.saved_config {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Unsaved settings. Use Save or Discard before switching profiles.",
            ))
        } else {
            Ok(())
        }
    }

    /// The single profile-switch path used by the UI and regression tests.
    fn switch_profile(&mut self, index: usize) -> io::Result<bool> {
        let selected = self
            .profiles
            .get(index)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Profile no longer exists"))?
            .id
            .clone();
        if selected == self.edit.info.id {
            return Ok(false);
        }
        self.store.activate_profile(self.game, &selected)?;
        self.reload_selected()?;
        Ok(true)
    }

    // A profile change must always validate the currently edited UI state.
    // Read the selected profile and rebind *every* displayed setting together.
    fn change_profile(&mut self, ui: &AppWindow, index: usize) -> io::Result<bool> {
        self.ensure_clean(ui)?;
        let switched = self.switch_profile(index)?;
        if switched {
            self.update_ui(ui);
        }
        Ok(switched)
    }

    fn reset_profile(&mut self, ui: &AppWindow, index: usize) -> io::Result<()> {
        let target = self.profiles.get(index).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Selected profile no longer exists",
            )
        })?;
        let is_active = target.id == self.edit.info.id;
        let mut reset = if is_active {
            self.edit.clone()
        } else {
            self.store.profile_for_edit(self.game, &target.id)?
        };
        reset.config = Config::default();
        self.store.save_edited(reset)?;
        if is_active {
            self.edit = self.store.profile_for_edit(self.game, &target.id)?;
            self.saved_config = self.edit.config.clone();
            self.update_values(ui);
            ui.set_dirty_settings(false);
        }
        self.observed_disk = self.current_disk_state();
        ui.set_profile_reset_open(false);
        Ok(())
    }

    fn reload_selected(&mut self) -> io::Result<()> {
        self.profiles = self.store.list_profiles(self.game)?;
        self.edit = self
            .store
            .profile_for_edit(self.game, self.store.active_profile_id())?;
        self.saved_config = self.edit.config.clone();
        self.utility = UTILITY_TYPES[0];
        #[cfg(windows)]
        {
            self.rule_selection = rules_ui::Selection::default();
            self.binding_owner = None;
        }
        self.observed_disk = self.current_disk_state();
        Ok(())
    }

    fn save_window_geometry(&mut self, ui: &AppWindow) -> io::Result<()> {
        let window = ui.window();
        if !window.is_visible() {
            return Ok(());
        }
        let Some(Some(geometry)) = window.with_winit_window(|native| {
            if native.is_minimized() == Some(true) || native.is_maximized() {
                return None;
            }
            let size = native.inner_size();
            if size.width == 0 || size.height == 0 {
                return None;
            }
            // Wayland leaves placement to the compositor. Keep any coordinates
            // saved by a previous Windows/X11 session and update the size.
            let position = native
                .outer_position()
                .ok()
                .map(|position| PhysicalPosition::new(position.x, position.y))
                .or_else(|| self.last_window_geometry.and_then(window_position));
            Some(WindowGeometry {
                x: position.map(|position| position.x),
                y: position.map(|position| position.y),
                width: size.width,
                height: size.height,
            })
        }) else {
            return Ok(());
        };
        // Leave external settings untouched until the editor can reconcile
        // them. Profile drafts must not be discarded just to save placement.
        if disk_file_state(&self.store.root().join("settings.toml")) != self.observed_disk.settings
        {
            return Ok(());
        }
        self.persist_window_geometry(geometry)
    }

    fn persist_window_geometry(&mut self, geometry: WindowGeometry) -> io::Result<()> {
        if self.last_window_geometry == Some(geometry) {
            return Ok(());
        }
        let mut settings = self.store.settings().ui.clone();
        settings.window = Some(geometry);
        self.store.save_ui_settings(settings)?;
        self.last_window_geometry = Some(geometry);
        // Do not acknowledge unrelated profile edits that happened on disk.
        self.observed_disk.settings = disk_file_state(&self.store.root().join("settings.toml"));
        Ok(())
    }

    fn current_disk_state(&self) -> DiskState {
        let root = self.store.root();
        let profiles_dir = root.join("profiles");
        let mut profiles = Vec::new();
        if let Ok(entries) = fs::read_dir(&profiles_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|ext| ext != "toml") {
                    continue;
                }
                let Some((len, modified)) = disk_file_state(&path) else {
                    continue;
                };
                profiles.push((
                    entry.file_name().to_string_lossy().into_owned(),
                    len,
                    modified,
                ));
            }
        }
        profiles.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        DiskState {
            settings: disk_file_state(&root.join("settings.toml")),
            profiles,
            profile_dir: disk_file_state(&profiles_dir),
        }
    }

    // Poll metadata only. Parse TOML only when an external file actually
    // changes, and never overwrite unsaved in-memory settings or a profile
    // name currently being edited. There is intentionally no manual Reload.
    fn refresh_if_external(&mut self, ui: &AppWindow) -> io::Result<bool> {
        if self.current_disk_state() == self.observed_disk {
            return Ok(false);
        }
        if ui.get_profile_rename_open()
            || ui.get_profile_create_open()
            || ui.get_profile_delete_open()
            || ui.get_profile_reset_open()
            || self.ensure_clean(ui).is_err()
        {
            return Ok(false);
        }
        let root = self.store.root().to_path_buf();
        let (mut fresh, _) = ProfileStore::open(root.clone(), &root.join("config.toml"))?;
        fresh.select_game(self.game)?;
        self.store = fresh;
        self.reload_selected()?;
        self.update_ui(ui);
        Ok(true)
    }
}

// Keep the spelling in an existing profile when the field has not changed.
fn update_skill_key(saved: &mut String, text: &str) {
    let key = text.trim();
    if saved.trim() != key {
        *saved = key.to_owned();
    }
}

fn format_skill_key(
    text: SharedString,
    shift: bool,
    control: bool,
    alt: bool,
    meta: bool,
) -> SharedString {
    use slint::platform::Key;

    let modifier = match (shift, control, alt, meta) {
        (false, false, false, false) => "",
        (true, false, false, false) => "Shift+",
        (false, true, false, false) => "Ctrl+",
        (false, false, true, false) => "Alt+",
        _ => return SharedString::default(),
    };
    let key = match text.as_str() {
        "Right Click" | "Middle Click" => text.to_string(),
        _ => {
            let mut chars = text.chars();
            let (Some(key), None) = (chars.next(), chars.next()) else {
                return SharedString::default();
            };
            if key.is_ascii_alphanumeric() {
                key.to_ascii_uppercase().to_string()
            } else if (char::from(Key::F1)..=char::from(Key::F12)).contains(&key) {
                format!("F{}", u32::from(key) - u32::from(char::from(Key::F1)) + 1)
            } else {
                return SharedString::default();
            }
        }
    };
    skill_binding(&format!("{modifier}{key}"), "Keybind").map_or_else(
        |_| SharedString::default(),
        |binding| binding.label().into(),
    )
}

fn bind_field_input(ui: &AppWindow) {
    let fields = ui.global::<FieldInputState>();
    fields.on_format_binding(format_skill_key);
    fields.on_format_input(input_ui::format_binding);
    fields.on_valid_number_text(|text, decimal| {
        let mut separator_seen = false;
        text.bytes().all(|byte| {
            if byte.is_ascii_digit() {
                true
            } else if decimal && !separator_seen && matches!(byte, b'.' | b',') {
                separator_seen = true;
                true
            } else {
                false
            }
        })
    });
}

fn apply_selected_utility(c: &mut Config, utility: FlaskType, ui: &AppWindow) -> io::Result<()> {
    let flask_enabled = ui.get_utility_enabled();
    set_utility(&mut c.poe1.utility, utility, flask_enabled);
    let nearby = ui.get_utility_nearby();
    if flask_enabled && nearby {
        c.poe1.nearby.insert(
            utility,
            NearbyRule {
                enabled: true,
                radius: ui.get_utility_radius() as u16,
                minimum_count: parse_integer(&ui.get_utility_count(), "Utility enemies", 1, 512)?
                    as u16,
                minimum_rarity: rarity(ui.get_utility_rarity()),
            },
        );
    } else if let Some(rule) = c.poe1.nearby.get_mut(&utility) {
        rule.enabled = nearby;
    }
    Ok(())
}

fn rarity(index: i32) -> MinimumRarity {
    match index {
        1 => MinimumRarity::Magic,
        2 => MinimumRarity::Rare,
        3 => MinimumRarity::Unique,
        _ => MinimumRarity::Normal,
    }
}
fn rarity_index(value: MinimumRarity) -> i32 {
    match value {
        MinimumRarity::Normal => 0,
        MinimumRarity::Magic => 1,
        MinimumRarity::Rare => 2,
        MinimumRarity::Unique => 3,
    }
}
fn recovery_advanced(flask: FlaskConfig) -> RecoveryAdvanced {
    RecoveryAdvanced {
        random_enabled: flask.random_threshold.enabled,
        random_min: flask.random_threshold.min.to_string().into(),
        random_max: flask.random_threshold.max.to_string().into(),
        delay_enabled: flask.reaction_delay.enabled,
        delay_min: flask.reaction_delay.min_ms.to_string().into(),
        delay_max: flask.reaction_delay.max_ms.to_string().into(),
        repeat_enabled: flask.repeat_interval.enabled,
        repeat_min: flask.repeat_interval.min_ms.to_string().into(),
        repeat_max: flask.repeat_interval.max_ms.to_string().into(),
        critical_enabled: flask.critical_enabled,
        critical_percent: flask.critical_percent.to_string().into(),
    }
}

fn apply_recovery_config(
    flask: &mut FlaskConfig,
    label: &str,
    enabled: bool,
    fixed_threshold: &str,
    options: &RecoveryAdvanced,
) -> io::Result<()> {
    flask.enabled = enabled;
    if !enabled {
        return Ok(());
    }
    flask.random_threshold.enabled = options.random_enabled;
    if options.random_enabled {
        let min = parse_percent(&options.random_min, &format!("{label} random minimum"))?;
        let max = parse_percent(&options.random_max, &format!("{label} random maximum"))?;
        validate_range_order(min, max, &format!("{label} Random Threshold"))?;
        flask.random_threshold = PercentRange {
            enabled: true,
            min,
            max,
        };
    } else {
        flask.threshold_percent = parse_percent(fixed_threshold, label)?;
    }
    flask.reaction_delay.enabled = options.delay_enabled;
    if options.delay_enabled {
        flask.reaction_delay = parse_recovery_time(
            &options.delay_min,
            &options.delay_max,
            &format!("{label} Reaction Delay"),
            0,
            10_000,
        )?;
    }
    flask.repeat_interval.enabled = options.repeat_enabled;
    if options.repeat_enabled {
        flask.repeat_interval = parse_recovery_time(
            &options.repeat_min,
            &options.repeat_max,
            &format!("{label} Repeat Interval"),
            100,
            300_000,
        )?;
    }
    Ok(())
}

fn parse_recovery_time(
    minimum: &str,
    maximum: &str,
    name: &str,
    floor: u32,
    ceiling: u32,
) -> io::Result<TimeRange> {
    let min_ms = parse_integer(minimum, &format!("{name} minimum"), floor, ceiling)?;
    let max_ms = parse_integer(maximum, &format!("{name} maximum"), floor, ceiling)?;
    validate_range_order(min_ms, max_ms, name)?;
    Ok(TimeRange {
        enabled: true,
        min_ms,
        max_ms,
    })
}

fn validate_range_order<T: PartialOrd>(minimum: T, maximum: T, name: &str) -> io::Result<()> {
    if minimum <= maximum {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} minimum must be at most its maximum"),
        ))
    }
}

fn parse_percent(text: &str, label: &str) -> io::Result<f32> {
    let value: f32 = text.trim().replace(',', ".").parse().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} threshold must be a number between 1 and 99"),
        )
    })?;
    if !value.is_finite() || !(1.0..=99.0).contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} threshold must be between 1 and 99"),
        ));
    }
    Ok(value)
}

fn parse_integer(text: &str, name: &str, min: u32, max: u32) -> io::Result<u32> {
    let value: u32 = text.trim().parse().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} must be a whole number ({min}–{max})"),
        )
    })?;
    if !(min..=max).contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} must be {min}–{max}"),
        ));
    }
    Ok(value)
}

fn set_utility(c: &mut poe1::config::Poe1UtilityConfig, kind: FlaskType, enabled: bool) {
    match kind {
        FlaskType::Quicksilver => c.quicksilver = enabled,
        FlaskType::Granite => c.granite = enabled,
        FlaskType::Quartz => c.quartz = enabled,
        FlaskType::Diamond => c.diamond = enabled,
        FlaskType::Jade => c.jade = enabled,
        FlaskType::Silver => c.silver = enabled,
        FlaskType::Basalt => c.basalt = enabled,
        FlaskType::Stibnite => c.stibnite = enabled,
        FlaskType::Sulphur => c.sulphur = enabled,
        FlaskType::Ruby => c.ruby = enabled,
        FlaskType::Sapphire => c.sapphire = enabled,
        FlaskType::Topaz => c.topaz = enabled,
        FlaskType::Amethyst => c.amethyst = enabled,
        FlaskType::Bismuth => c.bismuth = enabled,
        FlaskType::Aquamarine => c.aquamarine = enabled,
        FlaskType::Gold => c.gold = enabled,
        FlaskType::Corundum => c.corundum = enabled,
        FlaskType::Iron => c.iron = enabled,
        _ => {}
    }
}

fn profile_labels(profiles: &[ProfileInfo]) -> ModelRc<SharedString> {
    ModelRc::from(
        profiles
            .iter()
            .map(|p| p.name.as_str().into())
            .collect::<Vec<SharedString>>()
            .as_slice(),
    )
}

fn status(ui: &AppWindow, value: impl AsRef<str>) {
    ui.set_error_line("".into());
    ui.set_status_line(value.as_ref().into());
}

// Keep standard tooltips compact enough to fit beside the sidebar status.
#[cfg(any(windows, test))]
fn status_tooltip(text: &str) -> slint::SharedString {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && line.chars().count() + word.chars().count() + 1 > 56 {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            for character in word.chars() {
                if line.chars().count() == 56 {
                    lines.push(std::mem::take(&mut line));
                }
                line.push(character);
            }
        }
        lines.push(line);
    }
    if lines.len() > 3 {
        lines.truncate(3);
        lines.last_mut().unwrap().push('…');
    }
    lines.join("\n").into()
}

fn status_error(ui: &AppWindow, value: impl AsRef<str>) {
    ui.set_status_line("".into());
    ui.set_error_line(value.as_ref().into());
}

fn linux_config_dir() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("poe2-auto-flask"))
}

#[cfg(windows)]
fn wine_host_path(path: &Path) -> Option<PathBuf> {
    let path = path.to_string_lossy();
    path.starts_with('/')
        .then(|| PathBuf::from(format!("Z:{}", path.replace('/', "\\"))))
}

fn profile_root(explicit: Option<PathBuf>, #[cfg(windows)] legacy: &Path) -> io::Result<PathBuf> {
    // A single root is shared by both games. The AppImage launcher maps
    // its XDG directory through Wine's Z: drive for the Windows helper.
    let requested = explicit.or_else(|| {
        env::var_os("POE2_AUTO_FLASK_PROFILE_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    });
    if let Some(path) = requested {
        #[cfg(windows)]
        if let Some(wine_path) = wine_host_path(&path) {
            return Ok(wine_path);
        }
        return Ok(path);
    }
    #[cfg(windows)]
    {
        // Prefer a visible Unix XDG path whenever Wine inherits the Linux
        // environment, even if the launcher was started outside Steam.
        if let Some(path) = linux_config_dir().and_then(|path| wine_host_path(&path)) {
            return Ok(path);
        }
        if env::var_os("STEAM_COMPAT_DATA_PATH").is_some()
            || env::var_os("WINEPREFIX").is_some()
            || env::var_os("WINELOADERNOEXEC").is_some()
        {
            // Never silently create a second store in the prefix's APPDATA.
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Cannot locate the Linux XDG config directory. Set HOME/XDG_CONFIG_HOME or pass --config-dir.",
            ));
        }
        Ok(env::var_os("APPDATA")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .map(|p| p.join("poe2-auto-flask"))
            .unwrap_or_else(|| legacy.parent().unwrap_or(Path::new(".")).to_path_buf()))
    }
    #[cfg(not(windows))]
    {
        linux_config_dir().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Cannot locate the XDG config directory. Set HOME/XDG_CONFIG_HOME or pass --config-dir.",
            )
        })
    }
}

fn bind_profile_editor(window: &AppWindow, editor: &Rc<RefCell<Editor>>) {
    bind_field_input(window);
    #[cfg(windows)]
    rules_ui::bind(window, editor);
    let scale_choices = UI_SCALE_OPTIONS
        .map(|scale| scale.map_or_else(|| "System".into(), |n| format!("{n}%").into()));
    window.set_ui_scale_choices(ModelRc::from(scale_choices.as_slice()));
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_save_ui_scale(move |index| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let Some(&scale) = UI_SCALE_OPTIONS.get(index as usize) else {
                return;
            };
            let mut editor = state.borrow_mut();
            let mut settings = editor.store.settings().ui.clone();
            if settings.scale_percent == scale {
                return;
            }
            settings.scale_percent = scale;
            match editor.store.save_ui_settings(settings) {
                Ok(()) => {
                    editor.observed_disk.settings =
                        disk_file_state(&editor.store.root().join("settings.toml"));
                    ui.set_ui_scale_index(index);
                    status(&ui, "Saved");
                }
                Err(error) => status_error(&ui, format!("UI scale could not be saved: {error}")),
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_save_recovery_sections(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let mut editor = state.borrow_mut();
            let previous = &editor.store.settings().ui;
            let mut settings = previous.clone();
            settings.life_expanded = ui.get_life_expanded();
            settings.mana_expanded = ui.get_mana_expanded();
            if settings == *previous {
                return;
            }
            let (life, mana) = (previous.life_expanded, previous.mana_expanded);
            match editor.store.save_ui_settings(settings) {
                Ok(()) => {
                    editor.observed_disk.settings =
                        disk_file_state(&editor.store.root().join("settings.toml"));
                }
                Err(error) => {
                    ui.set_life_expanded(life);
                    ui.set_mana_expanded(mana);
                    status_error(&ui, format!("Recovery layout: {error}"));
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_save_skill_sections(move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let result = (|| -> io::Result<()> {
                let mut editor = state.borrow_mut();
                let sections = SkillSections {
                    molten_shell_expanded: ui.get_molten_expanded(),
                    blood_rage_expanded: ui.get_blood_expanded(),
                    spirit_offering_expanded: ui.get_offering_expanded(),
                    bone_offering_expanded: ui.get_bone_offering_expanded(),
                    steelskin_expanded: ui.get_steel_expanded(),
                    bladefall_of_trarthus_expanded: ui.get_bladefall_expanded(),
                    convocation_expanded: ui.get_convocation_expanded(),
                    focus_expanded: ui.get_focus_expanded(),
                    immortal_call_expanded: ui.get_immortal_expanded(),
                };
                if editor.store.settings().ui.skills == sections {
                    return Ok(());
                }
                let mut settings = editor.store.settings().ui.clone();
                settings.skills = sections;
                editor.store.save_ui_settings(settings)?;
                editor.observed_disk.settings =
                    disk_file_state(&editor.store.root().join("settings.toml"));
                Ok(())
            })();
            if let Err(error) = result {
                status_error(&ui, format!("Skill layout: {error}"));
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_profile_draft_changed(move || {
            if let Some(ui) = weak.upgrade() {
                let editor = state.borrow();
                ui.set_dirty_settings(editor.is_dirty(&ui));
                #[cfg(windows)]
                if ui.get_page() == 1 {
                    rules_ui::update_preset_error(&editor, &ui);
                }
            }
        });
    }
    #[cfg(windows)]
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_preset_toggled(move |name, enabled| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let mut editor = state.borrow_mut();
            if enabled {
                editor.binding_owner = Some(rules_ui::BindingOwner::Preset(name));
            }
            rules_ui::update_preset_error(&editor, &ui);
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_reset_profile(move || {
            if let Some(ui) = weak.upgrade() {
                let index = ui.get_profile_action_index() as usize;
                match state.borrow_mut().reset_profile(&ui, index) {
                    Ok(()) => status(&ui, "Profile reset to defaults"),
                    Err(e) => status_error(&ui, format!("Reset failed: {e}")),
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_save_automation_key(move |name| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let result = (|| -> io::Result<AutomationKey> {
                let key = AutomationKey::parse(&name)?;
                let mut editor = state.borrow_mut();
                if key != editor.store.settings().automation_key {
                    editor.store.save_automation_key(key)?;
                    editor.observed_disk = editor.current_disk_state();
                }
                Ok(key)
            })();
            match result {
                Ok(key) => {
                    ui.set_automation_key(key.label().into());
                    status(
                        &ui,
                        format!("Saved · Press {} in game to enable automation", key.label()),
                    );
                }
                Err(error) => status_error(&ui, error.to_string()),
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_save_settings(move || {
            if let Some(ui) = weak.upgrade() {
                let result = (|| -> io::Result<()> {
                    let mut editor = state.borrow_mut();
                    let config = editor.snapshot(&ui)?;
                    #[cfg(windows)]
                    poe2_auto_flask::rule_runtime::check_flask_keys(
                        editor.game,
                        &config.custom_rules,
                    )?;
                    let mut edit = editor.edit.clone();
                    edit.config = config;
                    editor.store.save_edited(edit)?;
                    editor.edit = editor
                        .store
                        .profile_for_edit(editor.game, &editor.edit.info.id)?;
                    editor.saved_config = editor.edit.config.clone();
                    editor.observed_disk = editor.current_disk_state();
                    editor.update_values(&ui);
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        ui.set_dirty_settings(false);
                        status(&ui, "Saved");
                    }
                    Err(e) => {
                        #[cfg(windows)]
                        if rules_ui::reveal_validation(&mut state.borrow_mut(), &ui, &e) {
                            return;
                        }
                        #[cfg(windows)]
                        if let Some(message) = rules_ui::preset_key_conflict(&e) {
                            ui.set_error_line("".into());
                            ui.set_page(1);
                            ui.set_preset_key_error(message.into());
                            return;
                        }
                        status_error(&ui, format!("Save failed: {e}"));
                    }
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_discard_settings(move || {
            if let Some(ui) = weak.upgrade() {
                let result = (|| -> io::Result<()> {
                    let mut editor = state.borrow_mut();
                    let current = editor.edit.info.id.clone();
                    editor.edit = editor.store.profile_for_edit(editor.game, &current)?;
                    editor.saved_config = editor.edit.config.clone();
                    #[cfg(windows)]
                    {
                        editor.rule_selection = rules_ui::Selection::default();
                        editor.binding_owner = None;
                    }
                    editor.update_values(&ui);
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        ui.set_dirty_settings(false);
                        status(&ui, "Changes discarded");
                    }
                    Err(e) => status_error(&ui, format!("Discard failed: {e}")),
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_move_profile(move |from, to| {
            let Some(ui) = weak.upgrade() else { return };
            let mut editor = state.borrow_mut();
            if let Err(error) = editor.move_profile(&ui, from as usize, to as usize) {
                status_error(&ui, format!("Could not reorder profiles: {error}"));
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_change_profile(move |index| {
            if let Some(ui) = weak.upgrade() {
                let result = state.borrow_mut().change_profile(&ui, index as usize);
                match result {
                    Ok(true) => status(
                        &ui,
                        format!(
                            "Profile loaded · Press {} in game to enable automation",
                            ui.get_automation_key()
                        ),
                    ),
                    Ok(false) => status(&ui, ""),
                    Err(e) => {
                        let editor = state.borrow();
                        ui.set_profile_index(
                            editor
                                .profiles
                                .iter()
                                .position(|p| p.id == editor.edit.info.id)
                                .unwrap_or(0) as i32,
                        );
                        status_error(&ui, e.to_string());
                    }
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_change_utility(move |index| {
            if let Some(ui) = weak.upgrade() {
                let mut editor = state.borrow_mut();
                match editor.change_utility(&ui, index as usize) {
                    Ok(_) => {
                        ui.set_dirty_settings(editor.is_dirty(&ui));
                        status(&ui, "");
                    }
                    Err(error) => {
                        ui.set_utility_index(
                            UTILITY_TYPES
                                .iter()
                                .position(|kind| *kind == editor.utility)
                                .unwrap_or(0) as i32,
                        );
                        status_error(&ui, format!("Invalid utility setting: {error}"));
                    }
                }
            }
        });
    }
}

struct Presentation {
    #[cfg(windows)]
    window_open: Arc<AtomicBool>,
    refresh: slint::Timer,
    editor: Rc<RefCell<Editor>>,
}

impl Presentation {
    #[cfg(windows)]
    fn game_focused(&self, ui: &AppWindow) {
        let pid = self
            .editor
            .borrow()
            .backend_status
            .as_ref()
            .and_then(|s| s.process_id);
        if let Some(pid) = pid {
            if desktop::lower_below_fullscreen_game(ui.window(), pid) {
                self.set_active(ui, false);
            }
        }
    }

    #[cfg(windows)]
    fn set_open(&self, ui: &AppWindow, open: bool) {
        {
            let editor = self.editor.borrow();
            editor.rule_preview.set_input_open(open);
            rules_ui::sync_input_preview(&editor, ui);
        }
        if self.window_open.swap(open, Ordering::AcqRel) != open {
            ui.invoke_presentation_changed(ui.get_presentation_active());
        }
    }

    fn set_active(&self, ui: &AppWindow, active: bool) {
        if ui.get_presentation_active() == active {
            return;
        }
        ui.set_presentation_active(active);
        #[cfg(windows)]
        self.editor.borrow().rule_preview.set_visible(active);
        ui.invoke_presentation_changed(active);
        if active {
            ui.invoke_refresh_backend();
            self.refresh_editor(ui);
            self.refresh.restart();
        } else {
            self.refresh.stop();
            ui.global::<StatusTooltipState>().set_visible(false);
        }
    }

    fn refresh_editor(&self, ui: &AppWindow) {
        let mut editor = self.editor.borrow_mut();
        #[cfg(windows)]
        rules_ui::sync_input_preview(&editor, ui);
        match editor.refresh_if_external(ui) {
            Ok(true) => status(ui, "Profiles updated"),
            Ok(false) => {}
            Err(error) => status_error(ui, format!("External change: {error}")),
        }
        ui.set_dirty_settings(editor.is_dirty(ui));
    }

    fn show(&self, ui: &AppWindow) {
        ui.window().set_minimized(false);
        let _ = ui.show();
        #[cfg(windows)]
        self.set_open(ui, true);
        self.set_active(ui, true);
        #[cfg(windows)]
        desktop::repaint(ui.window());
    }
}

fn start_editor_refresh(window: &AppWindow, editor: &Rc<RefCell<Editor>>) -> Rc<Presentation> {
    // No periodic presentation work runs while the window is hidden.
    let disk_refresh = slint::Timer::default();
    {
        let state = editor.clone();
        let weak = window.as_weak();
        disk_refresh.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(2),
            move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                if !ui.get_presentation_active() {
                    return;
                }
                {
                    // Reuse the existing 2 s event-loop tick. Polling geometry
                    // requires no extra worker, and writes only on movement
                    // or resize (also persisted immediately on close).
                    if ui.window().is_visible() {
                        if let Err(error) = state.borrow_mut().save_window_geometry(&ui) {
                            status_error(&ui, format!("Window placement: {error}"));
                        }
                    }
                    match state.borrow_mut().refresh_if_external(&ui) {
                        Ok(true) => status(&ui, "Profiles updated"),
                        Ok(false) => {}
                        Err(e) => status_error(&ui, format!("External change: {e}")),
                    }
                }
            },
        );
    }
    Rc::new(Presentation {
        #[cfg(windows)]
        window_open: Arc::new(AtomicBool::new(false)),
        refresh: disk_refresh,
        editor: editor.clone(),
    })
}

#[cfg(windows)]
fn start_update_checks(window: &AppWindow) -> slint::Timer {
    window.on_open_release(updates::open_release);
    let weak = window.as_weak();
    let check = move || {
        let weak = weak.clone();
        let _ = std::thread::Builder::new()
            .name("release-check".into())
            .spawn(move || {
                if let Some(version) = updates::newer_version() {
                    let _ =
                        weak.upgrade_in_event_loop(move |ui| ui.set_update_version(version.into()));
                }
            });
    };
    check();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(8 * 60 * 60),
        check,
    );
    timer
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = LaunchOptions::parse(env::args().skip(1))?;
    if options.game.is_none() {
        options.game = Game::from_steam_context()?;
    }
    if options.help || options.debug {
        #[cfg(windows)]
        desktop::attach_console();
        if options.help {
            println!("{}", LaunchOptions::HELP);
            return Ok(());
        }
        #[cfg(windows)]
        return poe2_auto_flask::backend::run(
            options.backend(),
            poe2_auto_flask::runtime::BackendControl::standalone(),
        )
        .map_err(Into::into);
        #[cfg(not(windows))]
        return Err("Diagnostics require the Windows application under Proton.".into());
    }
    let legacy = env::current_exe()?
        .parent()
        .unwrap_or(Path::new("."))
        .join("config.toml");
    let root = profile_root(
        options.config_dir.take(),
        #[cfg(windows)]
        &legacy,
    )?;
    fs::create_dir_all(&root)?;
    #[cfg(windows)]
    let Some(mut instance) = desktop::Instance::acquire(&root)?
    else {
        return Ok(());
    };
    options.config_dir = Some(root.clone());
    // XDG's existing config.toml is the migration source when the editor
    // shares the Linux AppImage directory; do not create profiles in APPDATA.
    let migration = if root.join("config.toml").is_file() {
        root.join("config.toml")
    } else {
        legacy
    };
    let editor = Rc::new(RefCell::new(Editor::open(root, &migration)?));
    if let Some(game) = options.game {
        let mut editor = editor.borrow_mut();
        editor.store.select_game(game)?;
        editor.game = game;
        editor.reload_selected()?;
    }
    // Set the app scale before Winit or the application threads start.
    let scale = editor.borrow().store.settings().ui.scale_percent;
    if let Some(percent) = scale.filter(|_| env::var_os("SLINT_SCALE_FACTOR").is_none()) {
        env::set_var(
            "SLINT_SCALE_FACTOR",
            (f32::from(percent) / 100.0).to_string(),
        );
    }
    let renderer = if options.femtovg {
        "femtovg"
    } else {
        "software"
    };
    // Tested safe under Proton/KWin. Never request transparent native alpha.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer.into())
        .with_winit_window_attributes_hook(|a| a.with_transparent(false).with_decorations(false))
        .select()?;
    let window = AppWindow::new()?;
    editor.borrow_mut().update_ui(&window);
    let saved_geometry = editor.borrow().last_window_geometry;
    if let Some(geometry) = saved_geometry {
        window
            .window()
            .set_size(PhysicalSize::new(geometry.width, geometry.height));
    }
    status(&window, "");

    bind_profile_editor(&window, &editor);
    let presentation = start_editor_refresh(&window, &editor);
    #[cfg(windows)]
    {
        let activity = presentation.clone();
        let weak = window.as_weak();
        window.on_game_window_focused(move || {
            if let Some(ui) = weak.upgrade() {
                activity.game_focused(&ui);
            }
        });
    }
    for duplicate in [false, true] {
        let state = editor.clone();
        let weak = window.as_weak();
        let action = move || {
            if let Some(ui) = weak.upgrade() {
                let result = (|| -> io::Result<()> {
                    let mut editor = state.borrow_mut();
                    editor.ensure_clean(&ui)?;
                    let name = ui.get_new_profile_name().trim().to_string();
                    let from = if duplicate {
                        Some(
                            editor
                                .profiles
                                .get(ui.get_profile_create_source_index() as usize)
                                .ok_or_else(|| {
                                    io::Error::new(
                                        io::ErrorKind::InvalidInput,
                                        "Source profile no longer exists",
                                    )
                                })?
                                .id
                                .clone(),
                        )
                    } else {
                        None
                    };
                    let game = editor.game;
                    let new = editor.store.create_profile(game, &name, from.as_deref())?;
                    // Duplicating a different profile must not switch away
                    // from the currently loaded automation profile.
                    if !duplicate {
                        editor.store.activate_profile(game, &new.id)?;
                    }
                    editor.reload_selected()?;
                    editor.update_ui(&ui);
                    ui.set_new_profile_name("".into());
                    Ok(())
                })();
                match result {
                    Ok(()) => status(&ui, "Profile created"),
                    Err(e) => status_error(&ui, format!("Profile operation failed: {e}")),
                }
            }
        };
        if duplicate {
            window.on_duplicate_profile(action);
        } else {
            window.on_create_profile(action);
        }
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_rename_profile(move || {
            if let Some(ui) = weak.upgrade() {
                let result = (|| -> io::Result<()> {
                    let mut editor = state.borrow_mut();
                    editor.ensure_clean(&ui)?;
                    let id = editor
                        .profiles
                        .get(ui.get_profile_action_index() as usize)
                        .ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "Selected profile no longer exists",
                            )
                        })?
                        .id
                        .clone();
                    let game = editor.game;
                    editor
                        .store
                        .rename_profile(game, &id, &ui.get_rename_to())?;
                    editor.reload_selected()?;
                    editor.update_ui(&ui);
                    Ok(())
                })();
                match result {
                    Ok(()) => status(&ui, "Profile renamed"),
                    Err(e) => status_error(&ui, format!("Rename failed: {e}")),
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_delete_profile(move || {
            if let Some(ui) = weak.upgrade() {
                let result = (|| -> io::Result<()> {
                    let mut editor = state.borrow_mut();
                    editor.ensure_clean(&ui)?;
                    let target = editor
                        .profiles
                        .get(ui.get_profile_action_index() as usize)
                        .ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "Selected profile no longer exists",
                            )
                        })?
                        .id
                        .clone();
                    if editor.profiles.len() < 2 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "Cannot delete the last profile",
                        ));
                    }
                    let game = editor.game;
                    if target == editor.edit.info.id {
                        // Switch only if deleting the currently loaded profile.
                        let replacement = editor
                            .profiles
                            .iter()
                            .find(|p| p.id != target)
                            .ok_or_else(|| {
                                io::Error::new(
                                    io::ErrorKind::InvalidInput,
                                    "No replacement profile available",
                                )
                            })?
                            .id
                            .clone();
                        editor.store.activate_profile(game, &replacement)?;
                    }
                    editor.store.delete_profile(game, &target)?;
                    editor.reload_selected()?;
                    editor.update_ui(&ui);
                    Ok(())
                })();
                match result {
                    Ok(()) => status(&ui, "Profile deleted"),
                    Err(e) => status_error(&ui, format!("Delete failed: {e}")),
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_save_global(move || {
            if let Some(ui) = weak.upgrade() {
                let previous = state.borrow().store.settings().ui.hide_to_tray_on_close;
                let result = (|| -> io::Result<()> {
                    let mut editor = state.borrow_mut();
                    let mut settings = editor.store.settings().ui.clone();
                    settings.hide_to_tray_on_close = ui.get_hide_on_close();
                    editor.store.save_ui_settings(settings)?;
                    editor.observed_disk = editor.current_disk_state();
                    Ok(())
                })();
                match result {
                    Ok(()) => status(&ui, "Saved"),
                    Err(e) => {
                        ui.set_hide_on_close(previous);
                        status(&ui, format!("Save failed: {e}"));
                    }
                }
            }
        });
    }

    {
        let state = editor.clone();
        let weak = window.as_weak();
        let activity = presentation.clone();
        window.on_minimize_window(move || {
            if let Some(ui) = weak.upgrade() {
                let _ = state.borrow_mut().save_window_geometry(&ui);
                #[cfg(windows)]
                activity.set_open(&ui, false);
                activity.set_active(&ui, false);
                ui.window().set_minimized(true);
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        let activity = presentation.clone();
        window.on_close_window(move || {
            if let Some(ui) = weak.upgrade() {
                let _ = state.borrow_mut().save_window_geometry(&ui);
                if state.borrow().store.settings().ui.hide_to_tray_on_close {
                    #[cfg(windows)]
                    activity.set_open(&ui, false);
                    activity.set_active(&ui, false);
                    let _ = ui.hide();
                } else {
                    let _ = slint::quit_event_loop();
                }
            }
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        let activity = presentation.clone();
        window.window().on_close_requested(move || {
            if let Some(ui) = weak.upgrade() {
                let _ = state.borrow_mut().save_window_geometry(&ui);
                #[cfg(windows)]
                activity.set_open(&ui, false);
                activity.set_active(&ui, false);
            }
            if !state.borrow().store.settings().ui.hide_to_tray_on_close {
                let _ = slint::quit_event_loop();
            }
            CloseRequestResponse::HideWindow
        });
    }
    {
        let state = editor.clone();
        let weak = window.as_weak();
        window.on_quit_app(move || {
            if let Some(ui) = weak.upgrade() {
                let _ = state.borrow_mut().save_window_geometry(&ui);
            }
            let _ = slint::quit_event_loop();
        });
    }
    let _tray = {
        let weak = window.as_weak();
        let activity = presentation.clone();
        tray::Tray::new(move |action| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            match action {
                tray::Action::Open => activity.show(&ui),
                tray::Action::Settings => {
                    if ui.get_page() != 3 {
                        ui.set_previous_page(ui.get_page());
                    }
                    ui.set_page(3);
                    activity.show(&ui);
                }
                tray::Action::Quit => ui.invoke_quit_app(),
            }
            #[cfg(windows)]
            if !matches!(action, tray::Action::Quit) {
                desktop::activate_window(ui.window());
            }
        })?
    };
    #[cfg(windows)]
    instance.listen(&window, presentation.clone())?;
    #[cfg(windows)]
    let mut backend = backend_host::BackendHost::start(
        options.backend(),
        &window,
        &editor,
        presentation.window_open.clone(),
    )?;
    #[cfg(windows)]
    let _update_checks = start_update_checks(&window);
    bind_window_events(&window, presentation.clone());
    window.set_startup_ready(false);
    // Windows creates hidden native windows as the event loop starts. Prepare
    // placement and the opaque background before mapping the first frame.
    // Wayland requires show() to create its native window, so keep that path.
    #[cfg(not(windows))]
    window.show()?;
    let weak = window.as_weak();
    let startup_error = Rc::new(RefCell::new(None));
    let initialization_error = startup_error.clone();
    slint::spawn_local(async move {
        if let Some(ui) = weak.upgrade() {
            let initialized = (async {
                // Drop the temporary native Arc before hiding is possible.
                drop(ui.window().winit_window().await?);
                restore_window_geometry(&ui, saved_geometry);
                #[cfg(windows)]
                {
                    desktop::prepare_window(ui.window())?;
                    round_window_corners(ui.window(), &Cell::new(None));
                    ui.show()?;
                    presentation.set_open(&ui, true);
                }
                Ok::<(), Box<dyn std::error::Error>>(())
            })
            .await;
            if let Err(error) = initialized {
                *initialization_error.borrow_mut() = Some(error);
                let _ = slint::quit_event_loop();
                return;
            }
            ui.set_startup_ready(true);
        }
    })?;
    // Slint cannot count the Win32 tray icon as a visible component.
    let result = slint::run_event_loop_until_quit();
    #[cfg(windows)]
    backend.shutdown();
    result?;
    if let Some(error) = startup_error.borrow_mut().take() {
        return Err(error);
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        show_startup_error(&error.to_string());
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn show_startup_error(message: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let title: Vec<u16> = OsStr::new("Auto Flask")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let body: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
    // SAFETY: NUL-terminated buffers stay alive during the Win32 call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR | MB_OK,
        );
    }
}

#[cfg(not(windows))]
fn show_startup_error(message: &str) {
    eprintln!("PoE Auto Flask UI: {message}");
}

#[cfg(test)]
mod tests;
