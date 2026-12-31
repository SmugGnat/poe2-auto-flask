use std::sync::{Mutex, MutexGuard};

use super::*;

pub(super) fn init_slint_test() -> MutexGuard<'static, ()> {
    // The Windows test executable can exit early under Proton when
    // several headless Slint contexts initialize at once.
    static SLINT_TESTS: Mutex<()> = Mutex::new(());
    let guard = SLINT_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    i_slint_backend_testing::init_no_event_loop();
    guard
}

#[cfg(windows)]
#[test]
fn custom_rule_counter_conditions_round_trip() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use poe2_auto_flask::rules::Field;
    use slint::platform::PointerEventButton;
    use slint::{Model, ModelRc, VecModel};

    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-rule-counters-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let missing = path.join("missing.toml");
    let mut state = Editor::open(path.clone(), &missing).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(780, 850));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    ui.invoke_rule_command("new-rule".into());
    ui.invoke_rule_edit("name".into(), "Charges".into());
    ui.invoke_rule_edit("skill".into(), "IntimidatingCry".into());
    ui.invoke_rule_edit("key".into(), "T".into());
    let select_kind = |label: &str| {
        let position = ui
            .get_rule_panel()
            .kinds
            .iter()
            .position(|item| item == label)
            .unwrap();
        ui.invoke_rule_select("field".into(), position as i32);
    };
    select_kind("Buff");
    ui.invoke_rule_edit("id".into(), "herald_of_agony_stack".into());
    ui.invoke_rule_select("mode".into(), 2);
    ui.invoke_rule_edit("value".into(), "15".into());
    ui.invoke_rule_edit("source-skill".into(), "HeraldOfAgony".into());
    ui.invoke_rule_command("stackable-buffs".into());
    assert!(ui
        .get_rule_stackable_buffs()
        .iter()
        .any(|entry| entry.id == "fortification"));
    assert!(ui
        .get_rule_stackable_buffs()
        .iter()
        .any(|entry| entry.id == "herald_of_agony_stack"));
    assert!(!ui
        .get_rule_stackable_buffs()
        .iter()
        .any(|entry| entry.id == "onslaught"));
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Buff Source Skill")
            .next()
            .is_some()
    );
    ui.invoke_rule_edit("id".into(), "fortify".into());
    assert_eq!(ui.get_rule_panel().selected_label, "fortification");
    ui.invoke_rule_edit("id".into(), "herald_of_agony_stack".into());

    ui.invoke_rule_group("add-condition".into(), 0, 0);
    select_kind("Skill");
    ui.invoke_rule_select("mode".into(), 2);
    ui.invoke_rule_command("stored-use-skills".into());
    assert!(ui
        .get_rule_stored_use_skills()
        .iter()
        .any(|entry| entry.id == "FlameDash"));
    ui.invoke_rule_edit("id".into(), "Dash".into());
    assert_eq!(
        ui.get_rule_panel().modes.row_data(2).unwrap(),
        "Uses Remaining"
    );
    ui.invoke_rule_group("add-condition".into(), 0, 0);
    select_kind("Exerted Attacks");
    ui.invoke_rule_command("warcries".into());
    assert!(ui
        .get_rule_warcries()
        .iter()
        .any(|entry| entry.id == "IntimidatingCry"));
    assert!(!ui
        .get_rule_warcries()
        .iter()
        .any(|entry| entry.id == "BloodRage"));
    let click = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
            .unwrap()
            .mock_single_click(PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    };
    let menu = || {
        ElementHandle::find_by_element_id(&ui, "SelectField::menu-scroll")
            .next()
            .unwrap()
    };
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    let condition_field = ElementHandle::find_by_accessible_label(&ui, "Condition ID")
        .next()
        .unwrap();
    let field_top = condition_field.absolute_position().y;
    let field_bottom = field_top + condition_field.size().height;
    // Seven rows need to open above. Two rows would fit below as well.
    ui.window()
        .set_size(PhysicalSize::new(780, (field_bottom + 170.0) as u32));
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    click("Condition ID");
    assert_eq!(menu().size().height, 217.0);
    assert!(menu().absolute_position().y + menu().size().height < field_top);
    let entries: Vec<_> = ui
        .get_rule_warcries()
        .iter()
        .filter(|entry| matches!(entry.id.as_str(), "IntimidatingCry" | "RallyingCry"))
        .collect();
    ui.set_rule_warcries(ModelRc::new(VecModel::from(entries)));
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    assert_eq!(menu().size().height, 62.0);
    assert!(menu().absolute_position().y + menu().size().height < field_top);
    click("Intimidating Cry");
    ui.invoke_rule_edit("value".into(), "0".into());
    assert_eq!(ui.get_rule_panel().selected_label, "Intimidating Cry");
    assert_eq!(
        ui.get_rule_panel()
            .groups
            .row_data(0)
            .unwrap()
            .conditions
            .row_data(2)
            .unwrap()
            .gem,
        0
    );
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_displayed_error());

    let saved = Editor::open(path.clone(), &missing).unwrap();
    let conditions = &saved.edit.config.custom_rules.rules[0].branches[0].groups[0].conditions;
    assert_eq!(
        conditions
            .iter()
            .map(|condition| condition.field)
            .collect::<Vec<_>>(),
        [
            Field::BuffStacks,
            Field::SkillUsesRemaining,
            Field::ExertedAttacks
        ]
    );
    assert_eq!(conditions[0].id, "herald_of_agony_stack");
    assert_eq!(conditions[0].source_skill, "HeraldOfAgony");
    assert_eq!(conditions[1].id, "Dash");
    assert_eq!(conditions[2].id, "IntimidatingCry");
    fs::remove_dir_all(path).unwrap();
}

#[cfg(windows)]
#[test]
fn custom_rule_editor_round_trips_groups_and_discards_drafts() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use poe2_auto_flask::rules::{Evaluator, Field, MatchMode};
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::Model;

    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-rules-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let missing = path.join("missing.toml");
    let mut state = Editor::open(path.clone(), &missing).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(780, 1300));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();

    let click = |label: &str, role: Option<AccessibleRole>| {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
        let button = ElementHandle::find_by_accessible_label(&ui, label)
            .find(|element| role.is_none() || element.accessible_role() == role)
            .unwrap_or_else(|| panic!("Missing control {label}"));
        button.mock_single_click(PointerEventButton::Left);
    };
    let button = |label| click(label, Some(AccessibleRole::Button));
    assert_eq!(ui.get_rule_rows().row_count(), 0);
    assert_eq!(ui.get_active_rule_count(), 0);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Enable Custom Rules")
            .next()
            .is_none()
    );
    let has_control = |label| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .is_some()
    };
    button("Add Rule");
    assert_eq!(ui.get_rule_panel().condition_index, 0);
    assert!(has_control("Back to Rules"));
    assert!(!has_control("Add Rule"));
    assert_eq!(ui.get_rule_name().as_str(), "");
    assert_eq!(ui.get_rule_error_field().as_str(), "");
    let press = |text| ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    let release = |text| {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text })
    };
    let type_key = |text: SharedString| {
        press(text.clone());
        release(text);
    };
    for ch in "Rare pack".chars() {
        type_key(ch.to_string().into());
    }
    assert_eq!(
        editor.borrow().edit.config.custom_rules.rules[0].name,
        "Rare pack"
    );
    press(Key::Control.into());
    type_key("a".into());
    release(Key::Control.into());
    type_key(Key::Backspace.into());
    assert_eq!(ui.get_rule_name().as_str(), "");
    button("Back to Rules");
    button("Save");
    assert!(has_control("Back to Rules"));
    assert_eq!(ui.get_rule_error_field().as_str(), "name");
    assert!(ui.get_displayed_error().contains("Enter a rule name"));
    assert!(Editor::open(path.clone(), &missing)
        .unwrap()
        .edit
        .config
        .custom_rules
        .rules
        .is_empty());
    for ch in "Rare pack".chars() {
        type_key(ch.to_string().into());
    }
    assert_eq!(ui.get_rule_name().as_str(), "Rare pack");
    assert_eq!(ui.get_rule_error_field().as_str(), "");
    assert!(ui.get_displayed_error().is_empty());
    type_key(Key::Return.into());
    button("Enable Rare pack");
    assert!(editor.borrow().edit.config.custom_rules.rules[0].enabled);
    button("Rule Keybind");
    ElementHandle::find_by_accessible_label(&ui, "Rule Keybind")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Middle);
    assert_eq!(ui.get_rule_panel().key.as_str(), "Middle Click");
    ui.invoke_rule_edit("skill".into(), "bad skill".into());
    assert_eq!(ui.get_rule_error_field().as_str(), "skill");
    ui.invoke_save_settings();
    assert!(ui.get_displayed_error().contains("exact skill ID"));
    ui.invoke_rule_edit("skill".into(), "BloodRage".into());
    assert_eq!(ui.get_rule_error_field().as_str(), "");
    button("Cast Skill");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Search or Type ID")
            .next()
            .is_some()
    );
    for ch in "CustomSkill".chars() {
        type_key(ch.to_string().into());
    }
    type_key(Key::Return.into());
    assert_eq!(
        editor.borrow().edit.config.custom_rules.rules[0].branches[0]
            .action
            .skill,
        "CustomSkill"
    );
    button("Cast Skill");
    button("Blood Rage");
    assert_eq!(
        editor.borrow().edit.config.custom_rules.rules[0].branches[0]
            .action
            .skill,
        "BloodRage"
    );

    button("Edit Condition 1");
    button("Condition Mode");
    let percent = ElementHandle::find_by_accessible_label(&ui, "Percent")
        .find(|item| item.accessible_role() == Some(AccessibleRole::Button))
        .unwrap();
    assert!(percent.size().width >= 105.0);
    button("Percent");
    button("Evaluator");
    let comparator = ElementHandle::find_by_accessible_label(&ui, "≥")
        .find(|item| item.accessible_role() == Some(AccessibleRole::Button))
        .unwrap();
    assert!(comparator.size().width >= 70.0);
    assert_eq!(
        comparator.accessible_description().unwrap(),
        "Greater than or equal to"
    );
    button("≥");

    button("Add Condition");
    let field = ui
        .get_rule_panel()
        .kinds
        .iter()
        .position(|field| field == "Nearby Enemies")
        .unwrap();
    ui.invoke_rule_select("field".into(), field as i32);
    ui.invoke_rule_edit("value".into(), "3".into());
    ui.invoke_rule_edit("radius".into(), "151".into());
    button("Back to Rules");
    button("Save");
    assert_eq!(ui.get_rule_error_field().as_str(), "radius");
    assert_eq!(ui.get_rule_panel().condition_index, 1);
    ui.invoke_rule_edit("radius".into(), "100".into());
    assert_eq!(ui.get_rule_error_field().as_str(), "");
    ui.invoke_rule_select("rarity".into(), 2);
    ui.invoke_rule_select("evaluator".into(), 2);
    button("Add Group");
    let kind = |label| {
        ui.get_rule_panel()
            .kinds
            .iter()
            .position(|field| field == label)
            .unwrap() as i32
    };
    ui.invoke_rule_select("field".into(), kind("Buff"));
    assert!(ui.get_displayed_error().is_empty());
    ui.invoke_rule_command("test".into());
    let message = ui.get_displayed_error();
    assert_eq!(
        message.as_str(),
        "Error · Group 2 · Condition 1 · Enter a valid name or ID (1–128 characters)"
    );
    ui.window().set_size(PhysicalSize::new(780, 470));
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    let banner = ElementHandle::find_by_accessible_label(&ui, &message)
        .next()
        .unwrap();
    let banner_y = banner.absolute_position().y;
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(490.0, 340.0),
        delta_x: 0.0,
        delta_y: -280.0,
    });
    assert_eq!(banner.absolute_position().y, banner_y);
    assert!(banner_y < 110.0);
    ui.window().set_size(PhysicalSize::new(780, 1300));
    button("Condition ID");
    button("blood_rage");
    assert!(ui.get_displayed_error().is_empty());
    ui.invoke_rule_select("evaluator".into(), 1);
    ui.invoke_rule_group("add-condition".into(), 1, 0);
    ui.invoke_rule_select("field".into(), kind("Skill"));
    ui.invoke_rule_select("mode".into(), 1);
    assert!(ui.get_displayed_error().is_empty());
    button("Condition ID");
    button("Convocation");
    button("Group Match");
    ui.invoke_rule_group("add-condition".into(), 1, 0);
    ui.invoke_rule_select("field".into(), kind("Owned Entity"));
    button("Entity Source Skill");
    button("Any Owned Entity");
    button("Entity Source Skill");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    for ch in "RaiseSpectre".chars() {
        type_key(ch.to_string().into());
    }
    type_key(Key::Return.into());
    ui.invoke_rule_select("mode".into(), 1);
    assert_eq!(
        ui.get_rule_panel().source_skill_label.as_str(),
        "Raise Spectre"
    );
    assert!(ui.get_displayed_error().is_empty());
    button("Condition ID");
    assert!(
        ElementHandle::find_by_element_id(&ui, "SelectField::menu-scroll")
            .any(|panel| panel.size().height == 62.0)
    );
    let owned_buff = ElementHandle::find_by_accessible_label(&ui, "offering_defensive")
        .find(|item| item.accessible_role() == Some(AccessibleRole::Button))
        .unwrap();
    assert!(owned_buff.size().width >= 300.0);
    button("offering_defensive");
    button("Back to Rules");
    assert_eq!(ui.get_rule_panel().rule_index, -1);
    assert!(has_control("Add Rule"));
    assert!(!has_control("Cast Skill"));
    assert!(ui.get_dirty_settings());
    click("Rare pack", None);
    assert_eq!(ui.get_rule_panel().rule_index, -1);
    let pencil = ElementHandle::find_by_accessible_label(&ui, "Edit Rare pack")
        .next()
        .unwrap();
    let pos = pencil.absolute_position();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(pos.x + 10.0, pos.y + 10.0),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(230));
    assert!(ui.global::<StatusTooltipState>().get_visible());
    button("Edit Rare pack");
    assert!(!ui.global::<StatusTooltipState>().get_visible());
    assert_eq!(ui.get_rule_panel().condition_index, -1);
    assert!(!has_control("Done"));
    button("Edit Condition 2");
    assert_eq!(ui.get_rule_panel().condition_index, 1);
    button("Done");
    assert_eq!(ui.get_rule_panel().condition_index, -1);
    assert_eq!(ui.get_rule_name().as_str(), "Rare pack");
    assert_eq!(ui.get_rule_panel().key.as_str(), "Middle Click");
    assert_eq!(ui.get_rule_panel().groups.row_count(), 2);
    let summary = ui
        .get_rule_panel()
        .groups
        .row_data(0)
        .unwrap()
        .conditions
        .row_data(1)
        .unwrap()
        .label;
    assert!(summary.contains("Rare+"));
    ui.invoke_rule_command("test".into());
    assert!(
        ui.get_rule_feedback().contains("Validation passed"),
        "{}",
        ui.get_rule_feedback()
    );
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings(), "{}", ui.get_rule_feedback());
    let reopened = Editor::open(path.clone(), &missing).unwrap();
    let custom = &reopened.edit.config.custom_rules;
    assert!(custom.enabled);
    let rule = &custom.rules[0];
    assert!(rule.enabled);
    assert_eq!(rule.name, "Rare pack");
    let branch = &rule.branches[0];
    assert_eq!(branch.mode, MatchMode::Any);
    assert_eq!(branch.action.key, "Middle Click");
    assert_eq!(branch.groups.len(), 2);
    let nearby = &branch.groups[0].conditions[1];
    assert_eq!(nearby.field, Field::NearbyEnemies);
    assert_eq!(nearby.evaluator, Evaluator::Greater);
    assert_eq!((nearby.value, nearby.radius, nearby.rarity), (3, 100, 2));
    let buff = &branch.groups[1].conditions[0];
    assert_eq!(
        (buff.field, buff.evaluator, buff.id.as_str()),
        (Field::PlayerBuff, Evaluator::NotEqual, "blood_rage")
    );
    let skill = &branch.groups[1].conditions[1];
    assert_eq!(
        (skill.field, skill.id.as_str()),
        (Field::SkillReady, "Convocation")
    );

    let entity = &branch.groups[1].conditions[2];
    assert_eq!(entity.entity_skill, "RaiseSpectre");
    assert_eq!(
        (entity.field, entity.id.as_str()),
        (Field::OwnedEntityBuff, "offering_defensive")
    );

    button("Back to Rules");
    assert_eq!(ui.get_rule_panel().rule_index, -1);
    button("Actions for Rare pack");
    button("Duplicate");
    assert_eq!(ui.get_rule_panel().rule_index, 1);
    assert_eq!(
        ui.get_rule_rows().row_data(1).unwrap().name.as_str(),
        "Rare pack Copy"
    );
    assert!(!ui.get_rule_rows().row_data(1).unwrap().enabled);
    assert!(!has_control("Actions for Rare pack"));
    button("Back to Rules");
    let copy = ElementHandle::find_by_accessible_label(&ui, "Edit Rare pack Copy")
        .next()
        .unwrap();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(5., 5.),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
    assert!((0.4..0.65).contains(&copy.computed_opacity()));
    let p = copy.absolute_position();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(p.x + 10., p.y + 10.),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
    assert!(
        (0.4..0.65).contains(&copy.computed_opacity()),
        "hovering Edit must leave the disabled rule dim"
    );
    button("Actions for Rare pack Copy");
    button("Delete");
    assert_eq!(ui.get_rule_rows().row_count(), 1);
    button("Actions for Rare pack");
    button("Rename");
    assert_eq!(ui.get_rule_panel().rule_index, 0);
    assert!(ui.get_rule_panel().focus_name);
    ui.invoke_rule_edit("name".into(), "Unsaved Name".into());
    ui.invoke_discard_settings();
    assert!(!ui.get_dirty_settings());
    assert_eq!(ui.get_rule_panel().rule_index, -1);
    assert_eq!(editor.borrow().edit.config.custom_rules.rules.len(), 1);
    assert_eq!(
        ui.get_rule_rows().row_data(0).unwrap().name.as_str(),
        "Rare pack"
    );
    ui.hide().unwrap();
    fs::remove_dir_all(path).unwrap();
}

#[cfg(windows)]
#[test]
fn shared_key_conflicts_point_to_the_rule_or_preset_just_enabled() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use poe2_auto_flask::rules::Rule;
    use slint::platform::PointerEventButton;

    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-shared-key-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let missing = path.join("missing.toml");
    let mut state = Editor::open(path.clone(), &missing).unwrap();
    let mut config = state.edit.config.clone();
    let mut first = Rule::new(1);
    first.name = "Earlier Rule".into();
    first.branches[0].action.key = "Ctrl+K".into();
    let mut second = first.clone();
    second.id = 2;
    second.name = "Current Owner".into();
    second.enabled = true;
    config.custom_rules.enabled = true;
    config.custom_rules.rules = vec![first, second];
    config.poe1.skills.blood_rage.key = "Ctrl+K".into();
    state
        .store
        .save_profile(Game::Poe1, &state.edit.info.id, config)
        .unwrap();
    state.reload_selected().unwrap();

    let ui = AppWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(780, 1300));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.set_page(4);
    ui.show().unwrap();
    let button = |label: &str| {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|el| el.accessible_role() == Some(AccessibleRole::Button))
            .unwrap_or_else(|| panic!("Missing {label}"))
            .mock_single_click(PointerEventButton::Left);
    };

    assert!(ui.get_displayed_error().is_empty());
    button("Enable Earlier Rule");
    assert_eq!(
        ui.get_displayed_error().as_str(),
        "Error · Earlier Rule · Ctrl+K is already used by Current Owner. Change the keybind."
    );
    ui.invoke_save_settings();
    assert_eq!(ui.get_rule_name().as_str(), "Earlier Rule");
    assert_eq!(ui.get_rule_error_field().as_str(), "key");
    assert_eq!(
        ui.get_displayed_error().as_str(),
        "Error · Ctrl+K is already used by Current Owner. Change the keybind."
    );
    ui.invoke_rule_edit("key".into(), "Ctrl+L".into());
    assert!(ui.get_displayed_error().is_empty());
    ui.invoke_save_settings();

    ui.set_page(1);
    button("Blood Rage enabled");
    assert_eq!(
        ui.get_displayed_error().as_str(),
        "Error · Blood Rage · Ctrl+K is already used by Current Owner. Change the keybind."
    );
    ui.invoke_save_settings();
    assert!(ui.get_dirty_settings());
    ui.set_blood_key("Ctrl+J".into());
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    assert!(ui.get_displayed_error().is_empty());
    ui.invoke_save_settings();
    assert!(!ui.get_dirty_settings());
    let saved = Editor::open(path.clone(), &missing).unwrap();
    assert!(saved.edit.config.poe1.skills.blood_rage.enabled);
    assert_eq!(saved.edit.config.poe1.skills.blood_rage.key, "Ctrl+J");
    ui.hide().unwrap();
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn threshold_rejects_non_finite_invalid_and_empty() {
    assert_eq!(parse_percent("57.5", "Life").unwrap(), 57.5);
    assert_eq!(parse_percent("57,5", "Life").unwrap(), 57.5);
    assert!(parse_percent("nan", "Life").is_err());
    assert!(parse_percent("100", "Life").is_err());
    assert!(parse_percent("", "Mana").is_err());
    assert_eq!(parse_integer("42", "count", 1, 512).unwrap(), 42);
    assert!(parse_integer("2.5", "count", 1, 512).is_err());
    assert!(parse_integer("513", "count", 1, 512).is_err());
}

#[test]
fn recovery_cards_fold_independently_and_save_advanced_drafts_for_both_games() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    let _slint = init_slint_test();
    for (game, suffix) in [(Game::Poe1, "poe1"), (Game::Poe2, "poe2")] {
        let path = env::temp_dir().join(format!(
            "auto-flask-recovery-{suffix}-{}",
            std::process::id()
        ));
        let missing = path.join("missing.toml");
        let mut state = Editor::open(path.clone(), &missing).unwrap();
        state.store.select_game(game).unwrap();
        state.game = game;
        state.reload_selected().unwrap();
        let ui = AppWindow::new().unwrap();
        ui.window().set_size(PhysicalSize::new(710, 1000));
        state.update_ui(&ui);
        let editor = Rc::new(RefCell::new(state));
        bind_profile_editor(&ui, &editor);
        ui.show().unwrap();

        let refresh = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
        let control = |label: &str| ElementHandle::find_by_accessible_label(&ui, label).next();
        let click = |label: &str| {
            control(label)
                .unwrap_or_else(|| panic!("Missing recovery control: {label}"))
                .mock_single_click(PointerEventButton::Left);
            refresh();
        };
        refresh();
        assert!(!ui.get_life_expanded() && !ui.get_mana_expanded());
        assert_eq!(ui.get_life_threshold().as_str(), "60");
        assert_eq!(ui.get_mana_threshold().as_str(), "30");
        assert!(control("Life threshold").is_some());
        assert!(control("Mana threshold").is_some());
        assert!(control("Life Random Threshold").is_none());
        ui.set_life_threshold("55.5".into());
        refresh();
        assert!(ui.get_dirty_settings());
        ui.invoke_save_settings();
        assert_eq!(editor.borrow().saved_config.health.threshold_percent, 55.5);

        click("Life options");
        assert!(ui.get_life_expanded() && !ui.get_mana_expanded());
        assert!(!ui.get_dirty_settings());
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Return.into(),
        });
        ui.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Return.into(),
        });
        refresh();
        assert!(!ui.get_life_expanded());
        click("Mana options");
        assert!(!ui.get_life_expanded() && ui.get_mana_expanded());
        assert!(control("Mana Critical Life").is_none());
        assert!(control("Mana Repeat Interval minimum").is_none());
        assert!(!ui.get_dirty_settings());
        click("Life options");
        assert!(control("Life Reaction Delay minimum").is_none());
        let opacity = |label| control(label).unwrap().computed_opacity();
        let off = opacity("Life Random Threshold");
        assert!((0.5..0.6).contains(&off));
        assert_eq!(opacity("Mana Repeat Interval"), off);
        assert_eq!(opacity("Life Critical Life"), off);
        click("Life Random Threshold");
        assert_eq!(opacity("Life Random Threshold"), 1.);
        assert_eq!(opacity("Life Reaction Delay"), off);
        click("Life enabled");
        assert_eq!(opacity("Life Random Threshold"), off);
        assert_eq!(opacity("Life Reaction Delay"), off);
        click("Life enabled");
        assert_eq!(opacity("Life Random Threshold"), 1.);
        click("Life Random Threshold");
        assert_eq!(opacity("Life Random Threshold"), off);
        click("Life Random Threshold");
        assert!(control("Life Random Threshold minimum").is_some());
        assert!(control("Life threshold").is_none());
        click("Life Reaction Delay");
        let critical_info = || control("About Critical Life").unwrap();
        let icon = critical_info();
        let p = icon.absolute_position();
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(p.x + 6., p.y + 6.),
        });
        refresh();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(230));
        assert!(ui.global::<StatusTooltipState>().get_visible());
        let tip = ElementHandle::find_by_element_id(&ui, "AppWindow::status-tooltip")
            .next()
            .unwrap();
        assert!(
            tip.size().width < 420. && tip.size().height > 50.,
            "{:?}",
            tip.size()
        );
        click("Life Critical Life");
        assert_eq!(critical_info().absolute_position(), p);
        click("Mana Repeat Interval");
        assert_eq!(opacity("Mana Repeat Interval"), 1.);
        assert_eq!(opacity("Life Critical Life"), 1.);
        assert!(ui.get_dirty_settings());

        // At minimum width the revealed fields stay on the switch's row.
        let assert_inline = |switch: &str, fields: &[&str]| {
            let toggle = control(switch).unwrap();
            let center = toggle.absolute_position().y + toggle.size().height / 2.0;
            let mut previous_right = 0.0;
            for name in fields {
                let input = control(name).unwrap();
                let pos = input.absolute_position();
                assert!(
                    (pos.y + input.size().height / 2.0 - center).abs() <= 1.0,
                    "{name}"
                );
                assert!(pos.x >= previous_right, "{name}");
                previous_right = pos.x + input.size().width;
            }
            assert!(previous_right < toggle.absolute_position().x);
            assert!(toggle.absolute_position().x + toggle.size().width <= 710.0);
        };
        for name in [
            "Life Random Threshold",
            "Life Reaction Delay",
            "Mana Repeat Interval",
        ] {
            assert_inline(
                name,
                &[&format!("{name} minimum"), &format!("{name} maximum")],
            );
        }
        assert_inline(
            "Life Critical Life",
            &["About Critical Life", "Critical Life threshold"],
        );

        let mut life = ui.get_life_advanced();
        life.random_min = "61.5".into();
        life.delay_min = "0".into();
        life.delay_max = "10000".into();
        life.critical_percent = "21.5".into();
        ui.set_life_advanced(life.clone());
        ui.invoke_save_settings();
        assert!(ui
            .get_displayed_error()
            .contains("Random Threshold minimum"));
        life.random_min = "49,5".into();
        life.random_max = "49.5".into();
        ui.set_life_advanced(life);
        let mut mana = ui.get_mana_advanced();
        mana.repeat_min = "99".into();
        ui.set_mana_advanced(mana.clone());
        ui.invoke_save_settings();
        assert!(ui
            .get_displayed_error()
            .contains("Mana Repeat Interval minimum"));
        mana.repeat_min = "100".into();
        mana.repeat_max = "100".into();
        ui.set_mana_advanced(mana);
        click("Life options");
        assert!(control("Life Random Threshold minimum").is_none());
        assert!(control("Life threshold").is_none());
        ui.invoke_save_settings();
        refresh();
        let saved = editor.borrow().saved_config.clone();
        assert_eq!(saved.health.threshold_percent, 55.5);
        assert_eq!(saved.health.random_threshold.min, 49.5);
        assert_eq!(saved.health.random_threshold.max, 49.5);
        assert_eq!(saved.health.reaction_delay.max_ms, 10_000);
        assert_eq!(saved.health.critical_percent, 21.5);
        assert_eq!(saved.mana.repeat_interval.min_ms, 100);
        assert!(!ui.get_dirty_settings());

        click("Life options");
        click("Life Random Threshold");
        assert_eq!(ui.get_life_threshold().as_str(), "55.5");
        assert!(control("Life threshold").is_some());
        let mut life = ui.get_life_advanced();
        life.random_min = "".into();
        ui.set_life_advanced(life);
        assert_eq!(
            editor
                .borrow()
                .snapshot(&ui)
                .unwrap()
                .health
                .random_threshold
                .min,
            49.5
        );
        ui.invoke_discard_settings();
        assert_eq!(ui.get_life_advanced().random_min.as_str(), "49.5");
        assert!(ui.get_life_advanced().random_enabled);
        click("Life options");
        assert!(!ui.get_dirty_settings());

        ui.hide().unwrap();
        let (mut store, _) = ProfileStore::open(path.clone(), &missing).unwrap();
        store.select_game(game).unwrap();
        assert!(!store.settings().ui.life_expanded);
        assert!(store.settings().ui.mana_expanded);
        assert_eq!(
            store
                .profile_for_edit(game, store.active_profile_id())
                .unwrap()
                .config,
            saved,
        );
        fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn sampled_recovery_threshold_requires_matching_applied_settings_and_a_clean_draft() {
    use i_slint_backend_testing::ElementHandle;
    use poe2_auto_flask::runtime::AppliedSettings;

    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-recovery-sample-{}", std::process::id()));
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let id = state.edit.info.id.clone();
    let mut config = state.saved_config.clone();
    config.health.random_threshold.enabled = true;
    state
        .store
        .save_profile(state.game, &id, config.clone())
        .unwrap();
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.show().unwrap();

    let mut backend = BackendStatus {
        connection: Connection::Connected,
        game: Some(Game::Poe1),
        enabled: true,
        focused: false,
        applied: Some(AppliedSettings {
            profile_id: Some(id),
            config,
            automation_key: "F11".into(),
        }),
        recovery_thresholds: [Some(57.25), Some(24.5)],
        ..BackendStatus::default()
    };
    let show_sample = |state: &BackendStatus| {
        editor.borrow().update_recovery_samples(&ui, state);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    };
    let sample_visible = || {
        ElementHandle::find_by_element_id(&ui, "RecoveryCard::sampled-threshold-label")
            .next()
            .is_some()
    };
    show_sample(&backend);
    assert!(sample_visible());
    assert_eq!(ui.get_life_sampled_threshold().as_str(), "57.25");
    assert!(ui.get_mana_sampled_threshold().is_empty());
    ui.set_mana_threshold("41".into());
    show_sample(&backend);
    assert!(ui.get_dirty_settings());
    assert!(!sample_visible());
    ui.invoke_save_settings();
    show_sample(&backend);
    assert!(!ui.get_dirty_settings());
    assert!(!sample_visible());
    backend
        .applied
        .as_mut()
        .unwrap()
        .config
        .mana
        .threshold_percent = 41.0;
    show_sample(&backend);
    assert!(sample_visible());
    backend.enabled = false;
    show_sample(&backend);
    assert!(!sample_visible());
    backend.enabled = true;
    backend.game = Some(Game::Poe2);
    show_sample(&backend);
    assert!(!sample_visible());
    backend.game = Some(Game::Poe1);
    backend.applied.as_mut().unwrap().profile_id = Some("other-profile".into());
    show_sample(&backend);
    assert!(!sample_visible());

    ui.hide().unwrap();
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn edits_reveal_save_discard_without_a_refresh_timer_on_every_page() {
    use i_slint_backend_testing::ElementHandle;
    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-footer-{}", std::process::id()));
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(710, 470));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.show().unwrap();
    // A missed compositor restore notification must not suppress edits.
    ui.set_presentation_active(false);
    ui.set_life_threshold("43".into());
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(ui.get_dirty_settings());
    for page in 0..4 {
        ui.set_page(page);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        for label in ["Save", "Discard"] {
            let button = ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap();
            let position = button.absolute_position();
            assert!(button.size().height > 0.0);
            assert!(position.y >= 0.0 && position.y + button.size().height <= 470.0);
        }
    }
    ui.invoke_discard_settings();
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(!ui.get_dirty_settings());
    ui.set_hideout(!ui.get_hideout());
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(ui.get_dirty_settings());
    ui.invoke_save_settings();
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(!ui.get_dirty_settings());
    ui.set_mana_threshold("".into());
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(ui.get_dirty_settings());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn hidden_editor_stops_refreshing_and_restores_external_changes_without_losing_drafts() {
    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-visibility-{}", std::process::id()));
    let mut editor = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let id = editor.edit.info.id.clone();
    let game = editor.game;
    let ui = AppWindow::new().unwrap();
    editor.update_ui(&ui);
    let editor = Rc::new(RefCell::new(editor));
    ui.show().unwrap();
    let presentation = start_editor_refresh(&ui, &editor);
    presentation.set_active(&ui, false);
    ui.hide().unwrap();
    assert!(!presentation.refresh.running());

    let mut config = editor.borrow().edit.config.clone();
    config.health.threshold_percent = 47.0;
    editor
        .borrow_mut()
        .store
        .save_profile(game, &id, config.clone())
        .unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(10));
    assert_eq!(ui.get_life_threshold().as_str(), "60");

    presentation.show(&ui);
    assert!(presentation.refresh.running());
    assert_eq!(ui.get_life_threshold().as_str(), "47");
    ui.set_life_threshold("51".into());
    presentation.set_active(&ui, false);
    ui.hide().unwrap();
    config.health.threshold_percent = 72.0;
    editor
        .borrow_mut()
        .store
        .save_profile(game, &id, config)
        .unwrap();
    presentation.show(&ui);
    assert_eq!(ui.get_life_threshold().as_str(), "51");
    assert!(ui.get_dirty_settings());
    fs::remove_dir_all(path).unwrap();
}
#[test]
fn steam_context_id_maps_to_configured_game_without_claiming_connection() {
    assert_eq!(Game::from_steam_app_id("238960"), Some(Game::Poe1));
    assert_eq!(Game::from_steam_app_id("2694490"), Some(Game::Poe2));
    assert_eq!(Game::from_steam_app_id("unknown"), None);
}

#[test]
fn guard_shield_drafts_validate_save_discard_and_survive_restart() {
    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-guard-shield-{}", std::process::id()));
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let mut config = state.saved_config.clone();
    config.poe1.skills.molten_shell.enabled = true;
    config.poe1.skills.steelskin.enabled = true;
    config.poe1.skills.immortal_call.enabled = true;
    state
        .store
        .save_profile(state.game, &state.edit.info.id, config)
        .unwrap();
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.show().unwrap();
    assert_eq!(ui.get_molten_shield().as_str(), "0");
    assert_eq!(ui.get_steel_shield().as_str(), "0");
    assert_eq!(ui.get_immortal_shield().as_str(), "0");
    ui.set_molten_shield("95".into());
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(ui.get_dirty_settings());
    ui.invoke_discard_settings();
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert_eq!(ui.get_molten_shield().as_str(), "0");
    assert!(!ui.get_dirty_settings());

    ui.set_molten_life("80".into());
    ui.set_molten_shield("95".into());
    ui.set_steel_life("90".into());
    ui.set_steel_shield("50".into());
    ui.set_immortal_life("70".into());
    ui.set_immortal_shield("85".into());
    ui.set_molten_expanded(false);
    ui.set_steel_expanded(false);
    ui.set_immortal_expanded(false);
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    let draft = editor.borrow().snapshot(&ui).unwrap();
    assert_eq!(draft.poe1.skills.molten_shell.shield_threshold_percent, 95);
    assert_eq!(draft.poe1.skills.steelskin.shield_threshold_percent, 50);
    assert_eq!(draft.poe1.skills.immortal_call.shield_threshold_percent, 85);
    for bad in ["", "-1", "100", "1.5", "1yt"] {
        ui.set_steel_shield(bad.into());
        assert!(editor.borrow().snapshot(&ui).is_err(), "{bad}");
    }
    ui.invoke_save_settings();
    assert_eq!(
        editor
            .borrow()
            .saved_config
            .poe1
            .skills
            .molten_shell
            .shield_threshold_percent,
        0
    );
    ui.set_steel_shield("50".into());
    for bad in ["", "-1", "100", "1.5", "1yt"] {
        ui.set_immortal_shield(bad.into());
        assert!(editor.borrow().snapshot(&ui).is_err(), "{bad}");
    }
    ui.set_immortal_shield("85".into());
    ui.invoke_save_settings();
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(!ui.get_dirty_settings());
    let mut reopened = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let restored = AppWindow::new().unwrap();
    reopened.update_ui(&restored);
    assert_eq!(restored.get_molten_life().as_str(), "80");
    assert_eq!(restored.get_molten_shield().as_str(), "95");
    assert_eq!(restored.get_steel_life().as_str(), "90");
    assert_eq!(restored.get_steel_shield().as_str(), "50");
    assert_eq!(restored.get_immortal_life().as_str(), "70");
    assert_eq!(restored.get_immortal_shield().as_str(), "85");
    assert!(!restored.get_molten_expanded());
    assert!(!restored.get_steel_expanded());
    assert!(!restored.get_immortal_expanded());
    // Zero is accepted and saved as a disabled Shield condition.
    ui.set_molten_shield("0".into());
    ui.set_immortal_shield("0".into());
    ui.invoke_save_settings();
    assert_eq!(
        editor
            .borrow()
            .saved_config
            .poe1
            .skills
            .molten_shell
            .shield_threshold_percent,
        0
    );
    assert_eq!(
        editor
            .borrow()
            .saved_config
            .poe1
            .skills
            .immortal_call
            .shield_threshold_percent,
        0
    );
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn detected_skills_filter_keeps_hidden_settings_and_preserves_an_open_draft() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::PointerEventButton;

    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-skill-filter-{}", std::process::id()));
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let mut config = state.saved_config.clone();
    config.poe1.skills.molten_shell.enabled = true;
    config.poe1.skills.molten_shell.shield_threshold_percent = 75;
    config.poe1.skills.blood_rage.enabled = true;
    state
        .store
        .save_profile(state.game, &state.edit.info.id, config.clone())
        .unwrap();
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    let demand = Rc::new(std::cell::Cell::new(false));
    let observed_demand = demand.clone();
    ui.on_skill_detection_changed(move |active| observed_demand.set(active));
    ui.window().set_size(PhysicalSize::new(780, 1600));
    ui.set_page(1);
    ui.show().unwrap();
    let has = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .is_some()
    };
    let flush = || i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    let found = DetectedSkills {
        known: true,
        molten_shell: true,
        focus: true,
        bone_offering: true,
        ..Default::default()
    };
    let empty = DetectedSkills {
        known: true,
        ..Default::default()
    };

    flush();
    assert!(demand.get(), "Entering Skills starts detection");
    ui.set_presentation_active(false);
    flush();
    assert!(!demand.get(), "Hiding the window stops detection");
    ui.set_presentation_active(true);
    flush();
    assert!(demand.get(), "Restoring Skills starts detection again");
    assert!(
        has("Blood Rage enabled"),
        "Offline editing shows the catalog"
    );
    ui.set_detected_skills(found.clone());
    flush();
    assert!(!has("Blood Rage enabled"));
    assert!(has("Molten Shell enabled"));
    assert!(has("Focus enabled"), "Disabled presets can be detected");
    assert!(has("Bone Offering enabled"));
    assert!(!ui.get_dirty_settings());
    assert_eq!(editor.borrow().snapshot(&ui).unwrap(), config);

    ui.set_molten_shield("85".into());
    flush();
    assert!(ui.get_dirty_settings());
    ui.set_detected_skills(empty.clone());
    flush();
    assert!(
        has("Molten Shell keybind"),
        "Keep the card visible while editing"
    );
    ui.invoke_save_settings();
    flush();
    assert!(!has("Molten Shell enabled"));
    assert!(!has("Focus enabled"));
    assert!(!has("Bone Offering enabled"));
    assert!(!ui.get_dirty_settings());

    ElementHandle::find_by_accessible_label(&ui, "Show all")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    flush();
    assert!(has("Blood Rage enabled"));
    assert!(ui.get_blood_enabled());
    assert_eq!(ui.get_molten_shield().as_str(), "85");
    ElementHandle::find_by_accessible_label(&ui, "Show detected")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    flush();
    assert!(!has("Blood Rage enabled"));
    ui.set_detected_skills(found);
    flush();
    assert!(has("Molten Shell keybind"));
    assert_eq!(ui.get_molten_shield().as_str(), "85");

    ui.set_molten_shield("96".into());
    flush();
    ui.set_detected_skills(empty);
    flush();
    ui.invoke_discard_settings();
    flush();
    assert!(!ui.get_dirty_settings(), "Discard finishes the edit");
    assert_eq!(ui.get_molten_shield().as_str(), "85");
    assert!(!has("Molten Shell enabled"));
    ui.set_detected_skills(DetectedSkills::default());
    flush();
    assert!(
        has("Molten Shell enabled"),
        "Detection failure shows the catalog (known: {}, Show all button: {}, Blood Rage: {}, size: {:?})",
        ui.get_detected_skills().known,
        has("Show all"),
        has("Blood Rage enabled"),
        ui.window().size(),
    );
    assert!(ui.get_molten_enabled());
    assert!(ui.get_molten_expanded());
    assert!(
        has("Molten Shell keybind"),
        "Read failure returns to the catalog"
    );
    assert_eq!(ui.get_molten_shield().as_str(), "85");
    ui.hide().unwrap();
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn folding_skills_preserves_enabled_rules_and_unsaved_keybinds() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::PointerEventButton;

    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-skill-folding-{}", std::process::id()));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(path.clone());
    let mut state = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let mut config = state.saved_config.clone();
    config.poe1.skills.molten_shell.enabled = true;
    config.poe1.skills.blood_rage.enabled = true;
    config.poe1.skills.spirit_offering.enabled = true;
    config.poe1.skills.bone_offering.enabled = true;
    config.poe1.skills.bone_offering.key = "A".into();
    config.poe1.skills.steelskin.enabled = true;
    config.poe1.skills.bladefall_of_trarthus.enabled = true;
    config.poe1.skills.convocation.enabled = true;
    config.poe1.skills.focus.enabled = true;
    config.poe1.skills.immortal_call.enabled = true;
    state
        .store
        .save_profile(state.game, &state.edit.info.id, config)
        .unwrap();
    state.reload_selected().unwrap();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(780, 2000));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.set_page(1);
    ui.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);

    let click = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("Missing skill control: {label}"))
            .mock_single_click(PointerEventButton::Left);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    };
    let has_keybind = |name: &str| {
        ElementHandle::find_by_accessible_label(&ui, &format!("{name} keybind"))
            .next()
            .is_some()
    };
    let names = [
        "Bladefall of Trarthus",
        "Blood Rage",
        "Bone Offering",
        "Convocation",
        "Focus",
        "Immortal Call",
        "Molten Shell",
        "Spirit Offering",
        "Steelskin",
    ];
    let positions: Vec<_> = names
        .iter()
        .map(|name| {
            ElementHandle::find_by_accessible_label(&ui, &format!("{name} options"))
                .next()
                .unwrap()
                .absolute_position()
                .y
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "Skills must be alphabetical"
    );
    for (index, name) in names.iter().enumerate() {
        assert!(has_keybind(name), "Loaded enabled skills start expanded");
        let saved = editor.borrow().snapshot(&ui).unwrap();
        // The header's center is blank space, away from both label and toggle.
        click(&format!("{name} options"));
        assert!(!has_keybind(name));
        assert_eq!(editor.borrow().snapshot(&ui).unwrap(), saved);
        assert!(!ui.get_dirty_settings());

        click(&format!("{name} options"));
        assert!(has_keybind(name));
        match index {
            0 => ui.set_bladefall_key("Ctrl+F".into()),
            1 => ui.set_blood_key("Shift+T".into()),
            2 => {
                ui.set_bone_offering_key("Alt+A".into());
                ui.set_bone_offering_count("2".into());
                ui.set_bone_offering_radius(75.0);
            }
            3 => ui.set_convocation_key("Alt+W".into()),
            4 => {
                ui.set_focus_key("Ctrl+G".into());
                ui.set_focus_life("0".into());
                ui.set_focus_shield("75".into());
            }
            5 => ui.set_immortal_key("Shift+D".into()),
            6 => ui.set_molten_key("Ctrl+Q".into()),
            7 => ui.set_offering_key("Alt+E".into()),
            _ => ui.set_steel_key("Ctrl+R".into()),
        }
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        let draft = editor.borrow().snapshot(&ui).unwrap();
        assert!(ui.get_dirty_settings());
        click(&format!("{name} options"));
        assert!(!has_keybind(name));
        assert_eq!(editor.borrow().snapshot(&ui).unwrap(), draft);
        // Saving while folded must persist the edited key, not a stale value.
        ui.invoke_save_settings();
        assert_eq!(editor.borrow().saved_config, draft);
        assert!(!ui.get_dirty_settings());

        click(&format!("{name} enabled"));
        let disabled = editor.borrow().snapshot(&ui).unwrap();
        let skills = &disabled.poe1.skills;
        assert!(!match index {
            0 => skills.bladefall_of_trarthus.enabled,
            1 => skills.blood_rage.enabled,
            2 => skills.bone_offering.enabled,
            3 => skills.convocation.enabled,
            4 => skills.focus.enabled,
            5 => skills.immortal_call.enabled,
            6 => skills.molten_shell.enabled,
            7 => skills.spirit_offering.enabled,
            _ => skills.steelskin.enabled,
        });
        assert!(!has_keybind(name));
        click(&format!("{name} options"));
        assert_eq!(editor.borrow().snapshot(&ui).unwrap(), disabled);
        click(&format!("{name} enabled"));
        assert!(has_keybind(name), "Enabling must open the skill options");
        assert_eq!(editor.borrow().snapshot(&ui).unwrap(), draft);
        assert!(!ui.get_dirty_settings());
        click(&format!("{name} options"));
    }
    ui.set_page(0);
    ui.set_page(1);
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    for name in names {
        assert!(!has_keybind(name), "Navigation must preserve folding");
    }
    ui.hide().unwrap();
    // Reopen from disk with a fresh editor and component, like an app restart.
    let mut reopened = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let restored = AppWindow::new().unwrap();
    restored.window().set_size(PhysicalSize::new(780, 850));
    reopened.update_ui(&restored);
    let reopened = Rc::new(RefCell::new(reopened));
    bind_profile_editor(&restored, &reopened);
    restored.set_page(1);
    restored.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    for name in names {
        assert!(
            ElementHandle::find_by_accessible_label(&restored, &format!("{name} keybind"))
                .next()
                .is_none(),
            "Restart must preserve folding"
        );
    }
    assert_eq!(reopened.borrow().saved_config, editor.borrow().saved_config);
    assert!(!restored.get_dirty_settings());
    ElementHandle::find_by_accessible_label(&restored, "Molten Shell enabled")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    ElementHandle::find_by_accessible_label(&restored, "Molten Shell enabled")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    assert!(
        ElementHandle::find_by_accessible_label(&restored, "Molten Shell keybind")
            .next()
            .is_some()
    );
}

#[test]
fn skill_recording_and_numeric_controls_filter_keyboard_input() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    let _slint = init_slint_test();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(780, 552));
    bind_field_input(&ui);
    ui.set_page(1);
    ui.set_detected_skills(DetectedSkills {
        known: true,
        blood_rage: true,
        bone_offering: true,
        immortal_call: true,
        molten_shell: true,
        ..Default::default()
    });
    ui.set_molten_enabled(true);
    ui.show().unwrap();

    let click_with = |label, button| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("Missing UI control: {label}"))
            .mock_single_click(button);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
    };
    let click = |label| click_with(label, PointerEventButton::Left);
    let press = |text: SharedString| {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    };
    let release = |text: SharedString| {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    let type_key = |text: SharedString| {
        press(text.clone());
        release(text);
    };

    click("Molten Shell keybind");
    press(Key::Control.into());
    type_key("q".into());
    release(Key::Control.into());
    assert_eq!(ui.get_molten_key().as_str(), "Ctrl+Q");
    click_with("Molten Shell keybind", PointerEventButton::Right);
    assert_eq!(ui.get_molten_key().as_str(), "Ctrl+Q");

    click("Molten Shell keybind");
    click_with("Molten Shell keybind", PointerEventButton::Right);
    assert_eq!(ui.get_molten_key().as_str(), "Right Click");

    click("Molten Shell keybind");
    click("Molten Shell keybind");
    assert_eq!(ui.get_molten_key().as_str(), "Right Click");
    press(Key::Shift.into());
    click_with("Molten Shell keybind", PointerEventButton::Middle);
    release(Key::Shift.into());
    assert_eq!(ui.get_molten_key().as_str(), "Shift+Middle Click");

    // Keep each key field visible in the normal compact window.
    ui.set_molten_enabled(false);
    ui.set_immortal_enabled(true);
    click("Immortal Call keybind");
    press(Key::Shift.into());
    type_key("d".into());
    release(Key::Shift.into());
    assert_eq!(ui.get_immortal_key().as_str(), "Shift+D");

    ui.set_immortal_enabled(false);
    ui.set_blood_enabled(true);
    click("Blood Rage keybind");
    press(Key::Shift.into());
    type_key("b".into());
    release(Key::Shift.into());
    assert_eq!(ui.get_blood_key().as_str(), "Shift+B");
    click("Blood Rage keybind");
    type_key(Key::F13.into());
    type_key(Key::Escape.into());
    assert_eq!(ui.get_blood_key().as_str(), "Shift+B");

    ui.set_blood_enabled(false);
    ui.set_bone_offering_enabled(true);
    click("Bone Offering keybind");
    press(Key::Control.into());
    type_key("e".into());
    release(Key::Control.into());
    assert_eq!(ui.get_bone_offering_key().as_str(), "Ctrl+E");

    ui.set_page(0);
    ui.set_utility_enabled(true);
    ui.set_quicksilver_ms("".into());
    click("Minimum Run Time value");
    assert!(ui.global::<FieldInputState>().get_numeric_focused());
    type_key("1".into());
    type_key("y".into());
    type_key("t".into());
    assert_eq!(ui.get_quicksilver_ms().as_str(), "1");
    type_key("0".into());
    type_key("0".into());
    assert_eq!(ui.get_quicksilver_ms().as_str(), "100");
}

#[test]
fn dropdown_clicks_switch_saved_profiles_and_keep_per_flask_drafts() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::Model;

    let _slint = init_slint_test();
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = env::temp_dir().join(format!(
        "auto-flask-ui-click-test-{}-{unique}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(path.clone());
    let mut editor = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    editor.game = Game::Poe1;
    editor.store.select_game(Game::Poe1).unwrap();
    let first = editor.store.active_profile_id().to_string();
    let alternate = editor
        .store
        .create_profile(Game::Poe1, "Second profile", None)
        .unwrap();
    let mut original = Config::default();
    original.health.threshold_percent = 41.0;
    original.poe1.skills.molten_shell.enabled = true;
    original.poe1.skills.molten_shell.key = " Q ".into();
    original.poe1.nearby.insert(
        FlaskType::Granite,
        NearbyRule {
            enabled: true,
            radius: 75,
            minimum_count: 3,
            minimum_rarity: MinimumRarity::Rare,
        },
    );
    editor
        .store
        .save_profile(Game::Poe1, &first, original)
        .unwrap();
    let mut second = Config::default();
    second.health.threshold_percent = 76.0;
    editor
        .store
        .save_profile(Game::Poe1, &alternate.id, second)
        .unwrap();
    editor.reload_selected().unwrap();

    let editor = Rc::new(RefCell::new(editor));
    let ui = AppWindow::new().unwrap();
    editor.borrow_mut().update_ui(&ui);
    bind_profile_editor(&ui, &editor);
    let _editor_refresh = start_editor_refresh(&ui, &editor);
    ui.show().unwrap();

    let click = |label: &str| {
        let handle = ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("Missing UI control: {label}"));
        handle.mock_single_click(PointerEventButton::Left);
    };
    let select = |selector, option| {
        click(selector);
        click(option);
    };

    assert!(
        !editor.borrow().is_dirty(&ui),
        "Loaded TOML must start clean"
    );
    ui.set_page(3);
    click("Automation keybind");
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::F8.into(),
    });
    assert_eq!(ui.get_automation_key().as_str(), "F8");
    assert!(!editor.borrow().is_dirty(&ui));
    ui.set_page(0);

    select("Utility flask selector", "Granite");
    let granite_index = ui.get_utility_index() as usize;
    assert!(!ui.get_utility_enabled());
    click("Enable selected utility flask");
    select("Utility flask selector", "Diamond");
    assert!(!ui.get_utility_enabled(), "Diamond must keep its own state");
    assert!(!ui.get_utility_nearby());
    assert_eq!(ui.get_utility_radius(), 60.0);
    assert_eq!(
        ui.get_utility_enabled_entries().row_data(granite_index),
        Some(true)
    );
    select("Utility flask selector", "Granite");
    assert!(ui.get_utility_enabled(), "Granite must retain its draft");
    assert!(ui.get_utility_nearby());
    assert_eq!(ui.get_utility_radius(), 75.0);
    assert_eq!(ui.get_utility_count().as_str(), "3");
    assert_eq!(ui.get_utility_rarity(), 2);
    let radius = ElementHandle::find_by_accessible_label(&ui, "Radius slider")
        .next()
        .unwrap();
    radius.invoke_accessible_increment_action();
    assert_eq!(ui.get_utility_radius(), 76.0);
    let origin = radius.absolute_position();
    let size = radius.size();
    let at_radius = |value: f32| {
        slint::LogicalPosition::new(
            origin.x + 9.0 + (size.width - 18.0) * (value - 1.0) / 149.0,
            origin.y + size.height / 2.0,
        )
    };
    let window = ui.window();
    let button = PointerEventButton::Left;
    let rail = ElementHandle::find_by_element_id(&ui, "RadiusSlider::rail")
        .next()
        .unwrap();
    let rail_height = || {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(150));
        rail.size().height
    };
    let tooltip_visible = || {
        ElementHandle::find_by_element_id(&ui, "RadiusSlider::value-tooltip")
            .next()
            .is_some()
    };
    assert_eq!(rail_height(), 4.0);
    assert!(!tooltip_visible());
    let position = at_radius(58.0);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    assert_eq!(rail_height(), 6.0);
    assert!(tooltip_visible());
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    assert_eq!(ui.get_utility_radius(), 60.0);
    let position = at_radius(102.0);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    assert_eq!(ui.get_utility_radius(), 100.0);
    assert_eq!(rail_height(), 6.0);
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    assert_eq!(rail_height(), 6.0);
    let position = slint::LogicalPosition::new(origin.x - 20.0, position.y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    assert_eq!(rail_height(), 4.0);
    assert!(!tooltip_visible());
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::RightArrow.into(),
    });
    assert_eq!(ui.get_utility_radius(), 101.0);
    assert!(tooltip_visible());

    select("Profile selector", "Second profile");
    assert_eq!(
        editor.borrow().edit.info.id,
        first,
        "Dirty draft blocks switching"
    );
    assert!(ui.get_error_line().contains("Unsaved settings"));
    click("Discard");
    assert!(!ui.get_utility_enabled());

    select("Profile selector", "Second profile");
    assert_eq!(editor.borrow().edit.info.id, alternate.id);
    assert_eq!(ui.get_profile_display().as_str(), "Second profile");
    assert_eq!(ui.get_life_threshold().as_str(), "76");
    assert!(ui.get_status_line().contains("Press F8"));
    let (store, _) = ProfileStore::open(path.clone(), &path.join("missing.toml")).unwrap();
    assert_eq!(store.settings().active_poe1, alternate.id);
    assert_eq!(store.settings().automation_key.label(), "F8");

    ui.set_page(2);
    let original_name = editor
        .borrow()
        .profiles
        .iter()
        .find(|profile| profile.id == first)
        .unwrap()
        .name
        .clone();
    click(&format!("Load {original_name}"));
    assert_eq!(editor.borrow().edit.info.id, first);
    assert_eq!(ui.get_life_threshold().as_str(), "41");

    ui.set_page(0);
    select("Utility flask selector", "Granite");
    click("Enable selected utility flask");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(250));
    click("Save");
    assert!(
        editor
            .borrow()
            .store
            .profile_for_edit(Game::Poe1, &first)
            .unwrap()
            .config
            .poe1
            .utility
            .granite
    );
    assert!(!editor.borrow().is_dirty(&ui));

    ui.set_life_threshold("53".into());
    ui.set_page(2);
    select("Actions for Second profile", "Reset");
    assert!(ui.get_profile_reset_open());
    click("Cancel");
    assert!(!ui.get_profile_reset_open());
    assert_eq!(
        editor
            .borrow()
            .store
            .profile_for_edit(Game::Poe1, &alternate.id)
            .unwrap()
            .config
            .health
            .threshold_percent,
        76.0
    );

    select("Actions for Second profile", "Reset");
    click("Reset");
    assert!(!ui.get_profile_reset_open());
    assert_eq!(ui.get_profile_id().as_str(), first);
    assert_eq!(ui.get_life_threshold().as_str(), "53");
    assert!(editor.borrow().is_dirty(&ui));

    select(&format!("Actions for {original_name}"), "Reset");
    click("Reset");
    assert!(!ui.get_profile_reset_open());
    assert_eq!(ui.get_profile_id().as_str(), first);
    assert_eq!(ui.get_profile_display().as_str(), original_name);
    assert_eq!(ui.get_life_threshold().as_str(), "60");
    assert!(!editor.borrow().is_dirty(&ui));
    let (store, _) = ProfileStore::open(path.clone(), &path.join("missing.toml")).unwrap();
    assert_eq!(store.settings().active_poe1, first);
    assert_eq!(store.settings().automation_key.label(), "F8");
    for id in [&first, &alternate.id] {
        assert_eq!(
            store.profile_for_edit(Game::Poe1, id).unwrap().config,
            Config::default()
        );
    }
    let mut backend = BackendStatus {
        connection: Connection::Connected,
        game: Some(Game::Poe1),
        enabled: true,
        reason: "PAUSED (PoE1 not focused)".into(),
        applied: Some(poe2_auto_flask::runtime::AppliedSettings {
            profile_id: Some(first.clone()),
            config: Config::default(),
            automation_key: "F8".into(),
        }),
        ..BackendStatus::default()
    };
    editor.borrow_mut().backend_status = Some(backend.clone());
    editor.borrow_mut().update_backend_state(&ui);
    assert!(ui.get_backend_connected());
    assert!(ui.get_backend_enabled());
    assert!(ui.get_backend_error().is_empty());
    assert_eq!(
        ui.get_backend_automation_detail(),
        slint::SharedString::from("Automation enabled\nPaused · PoE1 not focused")
    );
    assert_eq!(
        ui.get_backend_detail(),
        slint::SharedString::from("Connected to Path of Exile")
    );
    assert_eq!(ui.get_app_version().as_str(), poe2_auto_flask::VERSION);
    let dot_hint = ElementHandle::find_by_element_id(&ui, "AppWindow::automation-hint")
        .next()
        .unwrap();
    let dot_origin = dot_hint.absolute_position();
    let dot_size = dot_hint.size();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(
            dot_origin.x + dot_size.width / 2.0,
            dot_origin.y + dot_size.height / 2.0,
        ),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
    assert!(!ui.global::<StatusTooltipState>().get_visible());
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
    assert!(ui.global::<StatusTooltipState>().get_visible());
    let tooltip = ElementHandle::find_by_element_id(&ui, "AppWindow::status-tooltip")
        .next()
        .unwrap();
    assert!(tooltip.absolute_position().y + tooltip.size().height <= dot_origin.y - 9.0);
    let game_hint = ElementHandle::find_by_element_id(&ui, "AppWindow::connection-hint")
        .next()
        .unwrap();
    let game_origin = game_hint.absolute_position();
    let game_size = game_hint.size();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(
            game_origin.x + game_size.width / 2.0,
            game_origin.y + game_size.height / 2.0,
        ),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(200));
    assert_eq!(
        ui.global::<StatusTooltipState>().get_text(),
        slint::SharedString::from("Connected to Path of Exile")
    );
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(0.0, 0.0),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
    assert!(!ui.global::<StatusTooltipState>().get_visible());
    backend.enabled = false;
    backend.reason = "DISABLED".into();
    editor.borrow_mut().backend_status = Some(backend.clone());
    editor.borrow_mut().update_backend_state(&ui);
    assert!(ui.get_backend_connected());
    assert!(!ui.get_backend_enabled());
    assert!(ui.get_backend_error().is_empty());
    assert_eq!(
        ui.get_backend_automation_detail(),
        slint::SharedString::from(
            "Automation disabled\nPress F8 while the game is focused to enable."
        )
    );
    backend.config_error = Some("Invalid configuration".into());
    editor.borrow_mut().backend_status = Some(backend.clone());
    editor.borrow_mut().update_backend_state(&ui);
    assert_eq!(
        ui.get_backend_error().as_str(),
        "Settings could not be loaded"
    );
    assert!(ui.get_backend_failed());
    backend.config_error = None;
    backend.game = Some(Game::Poe2);
    ui.set_life_threshold("53".into());
    editor.borrow_mut().backend_status = Some(backend);
    editor.borrow_mut().update_backend_state(&ui);
    assert_eq!(editor.borrow().game, Game::Poe1);
    assert_eq!(ui.get_life_threshold().as_str(), "53");
    assert_eq!(
        ui.get_backend_error().as_str(),
        "Finish edits to switch game"
    );
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(250));
    click("Discard");
    editor.borrow_mut().update_backend_state(&ui);
    assert_eq!(editor.borrow().game, Game::Poe2);
}

#[test]
fn dropdowns_scroll_and_keep_their_anchors_at_minimum_window_size() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    let _slint = init_slint_test();
    let ui = AppWindow::new().unwrap();
    let window = ui.window();
    window.set_size(PhysicalSize::new(710, 470));
    ui.set_utility_names(ModelRc::from(
        UTILITY_TYPES.map(|kind| SharedString::from(kind.name())),
    ));
    ui.set_profile_names(ModelRc::new(slint::VecModel::from(
        (1..=18)
            .map(|index| format!("Profile {index}").into())
            .collect::<Vec<SharedString>>(),
    )));
    let weak = ui.as_weak();
    ui.on_change_utility(move |index| weak.unwrap().set_utility_index(index));
    ui.show().unwrap();

    let find = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("Missing UI control: {label}"))
    };
    let click = |label| find(label).mock_single_click(PointerEventButton::Left);
    let key = |key: Key| {
        window.dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        window.dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    };
    let scroll_to_end = |label| {
        find(label).scroll(0.0, -2000.0);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
    };

    click("Utility flask selector");
    key(Key::End);
    assert_eq!(ui.get_utility_index(), 0);
    key(Key::Escape);
    assert!(ElementHandle::find_by_accessible_label(&ui, "Iron")
        .next()
        .is_none());
    key(Key::Return);
    key(Key::End);
    key(Key::Return);
    assert_eq!(ui.get_utility_index(), UTILITY_TYPES.len() as i32 - 1);
    click("Utility flask selector");
    key(Key::Home);
    key(Key::Return);
    assert_eq!(ui.get_utility_index(), 0);
    click("Utility flask selector");
    scroll_to_end("Quicksilver");
    click("Iron");
    assert_eq!(ui.get_utility_index(), UTILITY_TYPES.len() as i32 - 1);

    ui.set_page(2);
    let new_profile_y = find("New Profile").absolute_position().y;
    scroll_to_end("Load Profile 1");
    assert_eq!(find("New Profile").absolute_position().y, new_profile_y);
    assert!((58.0..132.0).contains(&new_profile_y));
    let action = find("Actions for Profile 18");
    let anchor = action.absolute_position();
    assert!((0.0..470.0).contains(&anchor.y));
    action.mock_single_click(PointerEventButton::Left);
    let rename = find("Rename");
    let opening_opacity = rename.computed_opacity();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(160));
    assert!(opening_opacity < rename.computed_opacity());
    assert_eq!(rename.computed_opacity(), 1.0);
    let menu_height = 160.0;
    let below = anchor.y + action.size().height + 4.0;
    let menu_top = if below + menu_height <= 462.0 {
        below
    } else {
        (anchor.y - menu_height - 4.0).max(8.0)
    };
    let position =
        slint::LogicalPosition::new(anchor.x + action.size().width - 80.0, menu_top + 22.0);
    let button = PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    assert!(ui.get_profile_rename_open());
    assert_eq!(ui.get_rename_to().as_str(), "Profile 18");
}

#[test]
fn headless_ui_rebinds_flask_switch_on_selection() {
    let _slint = init_slint_test();
    use std::time::UNIX_EPOCH;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = env::temp_dir().join(format!(
        "auto-flask-ui-rebind-test-{}-{unique}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fs::create_dir_all(&path).unwrap();
    let _cleanup = Cleanup(path.clone());
    let mut editor = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    editor.game = Game::Poe1;
    editor.store.select_game(Game::Poe1).unwrap();
    editor.reload_selected().unwrap();
    editor.edit.config.poe1.utility.diamond = true;
    editor.edit.config.poe1.utility.bismuth = false;
    let ui = AppWindow::new().unwrap();
    editor.update_ui(&ui);

    let diamond = UTILITY_TYPES
        .iter()
        .position(|x| *x == FlaskType::Diamond)
        .unwrap();
    let bismuth = UTILITY_TYPES
        .iter()
        .position(|x| *x == FlaskType::Bismuth)
        .unwrap();

    editor.change_utility(&ui, diamond).unwrap();
    assert_eq!(ui.get_utility_index(), diamond as i32);
    assert!(ui.get_utility_enabled(), "Diamond should render enabled");
    editor.change_utility(&ui, bismuth).unwrap();
    assert_eq!(ui.get_utility_index(), bismuth as i32);
    assert!(
        !ui.get_utility_enabled(),
        "Bismuth must not inherit Diamond"
    );

    // Toggle Bismuth without saving; moving away must retain the draft,
    // while Diamond still displays its independently stored value.
    ui.set_utility_enabled(true);
    editor.change_utility(&ui, diamond).unwrap();
    assert!(ui.get_utility_enabled());
    editor.change_utility(&ui, bismuth).unwrap();
    assert!(ui.get_utility_enabled(), "Bismuth keeps its own new value");
    assert!(editor.edit.config.poe1.utility.diamond);
    assert!(editor.edit.config.poe1.utility.bismuth);

    ui.set_utility_enabled(false);
    editor.change_utility(&ui, diamond).unwrap();
    assert!(ui.get_utility_enabled(), "Diamond remains enabled");
    editor.change_utility(&ui, bismuth).unwrap();
    assert!(!ui.get_utility_enabled(), "Bismuth alone was turned off");

    // Save two distinct TOML profiles, then exercise the same change_profile
    // path as a row click or sidebar selection. All displayed fields, not
    // only ProfileStore.current(), must be rebound to the selected file.
    let original_id = editor.edit.info.id.clone();
    let mut original_config = Config::default();
    original_config.health.threshold_percent = 41.0;
    original_config.poe1.utility.diamond = true;
    editor
        .store
        .save_profile(Game::Poe1, &original_id, original_config)
        .unwrap();
    let alternate = editor
        .store
        .create_profile(Game::Poe1, "Alternate", None)
        .unwrap();
    let mut alternate_config = Config::default();
    alternate_config.health.threshold_percent = 76.0;
    alternate_config.poe1.utility.bismuth = true;
    editor
        .store
        .save_profile(Game::Poe1, &alternate.id, alternate_config)
        .unwrap();
    editor.reload_selected().unwrap();
    editor.update_ui(&ui);
    assert!(
        editor.ensure_clean(&ui).is_ok(),
        "Clean profile must be switchable"
    );

    let alternate_index = editor
        .profiles
        .iter()
        .position(|p| p.id == alternate.id)
        .unwrap();
    assert!(editor.change_profile(&ui, alternate_index).unwrap());
    assert_eq!(ui.get_profile_index(), alternate_index as i32);
    assert_eq!(ui.get_life_threshold().as_str(), "76");
    editor.change_utility(&ui, bismuth).unwrap();
    assert!(ui.get_utility_enabled(), "Alternate Bismuth enabled");
    editor.change_utility(&ui, diamond).unwrap();
    assert!(!ui.get_utility_enabled(), "Alternate Diamond disabled");
    assert!(
        editor.ensure_clean(&ui).is_ok(),
        "Viewing other flasks is not a change"
    );

    let original_index = editor
        .profiles
        .iter()
        .position(|p| p.id == original_id)
        .unwrap();
    assert!(editor.change_profile(&ui, original_index).unwrap());
    assert_eq!(ui.get_profile_index(), original_index as i32);
    assert_eq!(ui.get_life_threshold().as_str(), "41");
    editor.change_utility(&ui, diamond).unwrap();
    assert!(ui.get_utility_enabled(), "Original Diamond restored");
}

#[test]
fn hydrated_toml_profile_and_discard_remain_clean() {
    use std::time::UNIX_EPOCH;

    let _slint = init_slint_test();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = env::temp_dir().join(format!(
        "auto-flask-ui-clean-profile-{}-{unique}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fs::create_dir_all(&root).unwrap();
    let _cleanup = Cleanup(root.clone());

    let mut editor = Editor::open(root.clone(), &root.join("missing.toml")).unwrap();
    editor.game = Game::Poe1;
    editor.store.select_game(Game::Poe1).unwrap();
    let id = editor.store.active_profile_id().to_string();

    let mut config = Config::default();
    config.health.threshold_percent = 65.0;
    config.poe1.utility.quicksilver = true;
    config.poe1.utility.granite = true;
    config.poe1.quicksilver_min_run_ms = 0;
    config.poe1.unique.writhing_jar = true;
    config.poe1.unique_conditions.insert(
        UniqueFlask::WrithingJar,
        UniqueConditions {
            nearby: Some(NearbyRule {
                enabled: true,
                radius: 60,
                minimum_count: 1,
                minimum_rarity: MinimumRarity::Rare,
            }),
        },
    );
    config.poe1.nearby.insert(
        FlaskType::Granite,
        NearbyRule {
            enabled: false,
            radius: 75,
            minimum_count: 3,
            minimum_rarity: MinimumRarity::Magic,
        },
    );
    config.poe1.skills.blood_rage.enabled = true;
    config.poe1.skills.blood_rage.require_nearby_monsters = true;
    editor
        .store
        .save_profile(Game::Poe1, &id, config.clone())
        .unwrap();
    editor.reload_selected().unwrap();

    let ui = AppWindow::new().unwrap();
    editor.update_ui(&ui);
    assert_eq!(editor.snapshot(&ui).unwrap(), config);
    assert!(
        !editor.is_dirty(&ui),
        "Loading TOML must not mark it unsaved"
    );

    let granite = UTILITY_TYPES
        .iter()
        .position(|kind| *kind == FlaskType::Granite)
        .unwrap();
    editor.change_utility(&ui, granite).unwrap();
    assert!(
        !editor.is_dirty(&ui),
        "Viewing Granite must not change its rule"
    );

    ui.set_utility_enabled(false);
    assert!(editor.is_dirty(&ui));
    // Simulate Discard's exact code path while a different utility is
    // selected, including a previously disabled nearby gate.
    editor.edit = editor.store.profile_for_edit(Game::Poe1, &id).unwrap();
    editor.saved_config = editor.edit.config.clone();
    editor.update_values(&ui);
    assert!(
        !editor.is_dirty(&ui),
        "Discard must clear all draft changes"
    );
}

#[test]
fn window_geometry_migrates_to_settings_and_preserves_profile_edits() {
    let root = env::temp_dir().join(format!(
        "auto-flask-ui-window-geometry-{}",
        std::process::id()
    ));
    let mut editor = Editor::open(root.clone(), &root.join("missing.toml")).unwrap();
    let geometry = WindowGeometry {
        x: Some(-387),
        y: Some(214),
        width: 1170,
        height: 828,
    };
    let legacy = root.join("window-state.toml");
    fs::write(&legacy, toml::to_string(&geometry).unwrap()).unwrap();
    editor.last_window_geometry = load_window_geometry(&mut editor.store).unwrap();
    assert_eq!(editor.last_window_geometry, Some(geometry));
    assert!(!legacy.exists());

    // A movement save must not hide an unrelated manual profile edit from
    // the metadata watcher, even while an in-memory draft is being edited.
    let id = editor.edit.info.id.clone();
    let mut changed = editor.saved_config.clone();
    changed.health.threshold_percent = 48.0;
    let (mut external, _) = ProfileStore::open(root.clone(), &legacy).unwrap();
    external.save_profile(editor.game, &id, changed).unwrap();
    let size_only = WindowGeometry {
        x: None,
        y: None,
        ..geometry
    };
    editor.persist_window_geometry(size_only).unwrap();
    assert_ne!(editor.current_disk_state(), editor.observed_disk);
    let again = Editor::open(root.clone(), &legacy).unwrap();
    assert_eq!(again.last_window_geometry, Some(size_only));
    assert_eq!(again.saved_config.health.threshold_percent, 48.0);
    assert!(!legacy.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn window_migration_keeps_legacy_file_when_settings_changed_externally() {
    let root = env::temp_dir().join(format!(
        "auto-flask-window-migration-{}",
        std::process::id()
    ));
    let legacy = root.join("window-state.toml");
    let (mut stale, _) = ProfileStore::open(root.clone(), &root.join("missing.toml")).unwrap();
    fs::write(&legacy, "x = 100\ny = 200\nwidth = 780\nheight = 552\n").unwrap();
    let (mut external, _) = ProfileStore::open(root.clone(), &legacy).unwrap();
    let mut settings = external.settings().ui.clone();
    settings.hide_to_tray_on_close = false;
    external.save_ui_settings(settings).unwrap();
    assert!(load_window_geometry(&mut stale).is_err());
    assert!(legacy.is_file());
    assert!(load_window_geometry(&mut external).unwrap().is_some());
    assert!(!legacy.exists());
    assert!(!external.settings().ui.hide_to_tray_on_close);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ui_scale_saves_without_applying_profile_drafts() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use slint::platform::{PointerEventButton, WindowEvent};

    let _slint = init_slint_test();
    let root = env::temp_dir().join(format!("auto-flask-ui-scale-{}", std::process::id()));
    let legacy = root.join("missing.toml");
    let mut state = Editor::open(root.clone(), &legacy).unwrap();
    let ui = AppWindow::new().unwrap();
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.set_page(3);
    ui.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);

    let click = |name: &str| {
        ElementHandle::find_by_accessible_label(&ui, name)
            .find(|item| item.accessible_role() == Some(AccessibleRole::Button))
            .unwrap_or_else(|| panic!("Missing {name}"))
            .mock_single_click(PointerEventButton::Left);
    };
    let info = ElementHandle::find_by_accessible_label(&ui, "About UI Scale")
        .next()
        .unwrap();
    let pos = info.absolute_position();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(pos.x + 8., pos.y + 10.),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(230));
    let tooltip = ui.global::<StatusTooltipState>();
    assert!(tooltip.get_visible());
    assert!(tooltip.get_text().contains("Restart"));
    assert_eq!(ui.get_ui_scale_index(), 0);
    ui.set_hideout(true);
    ui.invoke_profile_draft_changed();
    click("UI Scale");
    assert!(!tooltip.get_visible());
    click("150%");
    assert_eq!(ui.get_ui_scale_index(), 3);
    assert!(ui.get_dirty_settings());
    assert!(ui.get_hideout());
    let reopened = Editor::open(root.clone(), &legacy).unwrap();
    assert_eq!(reopened.store.settings().ui.scale_percent, Some(150));
    assert!(!reopened.saved_config.general.enable_in_hideout);

    click("UI Scale");
    click("System");
    assert_eq!(ui.get_ui_scale_index(), 0);
    assert_eq!(
        Editor::open(root.clone(), &legacy)
            .unwrap()
            .store
            .settings()
            .ui
            .scale_percent,
        None
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn window_geometry_fits_the_current_monitor() {
    let geometry = WindowGeometry {
        x: Some(-1400),
        y: Some(800),
        width: 1170,
        height: 900,
    };
    let fitted = fit_window_geometry(
        geometry,
        PhysicalPosition::new(-1920, 0),
        PhysicalSize::new(1920, 1080),
    );
    assert_eq!(
        window_position(fitted),
        Some(PhysicalPosition::new(-1400, 180))
    );
    let fitted = fit_window_geometry(
        geometry,
        PhysicalPosition::new(0, 0),
        PhysicalSize::new(1024, 768),
    );
    assert_eq!(window_position(fitted), Some(PhysicalPosition::new(0, 0)));
    assert_eq!((fitted.width, fitted.height), (1024, 768));
    let first_open = WindowGeometry {
        x: None,
        y: None,
        ..geometry
    };
    let centered = fit_window_geometry(
        first_open,
        PhysicalPosition::new(-1920, 0),
        PhysicalSize::new(1920, 1080),
    );
    assert_eq!(
        window_position(centered),
        Some(PhysicalPosition::new(-1545, 90))
    );
}

#[test]
fn switching_utility_flasks_preserves_independent_enabled_flags() {
    let mut config = poe1::config::Poe1UtilityConfig::default();
    set_utility(&mut config, FlaskType::Diamond, true);
    assert!(config.enabled(FlaskType::Diamond));
    assert!(!config.enabled(FlaskType::Bismuth));
    set_utility(&mut config, FlaskType::Bismuth, true);
    assert!(config.enabled(FlaskType::Diamond));
    assert!(config.enabled(FlaskType::Bismuth));
    set_utility(&mut config, FlaskType::Diamond, false);
    assert!(!config.enabled(FlaskType::Diamond));
    assert!(config.enabled(FlaskType::Bismuth));
}

#[test]
fn editor_reloads_distinct_saved_profiles_and_utility_rules() {
    // Exercise the same ProfileStore / Editor reload sequence used by the
    // actual UI, rather than only toggling isolated boolean flags.
    use std::time::UNIX_EPOCH;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = env::temp_dir().join(format!(
        "auto-flask-ui-profile-test-{}-{unique}",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fs::create_dir_all(&path).unwrap();
    let _cleanup = Cleanup(path.clone());
    let missing = path.join("missing-legacy.toml");
    let (mut store, _) = ProfileStore::open(path.clone(), &missing).unwrap();
    store.select_game(Game::Poe1).unwrap();
    let first = store.active_profile_id().to_string();
    let second = store.create_profile(Game::Poe1, "Second", None).unwrap();
    let mut first_config = Config::default();
    first_config.health.threshold_percent = 41.0;
    first_config.poe1.utility.diamond = true;
    store
        .save_profile(Game::Poe1, &first, first_config.clone())
        .unwrap();
    let mut second_config = Config::default();
    second_config.health.threshold_percent = 76.0;
    second_config.poe1.utility.bismuth = true;
    store
        .save_profile(Game::Poe1, &second.id, second_config.clone())
        .unwrap();
    store.activate_profile(Game::Poe1, &first).unwrap();
    drop(store);

    let mut editor = Editor::open(path, &missing).unwrap();
    assert_eq!(editor.game, Game::Poe1);
    assert_eq!(editor.edit.info.id, first);
    assert_eq!(editor.edit.config, first_config);
    assert!(editor.edit.config.poe1.utility.diamond);
    assert!(!editor.edit.config.poe1.utility.bismuth);

    let second_index = editor
        .profiles
        .iter()
        .position(|p| p.id == second.id)
        .unwrap();
    assert!(editor.switch_profile(second_index).unwrap());
    assert_eq!(editor.edit.info.id, second.id);
    assert_eq!(editor.saved_config, second_config);
    assert!(!editor.edit.config.poe1.utility.diamond);
    assert!(editor.edit.config.poe1.utility.bismuth);

    let first_index = editor.profiles.iter().position(|p| p.id == first).unwrap();
    assert!(editor.switch_profile(first_index).unwrap());
    assert_eq!(editor.edit.config, first_config);
}

#[test]
fn all_utility_types_have_setter_and_getter() {
    let mut c = poe1::config::Poe1UtilityConfig::default();
    for kind in UTILITY_TYPES {
        set_utility(&mut c, kind, true);
        assert!(c.enabled(kind), "{kind:?}");
        set_utility(&mut c, kind, false);
        assert!(!c.enabled(kind), "{kind:?}");
    }
}

#[test]
fn sidebar_reports_generic_read_failures_and_keeps_display_failures_separate() {
    use poe2_auto_flask::runtime::{BackendStatus, Connection, FailureTracker, READ_FAILURE_DELAY};
    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("auto-flask-read-warnings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let mut editor = Editor::open(path.clone(), &path.join("missing.toml")).unwrap();
    let ui = AppWindow::new().unwrap();
    editor.update_ui(&ui);
    ui.show().unwrap();
    let mut status = BackendStatus {
        connection: Connection::Connected,
        game: Some(Game::Poe1),
        enabled: true,
        focused: true,
        reason: "WAITING FOR GAME STATE".into(),
        ..Default::default()
    };
    let now = std::time::Instant::now();
    for detail in [
        "Buff definitions unavailable",
        "Skill state unavailable",
        "Enemy tree changed",
    ] {
        let mut tracker = FailureTracker::default();
        status.read_failure = Some(tracker.record("Game data", detail, now));
        editor.backend_status = Some(status.clone());
        editor.update_backend_state(&ui);
        assert!(
            !ui.get_backend_warning(),
            "no flashing warning for a short transition"
        );
        assert_eq!(
            ui.get_backend_automation_detail(),
            status_tooltip(&format!(
                "Automation enabled · paused\nWAITING FOR GAME STATE\nGame data\n{detail}"
            ))
        );
        status.read_failure = Some(tracker.record("Game data", detail, now + READ_FAILURE_DELAY));
        editor.backend_status = Some(status.clone());
        editor.update_backend_state(&ui);
        assert!(ui.get_backend_warning());
        assert_eq!(ui.get_backend_warning_title(), "Automation paused");
        assert_eq!(ui.get_backend_warning_reason(), detail);
        assert!(
            ui.get_backend_enabled(),
            "pause does not change the armed toggle"
        );
    }
    status.read_failure = None;
    status.reason = "ENABLED".into();
    editor.backend_status = Some(status.clone());
    editor.update_backend_state(&ui);
    let normal_automation_tooltip = ui.get_backend_automation_detail();
    let mut tracker = FailureTracker::default();
    tracker.record("Live display", "Life read failed", now);
    editor.presentation_failure =
        Some(tracker.record("Live display", "Life read failed", now + READ_FAILURE_DELAY));
    editor.update_backend_state(&ui);
    assert_eq!(ui.get_backend_warning_title(), "Live display unavailable");
    assert_eq!(
        ui.get_backend_automation_detail(),
        normal_automation_tooltip,
        "display failures cannot claim automation paused"
    );
    assert!(ui.get_backend_enabled());
    ui.global::<StatusTooltipState>()
        .set_text(ui.get_backend_warning_detail());
    ui.global::<StatusTooltipState>().set_visible(true);
    editor.presentation_failure = None;
    editor.update_backend_state(&ui);
    assert!(
        !ui.global::<StatusTooltipState>().get_visible(),
        "recovery dismisses the removed warning's tooltip"
    );
    assert!(!ui.get_backend_warning());
    assert!(ui.get_backend_warning_reason().is_empty());
    assert_eq!(
        ui.get_backend_detail(),
        status_tooltip("Connected to Path of Exile")
    );
    ui.hide().unwrap();
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn list_handles_animate_cancel_and_commit_without_switching_profiles() {
    use i_slint_backend_testing::{mock_elapsed_time, ElementHandle};
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, Model};

    let _slint = init_slint_test();
    let path = env::temp_dir().join(format!("flask-list-drag-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    let legacy = path.join("missing.toml");
    let mut state = Editor::open(path.clone(), &legacy).unwrap();
    for name in ["Mapping", "Bossing", "Campaign"] {
        state.store.create_profile(Game::Poe1, name, None).unwrap();
    }
    state.reload_selected().unwrap();
    let active = state.edit.info.id.clone();
    let ui = AppWindow::new().unwrap();
    let window = ui.window();
    window.set_size(PhysicalSize::new(710, 470));
    state.update_ui(&ui);
    let editor = Rc::new(RefCell::new(state));
    bind_profile_editor(&ui, &editor);
    ui.set_page(2);
    ui.show().unwrap();
    let find = |name: &str| {
        ElementHandle::find_by_accessible_label(&ui, name)
            .next()
            .unwrap_or_else(|| panic!("Missing {name}"))
    };
    let point = |name| {
        let item = find(name);
        let p = item.absolute_position();
        LogicalPosition::new(p.x + item.size().width / 2., p.y + item.size().height / 2.)
    };
    let button = PointerEventButton::Left;
    let start = |position| {
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
    };
    let key = |key: Key| {
        window.dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        window.dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        mock_elapsed_time(Duration::from_millis(30));
    };
    let names = || {
        ui.get_profile_names()
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    };
    let original = names();
    let first = point("Reorder Default PoE1");
    let second = point("Reorder Mapping");
    let last = point("Reorder Campaign");
    start(first);
    let preview = || find("Dragging Default PoE1").absolute_position();
    let origin = preview();
    let sideways = LogicalPosition::new(first.x + 64., first.y);
    window.dispatch_event(WindowEvent::PointerMoved { position: sideways });
    assert_eq!(preview(), LogicalPosition::new(origin.x + 64., origin.y));
    assert_eq!(point("Reorder Mapping"), second);
    window.dispatch_event(WindowEvent::PointerReleased {
        position: sideways,
        button,
    });
    assert_eq!(names(), original);

    start(first);
    let diagonal = LogicalPosition::new(first.x - 100., first.y - 42.);
    window.dispatch_event(WindowEvent::PointerMoved { position: diagonal });
    assert_eq!(
        preview(),
        LogicalPosition::new(origin.x - 100., origin.y - 42.)
    );
    window.dispatch_event(WindowEvent::PointerMoved { position: last });
    mock_elapsed_time(Duration::from_millis(60));
    let moving = point("Reorder Mapping");
    assert!(moving.y > first.y && moving.y < second.y, "{moving:?}");
    key(Key::Escape);
    window.dispatch_event(WindowEvent::PointerReleased {
        position: last,
        button,
    });
    assert_eq!(names(), original);
    ui.set_life_threshold("47".into());
    mock_elapsed_time(Duration::from_millis(180));
    start(first);
    window.dispatch_event(WindowEvent::PointerMoved { position: last });
    mock_elapsed_time(Duration::from_millis(180));
    assert_eq!(names(), original);
    window.dispatch_event(WindowEvent::PointerReleased {
        position: last,
        button,
    });
    mock_elapsed_time(Duration::from_millis(30));
    assert_eq!(names(), ["Mapping", "Bossing", "Campaign", "Default PoE1"]);
    assert_eq!(ui.get_profile_index(), 3);
    assert_eq!(ui.get_profile_id(), active.as_str());
    key(Key::UpArrow);
    key(Key::UpArrow);
    assert_eq!(names(), ["Mapping", "Default PoE1", "Bossing", "Campaign"]);

    let opacity = || find("Load Mapping").computed_opacity();
    let hover = |position| {
        window.dispatch_event(WindowEvent::PointerMoved { position });
        mock_elapsed_time(Duration::from_millis(200));
    };
    let outside = LogicalPosition::new(5., 5.);
    let mapping = point("Reorder Mapping");
    let destination = point("Reorder Campaign");
    hover(outside);
    let inactive = opacity();
    assert!((0.55..0.65).contains(&inactive));
    assert_eq!(find("Load Default PoE1").computed_opacity(), 1.);
    hover(mapping);
    assert_eq!(opacity(), 1.);
    assert_eq!(find("Load Bossing").computed_opacity(), inactive);
    start(mapping);
    hover(destination);
    window.dispatch_event(WindowEvent::PointerReleased {
        position: destination,
        button,
    });
    mock_elapsed_time(Duration::from_millis(200));
    assert_eq!(names(), ["Default PoE1", "Bossing", "Campaign", "Mapping"]);
    assert_eq!(opacity(), inactive, "still under cursor");
    hover(outside);
    assert_eq!(opacity(), inactive);
    hover(point("Reorder Mapping"));
    assert_eq!(opacity(), 1.);
    key(Key::UpArrow);
    assert_eq!(names(), ["Default PoE1", "Bossing", "Mapping", "Campaign"]);

    // If released outside the card, the next visit is already a fresh hover.
    start(point("Reorder Mapping"));
    let beside = LogicalPosition::new(outside.x, point("Reorder Campaign").y);
    hover(beside);
    window.dispatch_event(WindowEvent::PointerReleased {
        position: beside,
        button,
    });
    mock_elapsed_time(Duration::from_millis(200));
    assert_eq!(names(), ["Default PoE1", "Bossing", "Campaign", "Mapping"]);
    assert_eq!(opacity(), inactive);
    hover(point("Reorder Mapping"));
    assert_eq!(opacity(), 1.);

    assert_eq!(ui.get_profile_index(), 0);
    assert_eq!(ui.get_profile_id(), active.as_str());
    assert_eq!(ui.get_life_threshold(), "47");
    assert!(ui.get_dirty_settings());
    let loaded = Editor::open(path.clone(), &legacy).unwrap();
    assert_eq!(loaded.edit.info.id, active);
    assert_eq!(loaded.profiles[0].id, active);
    assert_eq!(loaded.edit.config.health.threshold_percent, 60.);
    ui.hide().unwrap();
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn update_badge_and_list_help_respond_to_pointer_events() {
    use i_slint_backend_testing::{mock_elapsed_time, ElementHandle};
    use slint::platform::{PointerEventButton, WindowEvent};
    let _slint = init_slint_test();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(710, 470));
    ui.set_page(2);
    ui.set_profile_names(ModelRc::from([SharedString::from("Default")]));
    ui.show().unwrap();
    let badge =
        || ElementHandle::find_by_accessible_label(&ui, "Open release 1.10.0 on GitHub").next();
    assert!(badge().is_none());
    let clicked = Rc::new(std::cell::Cell::new(false));
    let received = clicked.clone();
    ui.on_open_release(move || received.set(true));
    ui.set_update_version("1.10.0".into());
    badge().unwrap().mock_single_click(PointerEventButton::Left);
    assert!(clicked.get());
    for label in [
        "About profiles",
        "Actions for Default",
        "About custom rules",
    ] {
        if label == "About custom rules" {
            ui.set_page(4);
        }
        let item = ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap();
        let p = item.absolute_position();
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(p.x + 5., p.y + 5.),
        });
        mock_elapsed_time(Duration::from_millis(230));
        assert!(ui.global::<StatusTooltipState>().get_visible(), "{label}");
        if label.starts_with("About ") {
            let tip = ElementHandle::find_by_element_id(&ui, "AppWindow::status-tooltip")
                .next()
                .unwrap();
            assert!(
                tip.size().width < 420. && tip.size().height > 40.,
                "{label} {:?}",
                tip.size()
            );
        }
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(5., 5.),
        });
        mock_elapsed_time(Duration::from_millis(30));
        assert!(!ui.global::<StatusTooltipState>().get_visible());
    }
}
