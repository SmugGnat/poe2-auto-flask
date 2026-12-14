//! One exclusive channel, revalidated independently of action intervals.
use super::*;
use crate::input::condition::InputMode;
use crate::input::held::HeldInput;

pub(super) struct Channel {
    rule: u32,
    branch: Branch,
    binding: KeyBinding,
    area: AreaInfo,
    weapon_set: Option<u32>,
    position: Option<[f32; 2]>,
    input: HeldInput,
    triggers: Vec<(usize, usize)>,
}

impl Channel {
    pub(super) fn new(
        rule: u32,
        branch: Branch,
        binding: KeyBinding,
        area: AreaInfo,
        weapon_set: Option<u32>,
        input: HeldInput,
        frame: Option<&InputFrame>,
    ) -> Self {
        let triggers = branch
            .groups
            .iter()
            .enumerate()
            .flat_map(|(group, entries)| {
                entries
                    .conditions
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, condition)| {
                        let input = condition.input.as_ref()?;
                        (condition.field == Field::Input
                            && is_trigger(input.mode, input.duration_ms)
                            && frame.and_then(|frame| frame.read(input)) == Some(1.0))
                        .then_some((group, index))
                    })
            })
            .collect();
        Self {
            rule,
            branch,
            binding,
            area,
            weapon_set,
            position: None,
            input,
            triggers,
        }
    }

    pub(super) fn with_position(mut self, position: Option<[f32; 2]>) -> Self {
        self.position = position;
        self
    }

    fn matches(&self, sample: &mut Observation<'_>) -> Match {
        continued_match(sample.game, &self.branch, &self.triggers, |condition| {
            sample.read(condition)
        })
    }
}

pub(crate) struct ChannelTick<'a> {
    pub game: Game,
    pub process: &'a Process,
    pub session: &'a mut GameSession,
    pub vitals: LiveVitals,
    pub area: &'a AreaInfo,
    pub bindings: Option<&'a poe2::bindings::BindingManager>,
    pub now: Instant,
}

impl RuleRuntime {
    pub(crate) fn control_is_down(&self) -> bool {
        self.channel
            .as_ref()
            .map_or_else(crate::input::control_is_down, |channel| {
                channel.input.control_is_down()
            })
    }

    pub(crate) fn holding(&self) -> bool {
        self.channel.is_some()
    }

    pub(crate) fn stop_channel(&mut self) {
        if let Some(channel) = self.channel.take() {
            let id = channel.rule;
            drop(channel);
            // Minimum Interval separates complete channel attempts, including
            // a watchdog expiry or a partial/failed cast.
            self.last_dispatch.insert(id, Instant::now());
        }
    }

    /// Returns true for both an ongoing channel and its release tick. Other
    /// automation cannot interrupt it or fire during its release transition.
    pub(crate) fn maintain_channel(&mut self, context: ChannelTick<'_>) -> io::Result<bool> {
        let active = self.active();
        let Some(channel) = self.channel.as_mut() else {
            return Ok(false);
        };
        let result = (|| {
            let ChannelTick {
                game,
                process,
                session,
                vitals,
                area,
                bindings,
                now,
            } = context;
            if !active
                || channel.area != *area
                || vitals.health.current <= 0
                || !crate::input::is_process_foreground(process.pid())
                || channel.input.control_is_down()
                || !channel.binding.pointer_targets(process.pid())
            {
                return Ok(false);
            }
            let mut sample = Observation::new(game, process, session, vitals, area);
            sample.input = self.input_frame.clone();
            let mut position = None;
            match game {
                Game::Poe1 => {
                    sample.vitals = sample.session.poe1_verify_vitals(process)?;
                    if sample.session.poe1_chat_active(process)? {
                        return Ok(false);
                    }
                    let effects = sample.session.poe1_verify_effects(process)?;
                    if crate::poe1::decision::blocks_grace_period(&effects) {
                        return Ok(false);
                    }
                    sample.effects = Some(Some(effects));
                }
                Game::Poe2 => {
                    let probe = sample.session.poe2_probe()?;
                    sample.vitals = poe2::sample_vitals(process, probe)?;
                    if bindings.is_none_or(|bindings| !bindings.is_current())
                        || poe2::hotbar::chat_active(process, probe)?
                        || poe2::area::resolve_area_info(process, probe)? != *area
                        || poe2::skills::current_weapon_set(process, probe) != channel.weapon_set
                    {
                        return Ok(false);
                    }
                    if channel.branch.action.movement.enabled {
                        position = Some(poe2::movement::position(process, probe)?);
                    }
                    let effects = poe2::buffs::player_effects(process, probe)?;
                    if effects.grace_period() != Some(false) {
                        return Ok(false);
                    }
                    sample.poe2.effects = Some(Some(effects));
                    let Some(keys) = bindings.and_then(|bindings| bindings.current().skill_keys())
                    else {
                        return Ok(false);
                    };
                    sample.poe2_hotbar();
                    sample.poe2_skills();
                    let assigned = sample
                        .poe2
                        .hotbar
                        .as_ref()
                        .and_then(Option::as_ref)
                        .zip(sample.poe2.skills.as_ref().and_then(Option::as_ref))
                        .is_some_and(|(bar, skills)| {
                            bar.matches_key(
                                skills,
                                &channel.branch.action.skill,
                                keys,
                                channel.binding,
                            )
                        });
                    if !assigned {
                        return Ok(false);
                    }
                }
            }
            if sample.vitals.health.current <= 0
                || sample.channelled(&channel.branch.action.skill) != Some(true)
                || continued_movement(
                    game,
                    channel.branch.action.movement,
                    self.movement,
                    channel.position,
                    position,
                ) != Match::Yes
                || channel.matches(&mut sample) != Match::Yes
                || now.elapsed() > SAMPLE_MAX_GAP
            {
                return Ok(false);
            }
            channel.position = position;
            Ok(channel.input.renew())
        })();
        if !matches!(result, Ok(true)) {
            self.stop_channel();
        }
        result.map(|_| true)
    }
}

fn continued_movement(
    game: Game,
    gate: MovementGate,
    sample: Option<MovementSample>,
    previous: Option<[f32; 2]>,
    current: Option<[f32; 2]>,
) -> Match {
    if !gate.enabled {
        return Match::Yes;
    }
    if game != Game::Poe2 {
        return movement_matches(gate, sample);
    }
    let Some((sample, (previous, current))) = sample.zip(previous.zip(current)) else {
        return Match::Unavailable;
    };
    if !previous
        .iter()
        .chain(&current)
        .all(|value| value.is_finite())
    {
        return Match::Unavailable;
    }
    // Channel animations replace idle/run animations. Position distinguishes
    // a stationary cast from a moving cast. The initial run-duration requirement
    // was already met before key-down; it does not reset itself during casting.
    let moving = sample.state == MovementState::Running || previous != current;
    let matches = match gate.mode {
        MovementMode::Moving => moving,
        MovementMode::NotMoving => !moving,
    };
    if matches {
        Match::Yes
    } else {
        Match::No
    }
}

fn continued_match(
    game: Game,
    branch: &Branch,
    triggers: &[(usize, usize)],
    mut read: impl FnMut(&Condition) -> Option<f64>,
) -> Match {
    branch
        .mode
        .fold(branch.groups.iter().enumerate().map(|(g, group)| {
            group
                .mode
                .fold(group.conditions.iter().enumerate().map(|(c, condition)| {
                    let value = if triggers.contains(&(g, c))
                        || (condition.field == Field::SkillReady
                            && same_skill(game, &condition.id, &branch.action.skill))
                    {
                        Some(1.0)
                    } else {
                        read(condition)
                    };
                    condition.matches(value)
                }))
        }))
}

fn is_trigger(mode: InputMode, duration: u32) -> bool {
    mode == InputMode::Released || (mode == InputMode::Pressed && duration == 0)
}

fn same_skill(game: Game, left: &str, right: &str) -> bool {
    if game == Game::Poe2 {
        poe2::skills::matching_id(left, right)
    } else {
        left.eq_ignore_ascii_case(right)
    }
}

#[cfg(test)]
mod tests;
