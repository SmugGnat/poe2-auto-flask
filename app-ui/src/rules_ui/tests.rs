use super::*;

#[test]
fn rule_moves_save_existing_order_and_preserve_unsaved_changes() {
    let _slint = crate::tests::init_slint_test();
    let path = std::env::temp_dir().join(format!("rule-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let legacy = path.join("missing.toml");
    let mut state = Editor::open(path.clone(), &legacy).unwrap();
    state.store.select_game(Game::Poe1).unwrap();
    state.game = Game::Poe1;
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);

    for name in ["First", "Second", "Third"] {
        ui.invoke_rule_command("new-rule".into());
        ui.invoke_rule_edit("name".into(), name.into());
    }
    ui.invoke_rule_target("duplicate".into(), 0);
    let names = || {
        ui.get_rule_rows()
            .iter()
            .map(|row| row.name.to_string())
            .collect::<Vec<_>>()
    };
    let original = ["First", "Second", "Third", "First Copy"];
    assert_eq!(names(), original);
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());

    ui.invoke_rule_target("open".into(), 1);
    ui.invoke_move_rule(-1, 2);
    ui.invoke_move_rule(0, 4);
    ui.invoke_move_rule(1, 1);
    assert_eq!(names(), original);
    assert!(!ui.get_dirty_settings());

    let (mut other, _) =
        poe2_auto_flask::profiles::ProfileStore::open(path.clone(), &legacy).unwrap();
    other.create_profile(Game::Poe1, "External", None).unwrap();
    ui.invoke_move_rule(0, 3);
    assert_ne!(
        editor.borrow().observed_disk,
        editor.borrow().current_disk_state()
    );
    assert_eq!(names(), ["Second", "Third", "First Copy", "First"]);
    assert_eq!(ui.get_rule_panel().rule_index, 0);
    ui.invoke_move_rule(0, 2);
    assert_eq!(names(), ["Third", "First Copy", "Second", "First"]);
    assert_eq!(ui.get_rule_panel().rule_index, 2);
    assert_eq!(ui.get_rule_name(), "Second");
    assert!(!ui.get_dirty_settings());

    let saved_before = editor.borrow().saved_config.clone();
    let hideout = ui.get_hideout();
    ui.set_hideout(!hideout);
    ui.invoke_rule_edit("name".into(), "".into());
    ui.invoke_rule_target("toggle".into(), 3);
    ui.invoke_rule_target("delete".into(), 1);
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Replacement".into());
    let replacement_id = editor.borrow().edit.config.custom_rules.rules[3].id;
    assert_eq!(replacement_id, 5);
    ui.invoke_move_rule(3, 2);
    assert_eq!(editor.borrow().saved_config, saved_before);
    ui.invoke_move_rule(3, 0);
    assert_eq!(names(), ["First", "Third", "Unnamed Rule", "Replacement"]);
    assert!(ui.get_rule_rows().row_data(0).unwrap().enabled);
    assert_eq!(ui.get_hideout(), !hideout);
    assert!(ui.get_dirty_settings());

    let (backend, _) =
        poe2_auto_flask::profiles::ProfileStore::open(path.clone(), &legacy).unwrap();
    let profile = editor.borrow().edit.info.id.clone();
    let mut expected = saved_before;
    expected.custom_rules.rules.rotate_right(1);
    expected.custom_rules.rules.swap(1, 2);
    let persisted = backend.profile_for_edit(Game::Poe1, &profile).unwrap();
    assert_eq!(persisted.config, expected);

    ui.invoke_discard_settings();
    assert_eq!(names(), ["First", "First Copy", "Third", "Second"]);
    assert_eq!(ui.get_hideout(), hideout);
    assert!(!ui.get_dirty_settings());

    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Saved New Rule".into());
    ui.invoke_move_rule(4, 0);
    ui.invoke_move_rule(4, 2);
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let persisted = backend.profile_for_edit(Game::Poe1, &profile).unwrap();
    let saved_ids: Vec<_> = persisted
        .config
        .custom_rules
        .rules
        .iter()
        .map(|rule| rule.id)
        .collect();
    assert_eq!(saved_ids, [5, 1, 2, 4, 3]);

    let mut external = persisted.config;
    external.custom_rules.rules[0].name = "Externally renamed".into();
    let (mut backend, _) =
        poe2_auto_flask::profiles::ProfileStore::open(path.clone(), &legacy).unwrap();
    backend
        .save_profile(Game::Poe1, &profile, external.clone())
        .unwrap();
    let before_attempt = names();
    ui.invoke_move_rule(0, 1);
    assert_eq!(names(), before_attempt);
    assert!(ui.get_error_line().contains("profile changed externally"));
    let persisted = backend.profile_for_edit(Game::Poe1, &profile).unwrap();
    assert_eq!(persisted.config, external);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn legacy_master_off_keeps_rules_disabled_until_individually_enabled() {
    let _slint = crate::tests::init_slint_test();
    let path = std::env::temp_dir().join(format!("legacy-rules-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let legacy = path.join("missing.toml");
    let mut state = Editor::open(path.clone(), &legacy).unwrap();
    state.store.select_game(Game::Poe1).unwrap();
    state.game = Game::Poe1;
    let profile = state.store.active_profile_id().to_owned();
    let mut config = state.store.current().clone();
    for (id, name) in [(1, "First"), (2, "Second")] {
        let mut rule = Rule::new(id);
        rule.name = name.into();
        rule.enabled = true;
        config.custom_rules.rules.push(rule);
    }
    config.custom_rules.enabled = false;
    state
        .store
        .save_profile(Game::Poe1, &profile, config)
        .unwrap();
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);

    ui.invoke_rule_target("open".into(), 0);
    assert!(!ui.get_dirty_settings());
    assert!(!ui.get_rule_enabled());
    assert_eq!(ui.get_active_rule_count(), 0);
    assert!(ui.get_rule_rows().iter().all(|row| !row.enabled));
    ui.invoke_move_rule(0, 1);
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let reordered = editor.borrow().saved_config.custom_rules.clone();
    assert!(!reordered.enabled);
    assert!(reordered.rules.iter().all(|rule| rule.enabled));

    ui.invoke_rule_target("toggle".into(), 1);
    assert_eq!(ui.get_active_rule_count(), 1);
    assert!(ui.get_rule_enabled());
    assert!(ui.get_dirty_settings());
    ui.invoke_discard_settings();
    assert_eq!(ui.get_active_rule_count(), 0);
    assert!(!ui.get_dirty_settings());

    ui.invoke_rule_target("toggle".into(), 1);
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let saved = editor.borrow().saved_config.custom_rules.clone();
    assert!(saved.enabled);
    assert_eq!(saved.rules[1].id, 1);
    assert!(saved.rules[1].enabled);
    assert!(!saved.rules[0].enabled);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn input_editor_records_buttons_and_persists_pressed_and_held_modes() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::PointerEventButton;
    use std::time::Duration;

    let _slint = crate::tests::init_slint_test();
    for game in [Game::Poe1, Game::Poe2] {
        let path = std::env::temp_dir().join(format!(
            "auto-flask-input-editor-{}-{game:?}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
        state.store.select_game(game).unwrap();
        state.game = game;
        state.reload_selected().unwrap();
        let ui = AppWindow::new().unwrap();
        ui.window().set_size(slint::PhysicalSize::new(780, 720));
        state.update_ui(&ui);
        let editor = Rc::new(RefCell::new(state));
        crate::bind_profile_editor(&ui, &editor);
        crate::bind_field_input(&ui);
        ui.set_page(4);
        ui.show().unwrap();
        ui.invoke_rule_command("new-rule".into());
        ui.invoke_rule_edit("name".into(), "Input Guard".into());
        let kind = ui
            .get_rule_panel()
            .kinds
            .iter()
            .position(|kind| kind == "Input")
            .unwrap();
        ui.invoke_rule_select("field".into(), kind as i32);
        assert!(ui.get_rule_panel().input_condition);
        assert!(
            ui.get_rule_error_message().is_empty(),
            "New inputs should not show an immediate error"
        );
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        let field = || {
            ElementHandle::find_by_accessible_label(&ui, "Condition Input")
                .next()
                .unwrap()
        };
        field().mock_single_click(PointerEventButton::Left);
        assert!(ui.global::<crate::FieldInputState>().get_input_focused());
        field().mock_single_click(PointerEventButton::Back);
        assert_eq!(ui.get_rule_panel().input_key, "Mouse 4");
        assert!(!ui.global::<crate::FieldInputState>().get_input_focused());
        field().mock_single_click(PointerEventButton::Left);
        field().mock_single_click(PointerEventButton::Left);
        assert_eq!(ui.get_rule_panel().input_key, "Left Click");
        assert!(!ui.global::<crate::FieldInputState>().get_input_focused());
        ui.invoke_rule_edit("input-key".into(), "Mouse 4".into());
        ui.invoke_rule_select("mode".into(), 2);
        assert_eq!(ui.get_rule_input_duration(), "500");
        ui.invoke_rule_select("mode".into(), 3);
        assert!(ui.get_rule_input_duration().is_empty());
        ui.invoke_rule_edit("input-duration".into(), "750".into());
        ui.invoke_rule_select("action-type".into(), 2);
        ui.invoke_rule_edit("key".into(), "Shift+Mouse 5".into());
        assert!(ui.get_rule_panel().input_action);
        assert!(ElementHandle::find_by_accessible_label(&ui, "Cast Skill")
            .next()
            .is_none());
        ui.invoke_save_settings();
        assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
        let mut loaded = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
        loaded.store.select_game(game).unwrap();
        loaded.game = game;
        loaded.reload_selected().unwrap();
        let branch = &loaded.edit.config.custom_rules.rules[0].branches[0];
        assert!(branch.action.input);
        assert_eq!(
            branch.action.binding().unwrap().unwrap().label(),
            "Shift+Mouse 5"
        );
        let input = branch.groups[0].conditions[0].input.as_ref().unwrap();
        assert_eq!(input.key, "Mouse 4");
        assert_eq!(input.mode, InputMode::Pressed);
        assert_eq!(input.duration_ms, 750);
        ui.invoke_rule_edit("input-duration".into(), "bad".into());
        assert_eq!(ui.get_rule_error_field(), "input-duration");
        ui.invoke_rule_edit("input-duration".into(), "".into());
        assert!(ui.get_rule_error_message().is_empty());
        ui.hide().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn flask_rule_round_trips_and_dry_run_identifies_each_failed_condition() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use poe2_auto_flask::rule_runtime::{FlaskInspection, MovementInspection};
    use slint::platform::PointerEventButton;
    use std::time::Duration;

    let _slint = crate::tests::init_slint_test();
    let path = std::env::temp_dir().join(format!("auto-flask-rule-action-{}", std::process::id()));
    let missing = path.join("missing.toml");
    let _ = std::fs::remove_dir_all(&path);
    let mut state = Editor::open(path.clone(), &missing).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::PhysicalSize::new(780, 720));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Bleed removal".into());

    let click = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
            .unwrap_or_else(|| panic!("Missing {label}"))
            .mock_single_click(PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    };
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    click("Action Type");
    click("Use Flask");
    click("Flask Slot");
    click("Flask 3");
    assert_eq!(ui.get_rule_panel().flask_slot, 3);
    assert_eq!(ui.get_rule_panel().movement_mode, 0);
    click("Movement Mode");
    click("Running");
    assert_eq!(ui.get_rule_panel().movement_mode, 1);
    assert_eq!(ui.get_rule_run_duration(), "0");
    ui.invoke_rule_edit("movement-duration".into(), "750".into());
    click("Movement Mode");
    click("Idle");
    assert_eq!(ui.get_rule_panel().movement_mode, 2);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Minimum Run Time")
            .next()
            .is_none()
    );
    click("Movement Mode");
    click("Any");
    assert_eq!(ui.get_rule_panel().movement_mode, 0);
    assert!(
        !editor.borrow().edit.config.custom_rules.rules[0].branches[0]
            .action
            .movement
            .enabled
    );
    click("Movement Mode");
    click("Running");
    assert_eq!(ui.get_rule_run_duration(), "750");
    assert!(ElementHandle::find_by_accessible_label(&ui, "Rule Keybind")
        .next()
        .is_none());
    ui.invoke_rule_command("buffs".into());
    assert!(ui
        .get_rule_buffs()
        .iter()
        .any(|entry| entry.id == "bleeding" && !entry.observed));
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let saved = Editor::open(path.clone(), &missing).unwrap();
    let mut branch = saved.edit.config.custom_rules.rules[0].branches[0].clone();
    assert_eq!(branch.action.flask_slot, Some(3));
    assert_eq!(branch.action.binding().unwrap(), None);
    assert!(branch.action.movement.enabled);
    assert_eq!(branch.action.movement.mode, MovementMode::Moving);
    assert_eq!(branch.action.movement.min_run_ms, 750);
    branch.action.movement.mode = MovementMode::NotMoving;
    branch.groups[0].conditions.push(Condition {
        field: Field::OwnedEntityBuff,
        id: "offering_defensive".into(),
        entity_skill: "RaiseSpectre".into(),
        value: 1,
        evaluator: Evaluator::Equal,
        ..Condition::default()
    });

    show_result(
        &ui,
        Game::Poe1,
        InspectionRequest::DryRun,
        branch,
        Ok(RuleInspection::DryRun {
            conditions: vec![vec![Some(20.0), Some(1.0)]],
            outcome: Match::No,
            channelled: None,
            readiness: None,
            movement: Some(MovementInspection {
                state: Some(MovementState::NotRunning),
                outcome: Match::Yes,
            }),
            flask: Some(FlaskInspection {
                label: "Flask 3 · Granite".into(),
                status: "Not enough charges",
                ready: false,
                binding: None,
                charges: Some(12),
                cost: Some(30),
            }),
            deployments: None,
            counters: None,
            skill_bar: None,
            skill_key: None,
            nearby: None,
            entity_buffs: vec![OwnedBuffInspection {
                skill: "RaiseSpectre".into(),
                effect: "offering_defensive".into(),
                entities: Some((2, 3)),
            }],
        }),
        &[],
    );
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(ui.get_dry_run_open());
    let group = ui.get_dry_run_groups().row_data(0).unwrap();
    let row = group.rows.row_data(0).unwrap();
    assert_eq!(row.result, "Fail");
    assert_eq!(row.observed, "Observed  20%");
    assert!(ui.get_dry_run_report().contains("Not enough charges"));
    assert!(ui
        .get_dry_run_report()
        .contains("Movement · Idle · Pass (not running)"));
    let details =
        "Owned Entity Buff Counters\nRaise Spectre · offering_defensive · 2/3 entities affected";
    assert_eq!(ui.get_dry_run_diagnostics(), details);
    assert!(ui.get_dry_run_report().contains(details));
    click("Copy Report");
    click("Close");
    assert!(!ui.get_dry_run_open());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn owned_entity_source_selector_is_visible_for_both_games_and_modes() {
    use i_slint_backend_testing::ElementHandle;

    let _slint = crate::tests::init_slint_test();
    let path =
        std::env::temp_dir().join(format!("auto-flask-entity-source-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut editor = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let ui = AppWindow::new().unwrap();
    let mut rule = Rule::new(1);
    rule.name = "Maintain summon".into();
    rule.branches[0].groups[0].conditions = vec![Condition {
        field: Field::OwnedEntityCount,
        entity_skill: "ArtilleryBallistaPlayer".into(),
        ..Condition::default()
    }];
    editor.edit.config.custom_rules.rules = vec![rule];
    editor.rule_selection = Selection::open(0, false);
    editor.rule_selection.condition = Some(0);
    ui.set_page(4);
    ui.show().unwrap();

    for game in [Game::Poe1, Game::Poe2] {
        editor.game = game;
        for field in [Field::OwnedEntityCount, Field::OwnedEntityBuff] {
            editor.edit.config.custom_rules.rules[0].branches[0].groups[0].conditions[0].field =
                field;
            render(&editor, &ui);
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
            assert!(ui.get_rule_panel().is_owned_entity, "{game:?} {field:?}");
            let source = ElementHandle::find_by_accessible_label(&ui, "Entity Source Skill").next();
            assert!(source.is_some(), "{game:?} {field:?}");
            assert!(source.unwrap().size().height > 0.0);
        }
    }
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn verified_poe2_hotbar_key_updates_the_actual_rule_draft() {
    let _slint = crate::tests::init_slint_test();
    let path = std::env::temp_dir().join(format!("auto-flask-hotbar-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    state.game = Game::Poe2;
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.invoke_rule_command("new-rule".into());
    assert!(ui.get_rule_panel().key.is_empty());
    assert!(ui.get_rule_panel().skill_label.is_empty());
    ui.invoke_rule_edit("name".into(), "Mantra".into());
    ui.invoke_rule_edit("skill".into(), "MantraOfDestruction".into());
    assert!(ui.get_rule_panel().key.is_empty());

    let branch = editor.borrow().edit.config.custom_rules.rules[0].branches[0].clone();
    let key = poe2_auto_flask::input::KeyBinding::from_poe(81, 0).unwrap();
    show_result(
        &ui,
        Game::Poe2,
        InspectionRequest::SkillBinding,
        branch,
        Ok(RuleInspection::SkillBinding {
            binding: Some(key),
            channelled: None,
        }),
        &[],
    );
    assert_eq!(ui.get_rule_panel().key, "Q");
    assert_eq!(
        editor.borrow().edit.config.custom_rules.rules[0].branches[0]
            .action
            .key,
        "Q"
    );
    assert!(ui.get_dirty_settings());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn picker_history_keeps_expired_buffs_and_skills_scoped_to_their_game() {
    let preview = Preview::default();
    preview.remember(
        Game::Poe1,
        InspectionRequest::StackableBuffs,
        ["fortification"],
    );
    preview.remember(Game::Poe1, InspectionRequest::Warcries, ["RallyingCry"]);
    preview.remember(
        Game::Poe1,
        InspectionRequest::Skills,
        ["rallyingcry", "Convocation"],
    );
    assert_eq!(
        preview.remembered(Game::Poe1, InspectionRequest::Skills),
        ["Convocation", "RallyingCry"]
    );
    assert_eq!(
        preview.remembered(Game::Poe1, InspectionRequest::Warcries),
        ["RallyingCry"]
    );
    assert!(preview
        .remembered(Game::Poe2, InspectionRequest::Buffs)
        .is_empty());
    let buffs = preview.remembered(Game::Poe1, InspectionRequest::Buffs);
    let entries = picker_entries(
        Game::Poe1,
        InspectionRequest::StackableBuffs,
        Some(&[]),
        &buffs,
        &[],
    );
    let fortification = entries
        .iter()
        .filter(|entry| entry.id == "fortification")
        .collect::<Vec<_>>();
    assert_eq!(fortification.len(), 1);
    assert!(fortification[0].seen && !fortification[0].observed);
}

#[test]
fn poe2_counter_editors_use_filtered_catalogs_and_keep_manual_ids() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use slint::platform::PointerEventButton;

    let _slint = crate::tests::init_slint_test();
    let path = std::env::temp_dir().join(format!("auto-flask-ammo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let missing = path.join("missing.toml");
    let mut state = Editor::open(path.clone(), &missing).unwrap();
    state.store.select_game(Game::Poe2).unwrap();
    state.game = Game::Poe2;
    state.edit = state
        .store
        .profile_for_edit(Game::Poe2, state.store.active_profile_id())
        .unwrap();
    state.saved_config = state.edit.config.clone();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::PhysicalSize::new(780, 850));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Reload".into());
    ui.invoke_rule_edit("skill".into(), "MeleeCrossbowAmmoPlayer".into());
    ui.invoke_rule_edit("key".into(), "R".into());
    assert!(!ui
        .get_rule_panel()
        .kinds
        .iter()
        .any(|label| label.starts_with("Exerted Attacks")));
    let owned = ui
        .get_rule_panel()
        .kinds
        .iter()
        .position(|label| label == "Owned Entity")
        .unwrap();
    ui.invoke_rule_select("field".into(), owned as i32);
    assert!(ui.get_rule_panel().is_owned_entity);
    assert_eq!(ui.get_rule_panel().kind, owned as i32);
    let skill = ui
        .get_rule_panel()
        .kinds
        .iter()
        .position(|item| item == "Skill")
        .unwrap();
    ui.invoke_rule_select("field".into(), skill as i32);
    ui.invoke_rule_select("mode".into(), 4);
    assert!(ui.get_rule_panel().ammo);
    assert!(!ui.get_rule_panel().combo);
    assert_eq!(ui.get_rule_panel().modes.row_data(4).unwrap(), "Ammo");

    // Keep the live-reader boundary deterministic while clicking the real picker.
    ui.on_rule_command(|_| {});
    let seen = ["RemovedSkillPlayer".into()];
    let observed = [
        "ArmourPiercingBoltsPlayer".into(),
        "MeleeCrossbowPlayer".into(),
    ];
    set_catalog(
        &ui,
        Game::Poe2,
        InspectionRequest::AmmoSkills,
        Some(&observed),
        &seen,
        &observed[1..],
    );
    let entries = ui.get_rule_ammo_skills();
    assert_eq!(entries.row_count(), 2);
    assert_eq!(entries.row_data(0).unwrap().id, "MeleeCrossbowPlayer");
    assert!(entries.row_data(0).unwrap().hotbar);
    let click = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
            .unwrap()
            .mock_single_click(PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(16));
    };
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
    click("Condition ID");
    click(entries.row_data(0).unwrap().label.as_str());
    assert_eq!(ui.get_rule_target_id(), "MeleeCrossbowPlayer");
    ui.invoke_rule_select("evaluator".into(), 0);
    ui.invoke_rule_edit("value".into(), "0".into());

    ui.invoke_rule_group("add-condition".into(), 0, 0);
    ui.invoke_rule_select("field".into(), skill as i32);
    ui.invoke_rule_select("mode".into(), 3);
    assert!(ui.get_rule_panel().combo);
    assert!(!ui.get_rule_panel().ammo);
    let observed = ["TempestBellPlayer".into()];
    set_catalog(
        &ui,
        Game::Poe2,
        InspectionRequest::ComboSkills,
        Some(&observed),
        &seen,
        &[],
    );
    assert_eq!(ui.get_rule_combo_skills().row_count(), 1);
    click("Condition ID");
    click(
        ui.get_rule_combo_skills()
            .row_data(0)
            .unwrap()
            .label
            .as_str(),
    );
    assert_eq!(ui.get_rule_target_id(), "TempestBellPlayer");
    ui.invoke_rule_edit("id".into(), "CustomComboSkillPlayer".into());
    ui.invoke_rule_edit("value".into(), "3".into());

    ui.invoke_rule_group("add-condition".into(), 0, 0);
    ui.invoke_rule_select("field".into(), skill as i32);
    ui.invoke_rule_select("mode".into(), 5);
    assert!(ui.get_rule_panel().glory);
    assert!(!ui.get_rule_panel().combo);
    assert!(!ui.get_rule_panel().ammo);
    assert_eq!(ui.get_rule_panel().modes.row_data(5).unwrap(), "Glory");
    let observed = ["WarBannerPlayer".into()];
    set_catalog(
        &ui,
        Game::Poe2,
        InspectionRequest::GlorySkills,
        Some(&observed),
        &seen,
        &observed,
    );
    assert_eq!(ui.get_rule_glory_skills().row_count(), 1);
    assert!(ui.get_rule_glory_skills().row_data(0).unwrap().hotbar);
    click("Condition ID");
    click(
        ui.get_rule_glory_skills()
            .row_data(0)
            .unwrap()
            .label
            .as_str(),
    );
    assert_eq!(ui.get_rule_target_id(), "WarBannerPlayer");
    ui.invoke_rule_select("evaluator".into(), 3);
    ui.invoke_rule_edit("value".into(), "150".into());
    ui.invoke_rule_edit("id".into(), "CustomGlorySkillPlayer".into());
    ui.invoke_rule_group("add-condition".into(), 0, 0);
    ui.invoke_rule_select("field".into(), skill as i32);
    ui.invoke_rule_select("mode".into(), 6);
    assert!(ui.get_rule_panel().monster_power);
    assert!(!ui.get_rule_panel().glory);
    assert_eq!(
        ui.get_rule_panel().modes.row_data(6).unwrap(),
        "Monster Power"
    );
    let observed = ["InfernalCryPlayer".into()];
    set_catalog(
        &ui,
        Game::Poe2,
        InspectionRequest::MonsterPowerSkills,
        Some(&observed),
        &seen,
        &observed,
    );
    assert_eq!(ui.get_rule_monster_power_skills().row_count(), 1);
    assert!(
        ui.get_rule_monster_power_skills()
            .row_data(0)
            .unwrap()
            .hotbar
    );
    click("Condition ID");
    click(
        ui.get_rule_monster_power_skills()
            .row_data(0)
            .unwrap()
            .label
            .as_str(),
    );
    assert_eq!(ui.get_rule_target_id(), "InfernalCryPlayer");
    // The skill picker keeps its gem colour; the whole condition summary
    // remains neutral so it cannot be mistaken for a validation error.
    assert_eq!(
        ui.get_rule_panel().selected_gem,
        skill_label(Game::Poe2, "InfernalCryPlayer").1
    );
    assert_eq!(
        ui.get_rule_panel()
            .groups
            .row_data(0)
            .unwrap()
            .conditions
            .row_data(3)
            .unwrap()
            .gem,
        0
    );
    ui.invoke_rule_edit("value".into(), "20".into());
    ui.invoke_rule_edit("id".into(), "CustomWarcryPlayer".into());
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let saved = editor
        .borrow()
        .store
        .profile_for_edit(Game::Poe2, editor.borrow().store.active_profile_id())
        .unwrap();
    let conditions = &saved.config.custom_rules.rules[0].branches[0].groups[0].conditions;
    assert_eq!(conditions[0].field, Field::SkillAmmo);
    assert_eq!(conditions[0].id, "MeleeCrossbowPlayer");
    assert_eq!(conditions[0].value, 0);
    assert_eq!(conditions[1].field, Field::SkillCombo);
    assert_eq!(conditions[1].id, "CustomComboSkillPlayer");
    assert_eq!(conditions[2].field, Field::SkillGlory);
    assert_eq!(conditions[2].id, "CustomGlorySkillPlayer");
    assert_eq!(conditions[2].value, 150);
    assert_eq!(conditions[2].evaluator, Evaluator::AtLeast);
    assert_eq!(conditions[3].field, Field::SkillMonsterPower);
    assert_eq!(conditions[3].id, "CustomWarcryPlayer");
    assert_eq!(conditions[3].value, 20);

    editor.borrow_mut().game = Game::Poe1;
    render(&editor.borrow(), &ui);
    assert_eq!(ui.get_rule_panel().modes.row_count(), 3);
    assert!(ui
        .get_rule_panel()
        .kinds
        .iter()
        .any(|label| label == "Exerted Attacks"));
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn poe2_skill_pickers_prioritize_current_hotbar_assignments() {
    let observed = ["ChargedStaffPlayer".into(), "TempestBellPlayer".into()];
    let hotbar = [
        "tempestbellplayer".into(),
        "MantraOfDestructionPlayer".into(),
    ];
    let seen = ["RefutationPlayer".into()];
    for request in [
        InspectionRequest::Skills,
        InspectionRequest::BuffSkills,
        InspectionRequest::StoredUseSkills,
    ] {
        let entries: Vec<_> = picker_entries(Game::Poe2, request, Some(&observed), &seen, &hotbar)
            .iter()
            .filter(|entry| !entry.id.is_empty())
            .collect();
        assert_eq!(entries[0].id, "TempestBellPlayer");
        assert!(entries[0].hotbar);
        assert_eq!(entries[1].id, "ChargedStaffPlayer");
        assert!(!entries[1].hotbar);
        assert_eq!(entries[2].id, "RefutationPlayer");
        assert!(entries[2].seen && !entries[2].hotbar);
        assert!(entries.iter().skip(1).all(|entry| !entry.hotbar));
    }

    let poe1 = picker_entries(
        Game::Poe1,
        InspectionRequest::Skills,
        Some(&observed),
        &[],
        &hotbar,
    );
    assert_eq!(poe1.row_data(0).unwrap().id, "ChargedStaffPlayer");
    assert!(poe1.iter().all(|entry| !entry.hotbar));
}
#[test]
fn condition_picker_only_contains_conditions_for_the_selected_game() {
    let labels = |game| {
        visible_kinds(game)
            .map(|(_, kind)| kind.label)
            .collect::<Vec<_>>()
    };
    let poe1 = labels(Game::Poe1);
    let poe2 = labels(Game::Poe2);
    assert!(!poe1.contains(&"Runic Ward"));
    assert!(!poe1.contains(&"Rage"));
    assert!(!poe1.contains(&"Darkness"));
    assert!(!poe1.contains(&"Recent Actions"));
    assert!(!poe1.contains(&"Weapon Set"));
    assert!(poe1.contains(&"Exerted Attacks"));
    assert!(poe2.contains(&"Runic Ward"));
    assert!(poe2.contains(&"Rage"));
    assert!(poe2.contains(&"Darkness"));
    assert!(poe2.contains(&"Recent Actions"));
    assert!(poe2.contains(&"Weapon Set"));
    assert!(!poe2.contains(&"Exerted Attacks"));
    for game in [Game::Poe1, Game::Poe2] {
        assert!(visible_kinds(game)
            .all(|(_, kind)| kind.fields.iter().any(|field| field.supports(game))));
        assert!(labels(game).contains(&"Life"));
        assert!(labels(game).contains(&"Buff"));
    }
}

fn poe2_dry_run_row(ui: &AppWindow, branch: &Branch, reading: Option<f64>) -> DryRunRow {
    show_result(
        ui,
        Game::Poe2,
        InspectionRequest::DryRun,
        branch.clone(),
        Ok(RuleInspection::DryRun {
            conditions: vec![vec![reading]],
            outcome: branch.evaluate(|_| reading),
            channelled: None,
            readiness: None,
            movement: None,
            flask: None,
            deployments: None,
            counters: None,
            skill_bar: None,
            skill_key: None,
            nearby: None,
            entity_buffs: vec![],
        }),
        &[],
    );
    ui.get_dry_run_groups()
        .row_data(0)
        .unwrap()
        .rows
        .row_data(0)
        .unwrap()
}

#[test]
fn weapon_set_picker_saves_the_active_set_number_and_reports_it_in_dry_run() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use slint::platform::PointerEventButton;
    use std::time::Duration;

    let _slint = crate::tests::init_slint_test();
    let path = std::env::temp_dir().join(format!("auto-flask-weapon-set-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let open = || {
        let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
        state.store.select_game(Game::Poe2).unwrap();
        state.game = Game::Poe2;
        state.reload_selected().unwrap();
        state
    };
    let mut state = open();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::PhysicalSize::new(780, 552));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Engage on set 2".into());
    ui.invoke_rule_edit("skill".into(), "EngagePlayer".into());
    ui.invoke_rule_edit("key".into(), "Q".into());
    let kind = ui
        .get_rule_panel()
        .kinds
        .iter()
        .position(|kind| kind == "Weapon Set")
        .unwrap();
    ui.invoke_rule_select("field".into(), kind as i32);
    let panel = ui.get_rule_panel();
    assert_eq!(panel.comparison, 0);
    assert_eq!(ui.get_rule_value(), "1");
    assert!(panel.weapon_set);
    let button = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
    };
    let click = |label: &str| {
        button(label)
            .unwrap_or_else(|| panic!("Missing {label}"))
            .mock_single_click(PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    };
    ui.set_backend_connected(true);
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    click("Active Weapon Set");
    assert!(button("3").is_none());
    show_result(
        &ui,
        Game::Poe2,
        InspectionRequest::WeaponSets,
        Branch::default(),
        Ok(RuleInspection::ThirdWeaponSet(true)),
        &[],
    );
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    click("3");
    assert_eq!(ui.get_rule_value(), "3");
    ui.invoke_save_settings();
    assert_eq!(
        open().saved_config.custom_rules.rules[0].branches[0].groups[0].conditions[0].value,
        3
    );

    // Each opening needs fresh evidence. A saved value remains intact offline.
    ui.set_backend_connected(false);
    click("Active Weapon Set");
    assert!(!ui.get_rule_third_weapon_set());
    assert!(button("3").is_none());
    assert_eq!(ui.get_rule_value(), "3");
    click("2");
    assert_eq!(ui.get_rule_value(), "2");
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let branch = open().saved_config.custom_rules.rules[0].branches[0].clone();
    let condition = &branch.groups[0].conditions[0];
    assert_eq!(condition.field, Field::WeaponSet);
    assert_eq!(condition.evaluator, Evaluator::Equal);
    assert_eq!(condition.value, 2);
    for (reading, result, observed) in [
        (Some(1.0), "Fail", "Observed  1"),
        (Some(2.0), "Pass", "Observed  2"),
        (Some(3.0), "Fail", "Observed  3"),
        (None, "Unavailable", ""),
    ] {
        let row = poe2_dry_run_row(&ui, &branch, reading);
        assert_eq!(row.result, result);
        assert_eq!(row.observed, observed);
        assert!(row.label.contains("Weapon Set = 2"));
    }
    ui.hide().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn recent_actions_persists_no_and_reports_observed_hits_in_dry_run() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use slint::platform::PointerEventButton;
    use std::time::Duration;

    let _slint = crate::tests::init_slint_test();
    let path =
        std::env::temp_dir().join(format!("auto-flask-recent-actions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let open = || {
        let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
        state.store.select_game(Game::Poe2).unwrap();
        state.game = Game::Poe2;
        state.reload_selected().unwrap();
        state
    };
    let mut state = open();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::PhysicalSize::new(780, 552));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Refresh minion damage".into());
    ui.invoke_rule_edit("skill".into(), "EngagePlayer".into());
    ui.invoke_rule_edit("key".into(), "Q".into());
    let kind = ui
        .get_rule_panel()
        .kinds
        .iter()
        .position(|kind| kind == "Recent Actions")
        .unwrap();
    ui.invoke_rule_select("field".into(), kind as i32);
    let panel = ui.get_rule_panel();
    assert!(panel.recent_action && panel.boolean_field);
    assert_eq!(panel.modes.row_data(0).unwrap(), "Hit an Enemy");
    assert_eq!(panel.positive_label, "Yes");
    assert_eq!(panel.negative_label, "No");
    assert_eq!(panel.comparison, 0);
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    for label in ["Condition ID", "Condition Value", "Source Skill"] {
        assert!(ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .is_none());
    }
    for label in ["Recent Action", "Hit an Enemy", "Evaluator", "No"] {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
            .unwrap_or_else(|| panic!("Missing {label}"))
            .mock_single_click(PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    }
    assert_eq!(ui.get_rule_panel().comparison, 1);
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let branch = open().saved_config.custom_rules.rules[0].branches[0].clone();
    let condition = &branch.groups[0].conditions[0];
    assert_eq!(condition.field, Field::HitEnemyRecently);
    assert_eq!(condition.evaluator, Evaluator::NotEqual);
    assert_eq!(condition.value, 1);
    assert_eq!(
        condition_label(&ui, Game::Poe2, condition),
        "Recent Actions · Hit an Enemy · No"
    );
    for (reading, result, observed) in [
        (Some(0.0), "Pass", "Observed  No"),
        (Some(1.0), "Fail", "Observed  Yes"),
        (None, "Unavailable", ""),
    ] {
        let row = poe2_dry_run_row(&ui, &branch, reading);
        assert_eq!(row.result, result);
        assert_eq!(row.observed, observed);
        assert!(row.label.contains("Hit an Enemy · No"));
    }
    ui.hide().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn darkness_condition_edits_and_persists_in_the_poe2_profile() {
    let _slint = crate::tests::init_slint_test();
    let path =
        std::env::temp_dir().join(format!("auto-flask-darkness-editor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    state.store.select_game(Game::Poe2).unwrap();
    state.game = Game::Poe2;
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Darkness Check".into());
    ui.invoke_rule_edit("skill".into(), "SandScourPlayer".into());
    ui.invoke_rule_edit("key".into(), "Q".into());
    let kind = ui
        .get_rule_panel()
        .kinds
        .iter()
        .position(|kind| kind == "Darkness")
        .unwrap();
    ui.invoke_rule_select("field".into(), kind as i32);
    ui.invoke_rule_select("evaluator".into(), 3);
    ui.invoke_rule_edit("value".into(), "20".into());
    let draft = editor.borrow().snapshot(&ui).unwrap();
    let condition = &draft.custom_rules.rules[0].branches[0].groups[0].conditions[0];
    assert_eq!(condition.field, Field::Darkness);
    assert_eq!(condition.evaluator, Evaluator::AtLeast);
    assert_eq!(condition.value, 20);
    ui.invoke_save_settings();
    assert!(
        ui.get_rule_error_message().is_empty(),
        "{}",
        ui.get_rule_error_message()
    );
    assert!(!editor.borrow().is_dirty(&ui));
    let mut reloaded = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    reloaded.store.select_game(Game::Poe2).unwrap();
    reloaded.game = Game::Poe2;
    reloaded.reload_selected().unwrap();
    assert_eq!(reloaded.saved_config.custom_rules, draft.custom_rules);
    ui.hide().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn hold_control_requires_detection_preserves_saved_choice_and_resets_on_action_changes() {
    use i_slint_backend_testing::ElementHandle;
    let _slint = crate::tests::init_slint_test();
    let path =
        std::env::temp_dir().join(format!("auto-flask-channel-editor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    state.store.select_game(Game::Poe2).unwrap();
    state.game = Game::Poe2;
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Channel".into());
    ui.invoke_rule_edit("skill".into(), "ChannelledBloodiedBladePlayer".into());
    ui.invoke_rule_edit("key".into(), "Q".into());
    assert!(!ui.get_rule_panel().hold);
    assert!(ElementHandle::find_by_accessible_label(&ui, "Hold Skill")
        .next()
        .is_none());
    ui.invoke_rule_select("hold".into(), 1);
    assert!(!ui.get_rule_panel().hold);
    let branch = editor.borrow().edit.config.custom_rules.rules[0].branches[0].clone();
    show_result(
        &ui,
        Game::Poe2,
        InspectionRequest::SkillBinding,
        branch,
        Ok(RuleInspection::SkillBinding {
            binding: None,
            channelled: Some(true),
        }),
        &[],
    );
    assert!(ElementHandle::find_by_accessible_label(&ui, "Hold Skill")
        .next()
        .is_some());
    ui.invoke_rule_select("hold".into(), 1);
    assert!(ui.get_rule_panel().hold);
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    let mut loaded = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    loaded.store.select_game(Game::Poe2).unwrap();
    loaded.game = Game::Poe2;
    loaded.reload_selected().unwrap();
    assert!(
        loaded.edit.config.custom_rules.rules[0].branches[0]
            .action
            .hold
    );
    // Saved Hold remains visible without a live reader, so it can be disabled.
    ui.set_rule_channelled(false);
    render(&editor.borrow(), &ui);
    assert!(ElementHandle::find_by_accessible_label(&ui, "Hold Skill")
        .next()
        .is_some());
    ui.invoke_rule_select("hold".into(), 0);
    assert!(!ui.get_rule_panel().hold);
    ui.set_rule_channelled(true);
    render(&editor.borrow(), &ui);
    ui.invoke_rule_select("hold".into(), 1);
    ui.invoke_rule_edit("skill".into(), "IntimidatePlayer".into());
    assert!(!ui.get_rule_panel().hold);
    assert!(!ui.get_rule_panel().channelled);
    ui.invoke_rule_select("action-type".into(), 2);
    assert!(!ui.get_rule_panel().hold);
    assert!(ElementHandle::find_by_accessible_label(&ui, "Hold Skill")
        .next()
        .is_none());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn existing_saved_rule_switches_to_hold_with_only_real_toggle_and_save() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::PointerEventButton;
    let _slint = crate::tests::init_slint_test();
    let path = std::env::temp_dir().join(format!("existing-hold-rule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let legacy = path.join("missing.toml");
    let (mut store, _) =
        poe2_auto_flask::profiles::ProfileStore::open(path.clone(), &legacy).unwrap();
    store.select_game(Game::Poe2).unwrap();
    let profile = store.active_profile_id().to_owned();
    let mut config = store.current().clone();
    let mut rule = Rule::new(1);
    rule.name = "Old Rule".into();
    rule.enabled = true;
    rule.branches[0].action.skill = "ChannelledBloodiedBladePlayer".into();
    rule.branches[0].action.key = "1".into();
    config.custom_rules.enabled = true;
    config.custom_rules.rules = vec![rule];
    store.save_profile(Game::Poe2, &profile, config).unwrap();
    let raw =
        std::fs::read_to_string(path.join("profiles").join(format!("{profile}.toml"))).unwrap();
    assert!(!raw.contains("hold ="), "old profile has no Hold field");
    let (mut backend, _) =
        poe2_auto_flask::profiles::ProfileStore::open(path.clone(), &legacy).unwrap();
    backend.select_game(Game::Poe2).unwrap();
    let before = backend.current().clone();
    let mut state = Editor::open(path.clone(), &legacy).unwrap();
    state.store.select_game(Game::Poe2).unwrap();
    state.game = Game::Poe2;
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::PhysicalSize::new(780, 900));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    crate::bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    ui.invoke_rule_target("open".into(), 0);
    let branch = editor.borrow().edit.config.custom_rules.rules[0].branches[0].clone();
    show_result(
        &ui,
        Game::Poe2,
        InspectionRequest::SkillBinding,
        branch,
        Ok(RuleInspection::SkillBinding {
            binding: None,
            channelled: Some(true),
        }),
        &[],
    );
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
    ElementHandle::find_by_accessible_label(&ui, "Hold Skill")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    assert!(
        editor.borrow().edit.config.custom_rules.rules[0].branches[0]
            .action
            .hold,
        "actual switch updates draft"
    );
    assert!(ui.get_dirty_settings(), "Hold alone marks profile dirty");
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
    assert!(
        matches!(
            backend.check_for_reload(),
            poe2_auto_flask::config::ConfigReload::Reloaded
        ),
        "backend sees Hold-only change"
    );
    let mut expected = before;
    expected.custom_rules.rules[0].branches[0].action.hold = true;
    assert_eq!(
        *backend.current(),
        expected,
        "only Hold changes and it reaches backend config"
    );
    ui.invoke_rule_command("back".into());
    ui.invoke_rule_target("open".into(), 0);
    assert!(
        ui.get_rule_panel().hold,
        "Hold survives reopening the existing rule"
    );
    ui.hide().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn enemy_buff_editor_validates_saves_and_keeps_catalogs_separate_for_both_games() {
    use i_slint_backend_testing::ElementHandle;
    use slint::Model;
    let _slint = crate::tests::init_slint_test();
    for game in [Game::Poe1, Game::Poe2] {
        let path = std::env::temp_dir().join(format!(
            "auto-flask-enemy-buffs-{}-{game:?}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        let legacy = path.join("missing.toml");
        let mut state = Editor::open(path.clone(), &legacy).unwrap();
        state.store.select_game(game).unwrap();
        state.game = game;
        state.reload_selected().unwrap();
        let ui = AppWindow::new().unwrap();
        ui.window().set_size(slint::PhysicalSize::new(780, 800));
        state.update_ui(&ui);
        let editor = Rc::new(RefCell::new(state));
        crate::bind_profile_editor(&ui, &editor);
        ui.set_page(4);
        ui.show().unwrap();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
        assert_eq!(
            ElementHandle::find_by_accessible_label(&ui, "Skills")
                .next()
                .is_some(),
            game == Game::Poe1
        );
        ui.invoke_rule_command("new-rule".into());
        ui.invoke_rule_edit("name".into(), "Blind Check".into());
        ui.invoke_rule_select("action-type".into(), 2);
        ui.invoke_rule_edit("key".into(), "Q".into());
        let index = ui
            .get_rule_panel()
            .kinds
            .iter()
            .position(|kind| kind == "Nearby Enemies")
            .unwrap();
        ui.invoke_rule_select("field".into(), index as i32);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        assert_eq!(ui.get_rule_panel().mode, 0);
        assert_eq!(
            ui.get_rule_panel()
                .modes
                .iter()
                .map(|mode| mode.to_string())
                .collect::<Vec<_>>(),
            ["Count", "Buff"]
        );
        ui.invoke_rule_select("mode".into(), 1);
        assert!(ui.get_rule_panel().enemy_buff_enabled);
        assert!(
            ui.get_rule_error_message().is_empty(),
            "new empty buff filters wait for input"
        );
        ui.invoke_save_settings();
        assert_eq!(ui.get_rule_error_field(), "enemy-buff");
        assert!(!ui.get_rule_error_message().is_empty());
        ui.invoke_rule_edit("enemy-buff".into(), "blinded".into());
        assert!(
            ui.get_rule_error_message().is_empty(),
            "{}",
            ui.get_rule_error_message()
        );
        ui.invoke_rule_select("enemy-buff-state".into(), 1);
        ui.invoke_rule_select("rarity".into(), 2);
        ui.invoke_rule_edit("radius".into(), "80".into());
        let condition = editor.borrow().edit.config.custom_rules.rules[0].branches[0].groups[0]
            .conditions[0]
            .clone();
        let label = condition_label(&ui, game, &condition);
        assert!(
            label.contains("Rare+") && label.contains("blinded · Absent"),
            "{label}"
        );
        ui.invoke_save_settings();
        assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
        let mut loaded = Editor::open(path.clone(), &legacy).unwrap();
        loaded.store.select_game(game).unwrap();
        loaded.game = game;
        loaded.reload_selected().unwrap();
        assert_eq!(
            loaded.edit.config.custom_rules.rules[0].branches[0].groups[0].conditions[0],
            condition
        );
        ui.invoke_rule_select("mode".into(), 0);
        assert_eq!(ui.get_rule_panel().enemy_buff_id, "blinded");
        assert!(!ui.get_rule_panel().enemy_buff_enabled);
        ui.invoke_rule_select("mode".into(), 1);
        assert!(ui.get_rule_panel().enemy_buff_enabled);
        assert_eq!(ui.get_rule_panel().enemy_buff_id, "blinded");
        assert_eq!(ui.get_rule_panel().enemy_buff_state, 1);
        editor
            .borrow()
            .rule_preview
            .remember(game, InspectionRequest::EnemyBuffs, vec!["blinded"]);
        ui.invoke_rule_command("enemy-buffs".into());
        assert!(ui
            .get_rule_enemy_buffs()
            .iter()
            .any(|entry| entry.id == "blinded" && entry.seen));
        assert!(!editor
            .borrow()
            .rule_preview
            .remembered(game, InspectionRequest::Buffs)
            .contains(&"blinded".into()));
        ui.hide().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn owned_distance_filter_round_trips_and_off_retains_the_operator_and_radius() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::PointerEventButton;
    use slint::Model;
    let _slint = crate::tests::init_slint_test();
    for game in [Game::Poe1, Game::Poe2] {
        let path = std::env::temp_dir().join(format!(
            "auto-flask-owned-distance-{}-{game:?}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        let legacy = path.join("missing.toml");
        let mut state = Editor::open(path.clone(), &legacy).unwrap();
        state.store.select_game(game).unwrap();
        state.game = game;
        state.reload_selected().unwrap();
        let ui = AppWindow::new().unwrap();
        ui.window().set_size(slint::PhysicalSize::new(780, 850));
        state.update_ui(&ui);
        let editor = Rc::new(RefCell::new(state));
        crate::bind_profile_editor(&ui, &editor);
        ui.set_page(4);
        ui.show().unwrap();
        ui.invoke_rule_command("new-rule".into());
        ui.invoke_rule_edit("name".into(), "Totem Upkeep".into());
        ui.invoke_rule_select("action-type".into(), 2);
        ui.invoke_rule_edit("key".into(), "Q".into());
        let index = ui
            .get_rule_panel()
            .kinds
            .iter()
            .position(|kind| kind == "Owned Entity")
            .unwrap();
        ui.invoke_rule_select("field".into(), index as i32);
        assert!(!ui.get_rule_panel().distance_enabled);
        assert!(ui.get_rule_panel().is_owned_count);
        ui.invoke_rule_select("evaluator".into(), 4);
        ui.invoke_rule_edit("value".into(), "3".into());
        ui.invoke_rule_edit(
            "entity-skill".into(),
            if game == Game::Poe2 {
                "ArtilleryBallistaPlayer"
            } else {
                "ShockwaveTotem"
            }
            .into(),
        );
        ElementHandle::find_by_accessible_label(&ui, "Filter Owned Entity Distance")
            .next()
            .unwrap()
            .mock_single_click(PointerEventButton::Left);
        assert!(ui.get_rule_panel().distance_enabled);
        assert_eq!(ui.get_rule_panel().distance_operator, 5);
        ui.invoke_rule_edit("radius".into(), "75".into());
        let original = editor.borrow().edit.config.custom_rules.rules[0].branches[0].groups[0]
            .conditions[0]
            .clone();
        assert!(condition_label(&ui, game, &original).contains("Distance ≤ 75"));
        ui.invoke_save_settings();
        assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());
        let mut loaded = Editor::open(path.clone(), &legacy).unwrap();
        loaded.store.select_game(game).unwrap();
        loaded.game = game;
        loaded.reload_selected().unwrap();
        assert_eq!(
            loaded.edit.config.custom_rules.rules[0].branches[0].groups[0].conditions[0],
            original
        );
        ui.invoke_rule_select("distance-operator".into(), 2);
        ui.invoke_rule_select("distance-enabled".into(), 0);
        assert_eq!(ui.get_rule_radius(), "75");
        assert_eq!(ui.get_rule_panel().distance_operator, 2);
        ui.invoke_rule_select("distance-enabled".into(), 1);
        assert_eq!(ui.get_rule_panel().distance_operator, 2);
        ui.invoke_rule_edit("radius".into(), "151".into());
        assert_eq!(ui.get_rule_error_field(), "radius");
        ui.invoke_rule_edit("radius".into(), "0".into());
        assert!(ui.get_rule_error_message().is_empty());
        ui.invoke_rule_select("mode".into(), 1);
        assert!(!ui.get_rule_panel().is_owned_count);
        ui.hide().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}
