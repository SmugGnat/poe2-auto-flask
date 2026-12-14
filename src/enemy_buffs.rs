//! Owned enemy effect observations. Each game owns its memory interpretation.
use std::collections::BTreeSet;

use crate::rules::EnemyBuffFilter;

#[derive(Debug, Default)]
pub(crate) struct EnemyBuffs {
    pub enemies: Vec<EnemyEffects>,
}

#[derive(Debug)]
pub(crate) struct EnemyEffects {
    pub rarity: u8,
    pub distance_squared: f32,
    pub names: Vec<String>,
}

impl EnemyBuffs {
    fn scoped(&self, radius: u16, rarity: u8) -> impl Iterator<Item = &EnemyEffects> {
        let squared = f32::from(radius).powi(2);
        self.enemies
            .iter()
            .filter(move |enemy| enemy.rarity >= rarity && enemy.distance_squared <= squared)
    }

    pub fn count(&self, radius: u16, rarity: u8, filter: &EnemyBuffFilter) -> usize {
        self.scoped(radius, rarity)
            .filter(|enemy| {
                enemy
                    .names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&filter.id))
                    == filter.present
            })
            .count()
    }

    pub fn names(&self, radius: u16, rarity: u8) -> Vec<String> {
        self.scoped(radius, rarity)
            .flat_map(|enemy| enemy.names.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_and_absent_count_individual_enemies_within_scope() {
        let sample = EnemyBuffs {
            enemies: vec![
                EnemyEffects {
                    rarity: 2,
                    distance_squared: 100.0,
                    names: vec!["blinded".into()],
                },
                EnemyEffects {
                    rarity: 3,
                    distance_squared: 100.0,
                    names: vec![],
                },
                EnemyEffects {
                    rarity: 0,
                    distance_squared: 100.0,
                    names: vec![],
                },
                EnemyEffects {
                    rarity: 3,
                    distance_squared: 10_000.0,
                    names: vec![],
                },
            ],
        };
        let mut filter = EnemyBuffFilter {
            enabled: true,
            id: "BLINDED".into(),
            present: true,
        };
        assert_eq!(sample.count(60, 2, &filter), 1);
        filter.present = false;
        assert_eq!(sample.count(60, 2, &filter), 1);
        assert_eq!(sample.count(1, 2, &filter), 0);
        assert_eq!(EnemyBuffs::default().count(60, 2, &filter), 0);
        assert_eq!(sample.names(60, 2), vec!["blinded"]);
    }
}
