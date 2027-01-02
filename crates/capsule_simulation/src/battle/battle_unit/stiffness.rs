use std::sync::Arc;

use capsule_model::skeleton::{Joint, Pose, PoseRequest, Skeleton};
use glam::Affine3A;
use tracing::warn;

use super::BattleUnit;
use crate::unit::{UnitPose, UnitProfile, UnitState};

/// Least joints of a body that has limbs, and the share of them that are as the model has them in a pose that is none.
const LEAST_JOINTS: usize = 10;
const STIFF_SHARE: f32 = 0.9;
/// Difference under which a joint is as the model has it.
const STILL: f32 = 1e-3;
/// Role of what a borg plays when nothing else moves it.
const STAND_ROLE: &str = "idle";

/// Units that nothing moves.
impl BattleUnit {
    /// Whether its body, if it has limbs, is as its model has it instead of being moved by a clip.
    #[must_use]
    pub fn is_stiff(&self) -> bool {
        self.pose().is_stiff(self.profile(), self.state())
    }

    /// Makes the unit stand when it has become another borg that has no movement for what it does.
    pub(super) fn stand_in(&mut self) {
        let profile = Arc::clone(&self.spawn.profile);
        let state = self.scope.unit_mut();
        if state.body.animation.current().is_some() || !profile.can_play(STAND_ROLE) {
            return;
        }
        warn!(borg = %profile.id, action = %state.body.action, "a borg has no movement for what it does once it has changed");
        state.body.wanted_sequence = Some(STAND_ROLE.into());
        self.start_wanted();
    }
}

impl UnitPose {
    /// Whether a body is at rest when its animation should have moved it.
    pub(crate) fn is_stiff(&self, profile: &UnitProfile, state: &UnitState) -> bool {
        // A passenger shares its driver's pose. Only the driver's skeleton describes it.
        if state.is_carried {
            return false;
        }
        let skeleton = &profile.skeleton;
        let count = limbs(skeleton).count();
        let still = || {
            limbs(skeleton)
                .filter(|&(index, holder, joint)| at_rest(self.pose.joints(), index, holder, joint))
        };
        if count < LEAST_JOINTS || (still().count() as f32) < STIFF_SHARE * count as f32 {
            return false;
        }
        let Some(moment) = state.body.animation.current() else {
            // Some hulls have no body animation at all. Their guns turn independently.
            let borg = &profile.borg;
            let rigid = borg.animations.is_none()
                && profile.clips.is_empty()
                && borg.feet.as_ref().is_none_or(|feet| feet.legs.is_empty())
                && !borg.guns.is_empty();
            return !rigid;
        };
        let Some(clip) = profile.clips.get(moment.clip.as_str()) else {
            return true;
        };
        if !skeleton
            .slots
            .iter()
            .any(|slot| clip.animation.tracks.contains_key(slot))
        {
            return true;
        }
        // A clip may itself hold the model's pose, or move just one joint.
        // Check that every joint left at rest was meant to stay there at this frame.
        let wanted = Pose::new(&PoseRequest {
            skeleton,
            layers: &Self::layers(profile, state),
            attachments: &[],
            turns: &[],
            sizes: &[],
            shifts: &[],
            moves_root: state.body.animation.moves_model,
        });
        still().any(|(index, holder, joint)| !at_rest(wanted.joints(), index, holder, joint))
    }
}

fn at_rest(placed: &[Affine3A], index: usize, holder: usize, joint: &Joint) -> bool {
    let rest = Joint::transform(joint.translation, joint.rotation, joint.scale);
    let places = [holder, index].map(|joint| placed.get(joint).copied().unwrap_or_default());
    (places[0].inverse() * places[1]).abs_diff_eq(rest, STILL)
}

/// The joints of a body that follow another one, with their positions and those of the ones they follow.
fn limbs(skeleton: &Skeleton) -> impl Iterator<Item = (usize, usize, &Joint)> {
    let body = skeleton.joints.first().map(|joint| joint.part);
    let joints = skeleton.joints.iter().enumerate();
    let joints = joints.filter(move |(_, joint)| Some(joint.part) == body);
    joints.filter_map(|(index, joint)| Some((index, joint.parent?, joint)))
}
