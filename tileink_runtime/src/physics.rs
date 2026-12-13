//! Scene data describes collision in local space. Avian's solver, broad phase
//! and accumulated velocity belong to the disposable game world, never to undo.
use avian3d::prelude::*;
use bevy_app::{App, FixedFirst, FixedPostUpdate};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_time::{Fixed, Time};
use glam::{Vec2, Vec3};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum BodyMode {
    #[default]
    Static,
    Dynamic,
    Kinematic,
    Character,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum Shape {
    #[default]
    Box,
    Sphere,
    Capsule,
}

/// Dimensions are full side lengths in local units before the entity's scale.
/// Capsule height includes both hemispheres. Y is up.
#[derive(Clone, Debug, Component, Reflect)]
#[reflect(Component)]
pub struct PhysicsBody {
    pub mode: BodyMode,
    pub shape: Shape,
    pub width: f32,
    pub height: f32,
    pub depth: f32,
    pub radius: f32,
    pub friction: f32,
    pub bounce: f32,
    pub speed: f32,
    pub jump_speed: f32,
    pub slope_degrees: f32,
}
impl Default for PhysicsBody {
    fn default() -> Self {
        Self {
            mode: BodyMode::Static,
            shape: Shape::Box,
            width: 1.,
            height: 1.,
            depth: 1.,
            radius: 0.5,
            friction: 0.5,
            bounce: 0.,
            speed: 5.,
            jump_speed: 5.,
            slope_degrees: 45.,
        }
    }
}
impl PhysicsBody {
    pub fn valid(&self) -> bool {
        [self.width, self.height, self.depth, self.radius]
            .into_iter()
            .all(|n| (1e-4..=1e5).contains(&n))
            && (self.shape != Shape::Capsule || self.height >= 2. * self.radius)
            && (0.0..=1.).contains(&self.bounce)
            && (0.0..=10.).contains(&self.friction)
            && (0.0..=89.).contains(&self.slope_degrees)
            && [self.speed, self.jump_speed]
                .into_iter()
                .all(|n| (0.0..=1e4).contains(&n))
    }
    fn collider(&self) -> Collider {
        match self.shape {
            Shape::Box => Collider::cuboid(self.width, self.height, self.depth),
            Shape::Sphere => Collider::sphere(self.radius),
            Shape::Capsule => Collider::capsule(self.radius, self.height - 2. * self.radius),
        }
    }
}

/// Game logic sets a world X,Z direction and optionally a one-shot jump in
/// FixedUpdate. Grounded is the result of the last sweep, including slopes.
#[derive(Component, Default)]
pub struct Motor {
    pub direction: Vec2,
    pub jump: bool,
    pub grounded: bool,
}

pub(crate) fn install(app: &mut App) {
    app.add_plugins(PhysicsPlugins::default())
        .add_systems(FixedFirst, attach)
        .add_systems(
            FixedPostUpdate,
            drive
                .after(PhysicsSystems::StepSimulation)
                .before(PhysicsSystems::Writeback),
        );
}

fn attach(
    mut commands: Commands,
    bodies: Query<(Entity, &PhysicsBody, Has<Motor>), Changed<PhysicsBody>>,
    mut removed: RemovedComponents<PhysicsBody>,
) {
    for entity in removed.read() {
        if let Ok(mut e) = commands.get_entity(entity) {
            e.remove::<(
                RigidBody,
                Collider,
                Friction,
                Restitution,
                Motor,
                CustomPositionIntegration,
            )>();
        }
    }
    for (id, body, driven) in &bodies {
        let mut e = commands.entity(id);
        if !body.valid() {
            e.remove::<(
                RigidBody,
                Collider,
                Friction,
                Restitution,
                Motor,
                CustomPositionIntegration,
            )>();
            continue;
        }
        let mode = match body.mode {
            BodyMode::Static => RigidBody::Static,
            BodyMode::Dynamic => RigidBody::Dynamic,
            BodyMode::Kinematic | BodyMode::Character => RigidBody::Kinematic,
        };
        e.insert((
            mode,
            body.collider(),
            Friction::new(body.friction),
            Restitution::new(body.bounce),
        ));
        if body.mode == BodyMode::Character {
            e.insert(CustomPositionIntegration);
            if !driven {
                e.insert(Motor::default());
            }
        } else if driven {
            e.remove::<(CustomPositionIntegration, Motor)>();
        }
    }
}

type Driver<'a> = (
    Entity,
    &'a PhysicsBody,
    &'a Collider,
    &'a Position,
    &'a Rotation,
    &'a mut LinearVelocity,
    &'a mut Motor,
);
fn drive(
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    gravity: Res<Gravity>,
    sweep: MoveAndSlide,
    mut characters: Query<Driver>,
) {
    for (id, body, shape, position, rotation, mut velocity, mut motor) in &mut characters {
        let d = if motor.direction.is_finite() {
            motor.direction.clamp_length_max(1.) * body.speed
        } else {
            Vec2::ZERO
        };
        let mut y = velocity.y;
        if std::mem::take(&mut motor.jump) && motor.grounded {
            y = body.jump_speed;
        }
        y += gravity.0.y * time.delta_secs();
        motor.grounded = false;
        let walkable = body.slope_degrees.to_radians().cos();
        let result = sweep.move_and_slide(
            shape,
            position.0,
            rotation.0,
            Vec3::new(d.x, y, d.y),
            time.delta(),
            &MoveAndSlideConfig::default(),
            &SpatialQueryFilter::from_excluded_entities([id]),
            |hit| {
                if hit.normal.y >= walkable {
                    if y <= 0. {
                        motor.grounded = true;
                    }
                } else if hit.normal.y > 0. {
                    // Treat an unwalkable face as a vertical wall. A normal
                    // with an upward component would convert input into lift.
                    let face = Vec3::new(hit.normal.x, 0., hit.normal.z);
                    if let Ok(n) = face.try_into() {
                        *hit.normal = n;
                    }
                }
                MoveAndSlideHitResponse::Accept
            },
        );
        velocity.0 = result.projected_velocity;
        if motor.grounded {
            velocity.y = 0.;
        }
        // All controllers query the same completed physics step. Defer writes
        // until every character has swept, before Avian converts to local space.
        commands.entity(id).insert(Position(result.position));
    }
}
