use super::*;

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
        Ok(RuleInspection::SkillBinding(Some(key))),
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
    assert!(poe1.contains(&"Exerted Attacks"));
    assert!(poe2.contains(&"Runic Ward"));
    assert!(poe2.contains(&"Rage"));
    assert!(!poe2.contains(&"Exerted Attacks"));
    for game in [Game::Poe1, Game::Poe2] {
        assert!(visible_kinds(game)
            .all(|(_, kind)| kind.fields.iter().any(|field| field.supports(game))));
        assert!(labels(game).contains(&"Life"));
        assert!(labels(game).contains(&"Buff"));
    }
}
