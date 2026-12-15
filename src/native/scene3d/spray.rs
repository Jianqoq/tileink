//! Sample source motion at 60 Hz independently of display frame rate.
//! Keep a half second of emitter history, not host particle positions.
//! Gravity, launch cone, lifetime, exposure streak and depth run on GPU.
use super::pbr::{Ocean, WaterReadings};
use glam::Vec2;

type Sources = [[f32; 4]; 8];
#[derive(Default)]
pub(super) struct Spray {
    last: Option<(f32, Sources)>,
    history: [Sources; 32],
    until: Option<f32>,
    reserved: bool,
}
impl Spray {
    pub const fn reserved(&self) -> bool {
        self.reserved || self.active()
    }
    pub const fn active(&self) -> bool {
        self.until.is_some()
    }
    pub fn record(&mut self, sea: Ocean, prior: Option<WaterReadings>) {
        if !sea.enabled || !sea.spray {
            if self.last.is_some() {
                *self = Self::default();
            }
            return;
        }
        self.reserved = sea.coast.contacts.iter().any(|c| c.radius > 0.);
        let now = sea.time;
        let mut current = Sources::default();
        for (i, c) in sea.coast.contacts.iter().enumerate() {
            if c.radius <= 0. {
                continue;
            }
            let center = Vec2::from(c.center);
            let r = prior
                .filter(|p| {
                    (0.0..0.2).contains(&(now - p.time))
                        && Vec2::from(p.centers[i]).distance(center) < 2.5
                })
                .map(|p| p.water[i]);
            let h = r.map_or(sea.level, |s| s.height);
            let flow = r.map_or(sea.coast.current, |s| s.flow);
            let relative = Vec2::new(c.velocity[0], c.velocity[2]) - Vec2::from(flow);
            let intensity = ((relative.length() + c.velocity[1].abs() * 2. - 0.8) * 0.14)
                .clamp(0., 1.)
                * ((h - c.bottom) / c.radius).clamp(0., 1.);
            current[2 * i] = [center.x, h, center.y, intensity];
            current[2 * i + 1] = [relative.x, relative.y, c.radius, now];
        }
        if self.last.is_some_and(|(t, _)| now == t) {
            return;
        }
        if self.until.is_some_and(|t| now > t) {
            self.until = None;
        }
        let tick = (now * 60.).floor() as i64;
        let (start, prev) = match self.last {
            Some((t, v)) if now > t && now - t <= 0.2 => (t, v),
            _ => {
                self.history = Default::default();
                self.until = None;
                (now, current)
            }
        };
        let from = if start == now {
            tick
        } else {
            (start * 60.).floor() as i64 + 1
        };
        for k in from..=tick {
            let birth = k as f32 / 60.;
            let t = if now == start {
                1.
            } else {
                ((birth - start) / (now - start)).clamp(0., 1.)
            };
            let row = &mut self.history[(k & 31) as usize];
            *row = current;
            for i in (0..8).step_by(2) {
                if current[i][3] == 0. {
                    continue;
                }
                self.until = Some(now + 0.54);
                if prev[i][3] > 0.
                    && (prev[i][0] - current[i][0]).hypot(prev[i][2] - current[i][2]) < 4.
                {
                    for j in 0..3 {
                        row[i][j] = prev[i][j] + (current[i][j] - prev[i][j]) * t;
                    }
                }
                row[i + 1][3] = birth;
            }
        }
        self.last = Some((now, current));
    }
    pub fn encode(&self, data: &mut Vec<[f32; 4]>, focal: f32) {
        // One extra batch. Negative slot count selects the spray launch model.
        if let Some((time, _)) = self.last
            && self.reserved()
        {
            data.extend([
                [0., 0., 0., time],
                [0.; 4],
                [0.53, -128., 0.008, 37.],
                [0.58, 0.72, 0.77, 9.81],
                [0.02, 0.036, 0.022, 0.006].map(|v| v * focal),
                [0.1, 0.6, 0.48, 0.],
            ]);
            data.extend(self.history.iter().flatten().copied());
        }
    }
}

#[test]
fn ocean_spray_tracks_birth_locations_and_clears_on_seek() {
    use super::pbr::WaterContact;
    let mut s = Spray::default();
    let mut o = Ocean {
        enabled: true,
        ..Default::default()
    };
    o.coast.contacts[0] = WaterContact {
        radius: 0.5,
        bottom: -0.2,
        ..Default::default()
    };
    s.record(o, None);
    assert!(!s.active());
    o.coast.contacts[0].velocity[0] = 8.;
    o.time = 0.125;
    s.record(o, None);
    assert!(s.active());
    let frozen = s.history;
    s.record(o, None);
    assert_eq!(frozen, s.history);
    o.coast.contacts[0].center[0] = 1.;
    o.time += 0.125;
    s.record(o, None);
    assert_eq!(s.history[7][0][0], 0.);
    assert!(s.history[15][0][0] > 0.8);
    o.coast.contacts[0].bottom = 1.;
    o.time = 0.01;
    s.record(o, None);
    assert!(!s.active());
}
