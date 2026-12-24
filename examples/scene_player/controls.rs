use crate::{Result, platform::Window};
use glam::{Mat4, Quat, Vec2, Vec3};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::ClientToScreen,
        UI::{
            Controls::Dialogs::{
                GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OPENFILENAMEW,
            },
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, VK_ESCAPE, VK_F1, VK_F2, VK_F12, VK_HOME, VK_RBUTTON, VK_SHIFT,
            },
            WindowsAndMessaging::{
                GetCursorPos, GetForegroundWindow, SW_SHOW, SetCursorPos, ShowCursor, ShowWindow,
            },
        },
    },
    core::{PWSTR, w},
};

pub fn choose_scene() -> Option<PathBuf> {
    let mut file = vec![0u16; 32768];
    let mut dlg = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrTitle: w!("Open a Tileink scene package"),
        lpstrFilter: w!("Tileink scene\0scene.json\0JSON\0*.json\0\0"),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: The dialog runs synchronously with the advertised writable buffer.
    if !unsafe { GetOpenFileNameW(&raw mut dlg) }.as_bool() {
        return None;
    }
    Some(OsString::from_wide(&file[..file.iter().position(|&x| x == 0)?]).into())
}

pub struct Camera {
    start: Mat4,
    position: Vec3,
    rotation: Quat,
}

impl Camera {
    pub fn new(view: Mat4) -> Result<Self> {
        if !view.is_finite() || (view.determinant() - 1.).abs() > 0.001 {
            return Err("Invalid scene camera transform".into());
        }
        let pose = view.inverse();
        let position = pose.w_axis.truncate();
        let rotation = Quat::from_mat4(&pose).normalize();
        if !pose.is_finite()
            || !Mat4::from_rotation_translation(rotation, position).abs_diff_eq(pose, 0.001)
        {
            return Err("Invalid scene camera transform".into());
        }
        Ok(Self {
            start: view,
            position,
            rotation,
        })
    }

    pub fn advance(&mut self, movement: Vec3, mouse: Vec2) -> Mat4 {
        let pitch = (self.rotation * Vec3::NEG_Z).z.clamp(-1., 1.).asin();
        let turn = -mouse * 0.0025;
        let delta = (pitch + turn.y).clamp(-1.56, 1.56) - pitch;
        if mouse != Vec2::ZERO {
            self.rotation =
                (Quat::from_rotation_z(turn.x) * self.rotation * Quat::from_rotation_x(delta))
                    .normalize();
        }
        self.position +=
            self.rotation * Vec3::new(movement.x, 0., -movement.y) + Vec3::Z * movement.z;
        Mat4::from_rotation_translation(self.rotation, self.position).inverse()
    }

    pub fn reset(&mut self) -> Result<Mat4> {
        *self = Self::new(self.start)?;
        Ok(self.start)
    }
}

#[derive(Default)]
pub struct Input {
    origin: Option<POINT>,
    previous: [bool; 4],
}

pub struct Motion {
    pub movement: Vec3,
    pub mouse: Vec2,
    pub actions: [bool; 4],
}

fn hwnd(window: &Window) -> Result<HWND> {
    let RawWindowHandle::Win32(h) = window.window_handle()?.as_raw() else {
        return Err("Missing Win32 window".into());
    };
    Ok(HWND(h.hwnd.get() as *mut std::ffi::c_void))
}

pub fn show(window: &Window) -> Result {
    let handle = hwnd(window)?;
    // SAFETY: Window owns this HWND on the current thread.
    unsafe {
        let _ = ShowWindow(handle, SW_SHOW);
    }
    Ok(())
}

impl Input {
    pub fn release(&mut self) {
        if let Some(original) = self.origin.take() {
            // SAFETY: Balance the single hide call on this thread and restore the cursor.
            unsafe {
                ShowCursor(true);
                let _ = SetCursorPos(original.x, original.y);
            }
        }
    }

    pub fn poll(&mut self, window: &Window, seconds: f32) -> Result<Option<Motion>> {
        let handle = hwnd(window)?;
        let mut motion = Motion {
            movement: Vec3::ZERO,
            mouse: Vec2::ZERO,
            actions: [false; 4],
        };
        // SAFETY: This is the window's owner thread. All POINT pointers remain
        // live through the Win32 calls and only the active window consumes input.
        unsafe {
            if GetForegroundWindow() != handle {
                self.release();
                self.previous = [false; 4];
                return Ok(Some(motion));
            }
            let down = |key: u16| GetAsyncKeyState(i32::from(key)) < 0;
            if down(VK_ESCAPE.0) {
                return Ok(None);
            }
            let keys = [VK_HOME, VK_F1, VK_F12, VK_F2].map(|k| down(k.0));
            motion.actions = std::array::from_fn(|i| keys[i] && !self.previous[i]);
            self.previous = keys;
            let axis = |a: u8, b: u8| f32::from(down(u16::from(a))) - f32::from(down(u16::from(b)));
            let speed = if down(VK_SHIFT.0) { 8.0 } else { 2.4 };
            motion.movement = Vec3::new(axis(b'D', b'A'), axis(b'W', b'S'), axis(b'E', b'Q'))
                .normalize_or_zero()
                * speed
                * seconds.min(0.1);
            if down(VK_RBUTTON.0) {
                let size = window.inner_size()?;
                let mut center = POINT {
                    x: (size.width / 2) as i32,
                    y: (size.height / 2) as i32,
                };
                ClientToScreen(handle, &raw mut center).ok()?;
                let mut current = POINT::default();
                GetCursorPos(&raw mut current)?;
                let dx = current.x - center.x;
                let dy = current.y - center.y;
                if self.origin.is_some() {
                    motion.mouse = Vec2::new(dx as f32, dy as f32);
                } else if dx.unsigned_abs() <= size.width / 2
                    && dy.unsigned_abs() <= size.height / 2
                {
                    self.origin = Some(current);
                    ShowCursor(false);
                }
                if self.origin.is_some() {
                    SetCursorPos(center.x, center.y)?;
                }
            } else {
                self.release();
            }
        }
        Ok(Some(motion))
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_moves_in_camera_space_and_home_restores_pose() -> Result {
        let original = glam::camera::rh::view::look_at_mat4(Vec3::Z, Vec3::Z + Vec3::X, Vec3::Z);
        let mut camera = Camera::new(original)?;
        let moved = camera.advance(Vec3::Y * 2., Vec2::ZERO);
        assert!(
            moved
                .inverse()
                .w_axis
                .truncate()
                .abs_diff_eq(Vec3::new(2., 0., 1.), 1e-5)
        );
        assert!(camera.advance(Vec3::ZERO, Vec2::splat(1e4)).is_finite());
        assert_eq!(camera.reset()?, original);
        assert!(
            camera
                .advance(Vec3::ZERO, Vec2::ZERO)
                .abs_diff_eq(original, 1e-5)
        );
        assert!(Camera::new(Mat4::ZERO).is_err());
        assert!(Camera::new(Mat4::from_scale(Vec3::new(2., 0.5, 1.))).is_err());
        Ok(())
    }
}
