use std::collections::BTreeMap;

use capsule_content::definition::borg::BorgDefinition;
use capsule_content::definition::borg::combat::ProjectileDefinition;
use capsule_content::definition::borg::part::{PartBearer, PartDefinition, ShownPart};
use capsule_model::animation::AnimationClip;
use capsule_model::skeleton::{
    Attachment, BodyPose, ClipMoment, HeldPart, Joint, JointShift, JointSize, JointTurn, Pose, PoseLayer,
    PoseRequest, Skeleton,
};
use glam::{Affine3A, Mat3, Quat, Vec3};

use super::{
    AnimationMoment, AnimationState, DoublePose, FeetState, FootPlanter, GunTurn, LatePart, MeasuredJoint,
    MovingPart, PartChange, PartPlace, UnitProfile, UnitState, UpperReturn, VeiledPart,
};

/// Group of joints of the upper body, by its name in the borg.
const UPPER_JOINTS: &str = "upper";
/// Group of joints of the wings, by its name in the borg.
const WING_JOINTS: &str = "wings";

/// Where every joint of a unit is in the world.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UnitPose {
    /// The joints.
    pub pose: Pose,
    /// Parts of the model the unit holds, those that it holds elsewhere too being copies of its pose.
    pub held_parts: Vec<usize>,
    /// Its parts that are there, by their names in the borg.
    pub named_parts: BTreeMap<String, HeldPart>,
    /// Those of them that play the movement the model keeps for them.
    pub moving_parts: Vec<MovingPart>,
    /// Those of them that always face the camera.
    pub facing_parts: Vec<HeldPart>,
    /// Those of them that are seen through.
    pub veiled_parts: Vec<VeiledPart>,
    /// Those of them that come late where their joints hold them.
    pub late_parts: Vec<LatePart>,
    /// Its double, if it has one.
    pub double: Option<DoublePose>,
    /// What changes in the parts of its body, by name.
    pub(super) part_changes: BTreeMap<String, PartChange>,
    /// The parts that float after the body, as the pose first places them, by name.
    pub(super) followers: BTreeMap<String, Attachment>,
    /// Where these parts are in the world, by name.
    pub(super) follower_places: BTreeMap<String, Affine3A>,
    /// Transform from the model to the world.
    pub placement: Affine3A,
    /// How much higher the hips are than where the clip puts them, in the size of the model.
    pub(crate) hip_rise: f32,
    /// What places the volumes that no joint moves: the whole unit, as high as its feet.
    pub(super) footing: Affine3A,
    /// What the sequence of its legs said of its feet when it took this pose.
    pub(crate) feet: FeetState,
}

impl UnitPose {
    /// The pose of a unit, as its clips put it.
    #[must_use]
    pub fn new(profile: &UnitProfile, state: &UnitState) -> Self {
        Self::planted(profile, state, None)
    }

    /// What the clips ask of the body before aiming, planting the feet and moving individual joints.
    pub(crate) fn layers<'a>(profile: &'a UnitProfile, state: &'a UnitState) -> Vec<PoseLayer<'a>> {
        let borg = &profile.borg;
        let turn = state.torso_turn;
        let group = |name: &str| borg.joint_groups.get(name).map(Vec::as_slice);
        let slots = group(UPPER_JOINTS);
        let mut layers = Vec::new();
        if let Some(legs) = &state.body.legs {
            layers.push(layer(profile, turn, &legs.animation, None));
        }
        let is_whole = layers.is_empty();
        layers.push(layer(
            profile,
            turn,
            &state.body.animation,
            slots.filter(|_| !is_whole),
        ));
        if let Some(wings) = &state.body.wings {
            layers.push(layer(profile, turn, &wings.animation, group(WING_JOINTS)));
        }
        if let Some((animation, covers_legs)) = state.upper_animation() {
            layers.push(layer(profile, turn, animation, slots.filter(|_| !covers_legs)));
        }
        layers
    }

    /// The pose of a unit whose feet something puts on the ground.
    pub(crate) fn planted(profile: &UnitProfile, state: &UnitState, planter: Option<&FootPlanter>) -> Self {
        let borg = &profile.borg;
        let layers = Self::layers(profile, state);
        let shown = Self::shown_parts(profile, state);
        let placement = state.placement();
        let vertical = placement
            .inverse()
            .transform_vector3(Vec3::Y)
            .normalize_or(Vec3::Y);
        let opacity = |name: &str, part: &PartDefinition| {
            let change = state.part_changes.get(name).and_then(|change| change.opacity);
            change.or_else(|| part.opacity_in(&state.colour))
        };
        let held_by = |is_bearer: fn(PartBearer) -> bool| {
            let parts = borg.parts.iter().filter(|(_, part)| is_bearer(part.bearer));
            let (parts, mut attachments): (Vec<_>, Vec<_>) = parts
                .map(|(name, part)| {
                    let change = state.part_changes.get(name).copied().unwrap_or_default();
                    let shown = match (change.part, shown.get(name)) {
                        (Some(shown), _) | (None, Some(&ShownPart::Part(shown))) => Some(shown),
                        (None, Some(ShownPart::Nothing(_))) => None,
                        (None, None) => Some(part.part),
                    };
                    let is_hidden = part.is_hidden || shown.is_none();
                    let usual = if is_hidden { Vec3::ZERO } else { Vec3::ONE };
                    let size = change.size.unwrap_or(usual) * state.part_size(name);
                    let swung = change.vertical_turn.unwrap_or_default().to_radians();
                    let attachment = attachment(part, change, shown.unwrap_or(part.part));
                    let placed = change.place.map(|place| {
                        let whole = placement.to_scale_rotation_translation().0;
                        placement.inverse()
                            * Joint::transform(place, attachment.joint_rotation, Vec3::ONE)
                            * Joint::transform(Vec3::ZERO, attachment.rotation, size * whole)
                    });
                    let attachment = Attachment {
                        size,
                        placed,
                        swung: Quat::from_axis_angle(vertical, swung),
                        is_apart: opacity(name, part).is_some(),
                        ..attachment
                    };
                    ((name, part), attachment)
                })
                .unzip();
            // A copy keeps its number while the part it is a copy of is away.
            Attachment::number(&mut attachments);
            (parts, attachments)
        };
        let (parts, mut attachments) = held_by(PartBearer::is_unit);
        let moving_parts = attachments.iter().zip(&parts);
        let moving_parts = moving_parts.filter_map(|(attachment, (name, _))| {
            let change = state.part_changes.get(*name)?;
            let moves = change.frame.is_some() || change.pace.is_some();
            moves.then(|| MovingPart {
                held: attachment.held(),
                frame: change.frame,
                pace: change.pace.unwrap_or_default(),
            })
        });
        let body = borg.body_frame.map(MovingPart::body);
        let moving_parts = body.into_iter().chain(moving_parts).collect();
        let facing_parts = attachments.iter().zip(&parts);
        let facing_parts = facing_parts
            .filter(|(attachment, (_, part))| part.faces_camera && attachment.size.min_element() > 0.0)
            .map(|(attachment, _)| attachment.held())
            .collect();
        let followers = parts.iter().zip(&attachments);
        let followers = followers
            .filter(|((_, part), held)| part.is_loose() && held.size.min_element() > 0.0)
            .map(|((name, part), held)| {
                let is_free = part.dangles.is_some() || part.streams.is_some();
                let rotation = if is_free { Vec3::ZERO } else { held.rotation };
                ((*name).clone(), Attachment { rotation, ..*held })
            });
        let followers = followers.collect();
        let veiled_parts = attachments.iter().zip(&parts);
        let veiled_parts = veiled_parts.filter_map(|(attachment, (name, part))| {
            Some(VeiledPart {
                held: attachment.held(),
                opacity: opacity(name, part)?,
            })
        });
        let veiled_parts = veiled_parts.collect();
        let is_there = |attachment: &Attachment| attachment.size.min_element() > 0.0;
        let named_parts = parts.iter().zip(&attachments);
        let named_parts = named_parts.filter(|(_, attachment)| is_there(attachment));
        let named_parts = named_parts.map(|((name, _), attachment)| ((*name).clone(), attachment.held()));
        let named_parts = named_parts.collect();
        let late_parts = attachments.iter().zip(&parts);
        let late_parts = late_parts.filter(|(attachment, _)| is_there(attachment));
        let late_parts = late_parts.filter_map(|(attachment, (name, _))| {
            Some(LatePart {
                held: attachment.held(),
                share: state.part_changes.get(*name)?.lag?,
            })
        });
        let late_parts = late_parts.collect();
        attachments.retain(is_there);
        let around_x = |angle: f32| Quat::from_rotation_x(-angle.to_radians());
        let lean = Quat::from_rotation_z(state.roll.to_radians()) * around_x(state.pitch);
        let hips = borg.aim.tilting_joint.into_iter();
        let leans = hips.flat_map(|slot| {
            [(lean, true), (around_x(state.tilt), false)].map(|(rotation, is_around_holder)| JointTurn {
                slot,
                rotation,
                is_around_holder,
            })
        });
        let turns = state.gun_turns.iter();
        let waist = borg.aim.waist.map(|slot| state.waist.of_joint(slot));
        let openings = state.openings.values();
        let openings = openings.map(|opening| opening.turn().of_joint(opening.joint()));
        let own_turns = state.body.joint_turns.iter();
        let own_turns = own_turns.map(|(&slot, &yaw)| {
            let turn = GunTurn {
                yaw,
                ..GunTurn::default()
            };
            turn.of_joint(slot)
        });
        let angles = state.joint_angles.iter();
        let angles = angles.map(|(&slot, angles)| JointTurn {
            slot,
            rotation: Joint::rotation(angles.map(f32::to_radians)),
            is_around_holder: false,
        });
        let turns: Vec<_> = turns
            .map(|(&slot, turn)| turn.of_joint(slot))
            .chain(leans)
            .chain(waist)
            .chain(own_turns)
            .chain(angles)
            .chain(openings)
            .collect();
        let sizes = state.joint_sizes.iter();
        let sizes: Vec<_> = sizes.map(|(&slot, &size)| JointSize { slot, size }).collect();
        let shifts = state.joint_shifts.iter();
        let shifts = shifts.map(|(&slot, &movement)| JointShift { slot, movement });
        let shifts: Vec<_> = shifts.collect();
        let request = PoseRequest {
            skeleton: &profile.skeleton,
            layers: &layers,
            attachments: &attachments,
            turns: &turns,
            sizes: &sizes,
            shifts: &shifts,
            moves_root: state.body.animation.moves_model,
        };
        let mut body = BodyPose::new(&request);
        let hip_rise = planter.map_or(0.0, |planter| planter.plant(borg, state, &mut body));
        let pose = Pose::around(body.clone(), &request);
        let double = state.double.map(|double| {
            let (_, mut attachments) = held_by(PartBearer::is_double);
            attachments.retain(is_there);
            let request = PoseRequest {
                attachments: &attachments,
                ..request
            };
            let pose = Pose::around(body, &request);
            DoublePose {
                pose: pose.placed(Affine3A::from_translation(double.away) * placement),
                held_parts: first_parts(&attachments),
                opacity: double.opacity,
            }
        });
        Self {
            pose: pose.placed(placement),
            held_parts: first_parts(&attachments),
            named_parts,
            moving_parts,
            facing_parts,
            veiled_parts,
            late_parts,
            double,
            part_changes: state.part_changes.clone(),
            followers,
            follower_places: BTreeMap::new(),
            placement,
            hip_rise,
            footing: Affine3A::from_translation(Vec3::Y * state.feet_lift) * placement,
            feet: state.feet_state(),
        }
    }

    /// Part of the model that each part of a unit shows, its own one or the one its sequences want.
    pub(crate) fn shown_parts(profile: &UnitProfile, state: &UnitState) -> BTreeMap<String, ShownPart> {
        let parts = profile.borg.parts.iter();
        let mut shown: BTreeMap<_, _> = parts
            .map(|(name, part)| (name.clone(), ShownPart::Part(part.part)))
            .collect();
        let layer = state.upper.as_ref().unwrap_or(&state.body);
        let returning = state.return_of_upper.as_ref().filter(|_| state.upper.is_none());
        let left = returning.and_then(UpperReturn::shown_parts).cloned();
        shown.extend(left.unwrap_or_else(|| layer.shown_parts(profile)));
        shown
    }

    /// Leaves the parts that come late on their way from where they were in the pose of the last tick, if they were there.
    pub(crate) fn delay(&mut self, skeleton: &Skeleton, previous: &Self) {
        let were_there = |part: &&LatePart| previous.late_parts.iter().any(|before| before.held == part.held);
        for part in self.late_parts.iter().filter(were_there) {
            self.pose.delay(skeleton, part.held, &previous.pose, part.share);
        }
    }

    /// Moves the whole unit.
    pub(crate) fn shift(&mut self, movement: Vec3) {
        self.place(Affine3A::from_translation(movement));
    }

    /// Makes the whole unit larger or smaller around a point.
    pub(crate) fn resize(&mut self, centre: Vec3, share: f32) {
        let resizing = Affine3A::from_translation(centre)
            * Affine3A::from_scale(Vec3::splat(share))
            * Affine3A::from_translation(-centre);
        self.place(resizing);
    }

    /// Puts a part that floats after the body somewhere, `axes` being the ones it turns and grows from.
    pub(crate) fn place_follower(&mut self, skeleton: &Skeleton, name: &str, axes: Affine3A) {
        if let Some(held) = self.followers.get(name) {
            let place = axes * Joint::transform(Vec3::ZERO, held.rotation, held.size);
            self.pose.place_part(skeleton, held.held(), place);
            self.follower_places.insert(name.to_owned(), place);
        }
    }

    /// Turns the whole unit around a vertical line, by an angle in degrees.
    pub(crate) fn turn(&mut self, centre: Vec3, degrees: f32) {
        let turn = Affine3A::from_translation(centre)
            * Affine3A::from_rotation_y(degrees.to_radians())
            * Affine3A::from_translation(-centre);
        self.place(turn);
    }

    fn place(&mut self, transform: Affine3A) {
        self.pose = std::mem::take(&mut self.pose).placed(transform);
        if let Some(double) = &mut self.double {
            double.pose = std::mem::take(&mut double.pose).placed(transform);
        }
        self.footing = transform * self.footing;
        let places = self.follower_places.values_mut();
        places.for_each(|place| *place = transform * *place);
    }

    /// The transform of the joint in a slot, or the one of the whole unit without any.
    #[must_use]
    pub fn joint(&self, slot: Option<usize>) -> Affine3A {
        slot.and_then(|slot| self.pose.in_slot(slot))
            .unwrap_or(self.placement)
    }

    /// The axes of a volume of the body, from the slot of the joint that moves it, if one does.
    #[must_use]
    pub fn volume_axes(&self, slot: Option<usize>) -> Affine3A {
        slot.and_then(|slot| self.pose.in_slot(slot))
            .unwrap_or(self.footing)
    }

    /// How far a joint has gone since another pose, along its own axes and in the size of the model.
    pub(super) fn stride(&self, previous: &Self, slot: usize) -> Vec3 {
        let joint = self.joint(Some(slot));
        let before = previous.joint(Some(slot));
        let way = joint.translation - before.translation;
        joint.inverse().transform_vector3(way.into())
    }

    /// What the routines of the borg know of a joint, `previous` being the pose a tick before.
    pub(crate) fn measure(&self, previous: &Self, slot: usize) -> MeasuredJoint {
        MeasuredJoint {
            stride: self.stride(previous, slot),
            axes: Mat3::from(self.joint(Some(slot)).matrix3),
        }
    }

    /// Where the volumes of a part that guards the unit are, unless the unit hides it.
    pub(crate) fn shield(&self, name: &str, part: &PartDefinition) -> Option<Affine3A> {
        let change = self.part_changes.get(name).copied().unwrap_or_default();
        let is_shown = change.size.is_none_or(|size| size.min_element() > 0.0);
        is_shown.then(|| self.part(part, change))
    }

    /// The axes of the joint, or of the part of the body, that something a borg shoots leaves it from.
    pub(crate) fn muzzle(&self, borg: &BorgDefinition, shot: &ProjectileDefinition) -> Affine3A {
        let part = shot.part.as_ref();
        let part = part.and_then(|name| self.placed_part(borg, name));
        part.unwrap_or_else(|| self.joint(shot.joint))
    }

    /// The transform of a part of the body by its name, whether it is there or not, as the routines of the borg change it.
    #[must_use]
    pub fn placed_part(&self, borg: &BorgDefinition, name: &str) -> Option<Affine3A> {
        let change = self.part_changes.get(name).copied().unwrap_or_default();
        let place = self.follower_places.get(name).copied();
        place.or_else(|| Some(self.part(borg.parts.get(name)?, change)))
    }

    /// Where the joints hold the parts that the routines follow, by name.
    pub(crate) fn followed_places(&self, borg: &BorgDefinition) -> BTreeMap<String, PartPlace> {
        let followed = borg.parts.iter().filter(|(_, part)| part.is_followed);
        followed
            .map(|(name, part)| {
                let change = self.part_changes.get(name).copied().unwrap_or_default();
                let holder = self.joint(Some(change.joint.unwrap_or(part.joint)));
                (name.clone(), PartPlace::new(&self.part(part, change), &holder))
            })
            .collect()
    }

    /// The transform of a part the body can hold, whether it is there or not.
    fn part(&self, part: &PartDefinition, change: PartChange) -> Affine3A {
        let attachment = attachment(part, change, part.part);
        let holder = self.placement.inverse() * self.joint(Some(attachment.slot));
        self.placement * attachment.placement(&holder)
    }
}

fn layer<'a>(
    profile: &'a UnitProfile,
    torso_turn: f32,
    animation: &'a AnimationState,
    slots: Option<&'a [usize]>,
) -> PoseLayer<'a> {
    let moment = |moment: &AnimationMoment| {
        let clip = profile.clips.get(moment.clip.as_str())?;
        Some(ClipMoment {
            clip: &clip.animation,
            frame: moment.frame,
            scale: clip.definition.scale,
            mirrored_joints: moment
                .is_mirrored
                .then_some(profile.borg.mirrored_joints.as_slice()),
            mixed: clip.mixed(moment.torso_turn.unwrap_or(torso_turn)),
        })
    };
    let of_other_borg = |left: &AnimationMoment, pose: &'a AnimationClip| ClipMoment {
        clip: pose,
        frame: left.frame,
        scale: 1.0,
        mirrored_joints: left
            .is_mirrored
            .then_some(profile.borg.mirrored_joints.as_slice()),
        mixed: None,
    };
    let leaving = animation.moments_left().map_while(|(left, pose, share)| {
        let left = match pose {
            Some(pose) => of_other_borg(left, pose),
            None => moment(left)?,
        };
        Some((left, share))
    });
    PoseLayer {
        moment: animation.current().and_then(moment),
        leaving: leaving.collect(),
        slots,
    }
}

/// The parts of the model that are held, those that are held several times being there once.
fn first_parts(attachments: &[Attachment]) -> Vec<usize> {
    let first = attachments.iter().filter(|attachment| attachment.copy == 0);
    first.map(|attachment| attachment.part).collect()
}

fn attachment(definition: &PartDefinition, change: PartChange, part: usize) -> Attachment {
    let usual = definition.attachment(part);
    let in_radians = |angles: Vec3| angles.map(f32::to_radians);
    Attachment {
        slot: change.joint.unwrap_or(usual.slot),
        joint_rotation: change.joint_rotation.map_or(usual.joint_rotation, in_radians),
        translation: change.translation.unwrap_or(usual.translation),
        rotation: change.rotation.map_or(usual.rotation, in_radians),
        ..usual
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use capsule_content::definition::borg::sequence::FeetHeight;
    use capsule_model::skeleton::Skeleton;
    use rhai::Dynamic;

    use super::*;
    use crate::unit::ProfileClip;
    use crate::unit::still_borg::STILL_BORG;

    const HIPS: usize = 1;
    const HEAD: usize = 2;
    /// Height of the hips over the feet, and of the head over the hips.
    const HEIGHT: f32 = 100.0;
    const CLIP: &str = "
        blend_ticks = 4
        speed = 1
        start_frame = 0
        scale = 1
    ";

    /// A borg with hips and a head over them, which stands with its hips at a height.
    fn profile(height: f32) -> UnitProfile {
        let joint = |parent, translation| Joint {
            parent,
            part: 0,
            translation,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
            inverse_bind: Affine3A::IDENTITY,
        };
        let joints = vec![
            joint(None, Vec3::ZERO),
            joint(Some(0), Vec3::Y * height),
            joint(Some(HIPS), Vec3::Y * HEIGHT),
        ];
        let mut borg: BorgDefinition = toml::from_str(STILL_BORG).expect("a valid borg");
        borg.aim.tilting_joint = Some(HIPS);
        let clip = ProfileClip {
            definition: toml::from_str(CLIP).expect("a clip"),
            animation: Arc::new(AnimationClip::default()),
            turned: None,
        };
        UnitProfile {
            id: "test".parse().expect("a valid name"),
            borg,
            clips: BTreeMap::from([("stand".to_owned(), clip)]),
            sequences: BTreeMap::new(),
            skeleton: Arc::new(Skeleton {
                slots: (0..joints.len()).collect(),
                joints,
            }),
            chains: Vec::new(),
            script_value: Dynamic::UNIT,
        }
    }

    fn unit() -> UnitState {
        UnitState {
            size: 1.0,
            ..UnitState::default()
        }
    }

    /// Enough joints for a single moving one to leave nine tenths of the body at rest.
    fn many_joints() -> UnitProfile {
        let mut profile = profile(HEIGHT);
        let skeleton = Arc::make_mut(&mut profile.skeleton);
        let child = skeleton.joints[HEAD].clone();
        skeleton.joints.resize(11, child);
        skeleton.slots = (0..skeleton.joints.len()).collect();
        profile
    }

    #[test]
    fn a_pose_may_start_at_rest_but_must_follow_even_a_single_moving_joint() {
        use capsule_model::animation::{Interpolation, JointTracks, Keyframe};

        let mut profile = many_joints();
        let clip = profile.clips.get_mut("stand").expect("a clip");
        let animation = Arc::make_mut(&mut clip.animation);
        animation.length = 1.0;
        let mut head = JointTracks::default();
        let key = |frame, value| Keyframe {
            frame,
            value,
            arriving: 0.0,
            leaving: 0.0,
            interpolation: Interpolation::Linear,
        };
        head.translation.axes[1].keys = vec![key(0.0, HEIGHT), key(1.0, HEIGHT * 0.5)];
        animation.tracks.insert(HEAD, head);
        let mut state = unit();
        state.body.animation.start("stand".into(), clip);
        let first = UnitPose::new(&profile, &state);
        assert!(!first.is_stiff(&profile, &state));
        state.body.animation.advance(1.0);
        assert!(first.is_stiff(&profile, &state));
        let moved = UnitPose::new(&profile, &state);
        assert!(!moved.is_stiff(&profile, &state));
        profile.clips.clear();
        assert!(first.is_stiff(&profile, &state));
    }

    #[test]
    fn only_the_driver_has_a_pose_while_two_units_are_joined() {
        let profile = many_joints();
        let mut state = unit();
        let pose = UnitPose::new(&profile, &state);
        assert!(pose.is_stiff(&profile, &state));
        state.follow(&unit());
        assert!(!pose.is_stiff(&profile, &state));
    }

    #[test]
    fn a_hull_with_independent_guns_needs_no_clip_unless_it_has_animations() {
        let mut profile = many_joints();
        let gun = toml::from_str("joints = [{ joint = 2, holder = 1 }]").expect("a gun");
        profile.borg.guns.insert("turret".into(), gun);
        let state = unit();
        let pose = UnitPose::new(&profile, &state);
        assert!(pose.is_stiff(&profile, &state));
        profile.clips.clear();
        assert!(!pose.is_stiff(&profile, &state));
    }

    fn place(profile: &UnitProfile, unit: &UnitState, slot: usize) -> Vec3 {
        UnitPose::new(profile, unit).joint(Some(slot)).translation.into()
    }

    #[test]
    fn an_attack_points_the_body_up_around_its_hips_and_a_plane_goes_up_around_its_feet() {
        let profile = profile(HEIGHT);
        let straight = unit();
        let [hips, head] = [HIPS, HEAD].map(|slot| place(&profile, &straight, slot));
        let quarter = 90.0;
        let aiming = UnitState {
            tilt: quarter,
            ..unit()
        };
        assert!(place(&profile, &aiming, HIPS).abs_diff_eq(hips, 1e-3));
        let raised = place(&profile, &aiming, HEAD);
        assert!((raised.y - hips.y).abs() < 1e-3 && (raised.distance(hips) - HEIGHT).abs() < 1e-3);
        let flying = UnitState {
            pitch: quarter,
            ..unit()
        };
        let [turned_hips, turned_head] = [HIPS, HEAD].map(|slot| place(&profile, &flying, slot));
        assert!(turned_hips.y.abs() < 1e-3 && turned_head.y.abs() < 1e-3);
        assert!((turned_head.length() - head.length()).abs() < 1e-3);
    }

    #[test]
    fn a_pose_keeps_what_was_said_of_the_feet_when_it_was_taken() {
        let profile = profile(HEIGHT);
        let mut unit = unit();
        unit.body.sequence.feet.follow(FeetHeight::Fixed(HEIGHT));
        let raised = unit.feet_state();
        let pose = UnitPose::new(&profile, &unit);
        unit.body.sequence.feet = FeetState::default();
        assert_eq!(pose.feet, raised);
        assert_eq!(UnitPose::new(&profile, &unit).feet, FeetState::default());
    }

    #[test]
    fn a_unit_that_becomes_another_borg_leaves_the_pose_it_had() {
        let (first, second) = (profile(HEIGHT), profile(3.0 * HEIGHT));
        let mut unit = unit();
        unit.body.animation.start("stand".into(), &first.clips["stand"]);
        let pose = first.still(&unit.body.animation).expect("a pose");
        unit.body.animation = unit.body.animation.of_other_borg(pose);
        unit.body.animation.start("stand".into(), &second.clips["stand"]);
        let mut heights = Vec::new();
        for _ in 0..5 {
            heights.push(place(&second, &unit, HIPS).y);
            unit.body.animation.advance(1.0);
        }
        let steps = [0.2, 0.4, 0.6, 0.8, 1.0].map(|share| HEIGHT * (1.0 + 2.0 * share));
        let gaps = heights
            .iter()
            .zip(steps)
            .map(|(height, step)| (height - step).abs());
        assert!(gaps.fold(0.0, f32::max) < 1e-3, "{heights:?}");
    }
}
