//! Pausing Bevy virtual time freezes the physics and clip clocks together.
//! Update and PreUpdate stay live for pointer and keyboard navigation.
use super::*;
use tileink_runtime::bevy_tileink::ui::{UiClick, UiNode};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    #[default]
    Title,
    Playing,
    Paused,
    Down,
    Summit,
}
impl Run {
    fn resume(&mut self, input: &mut Controls) {
        input.transition = match self.screen {
            Screen::Title => Some(course::Intent::Resume),
            Screen::Summit => Some(course::Intent::New(self.has_night && !self.night)),
            Screen::Down => Some(course::Intent::New(self.night)),
            _ => None,
        };
        self.screen = Screen::Playing;
    }
}
#[derive(Component)]
pub(super) struct MenuButton;
pub(super) fn spawn(mut commands: Commands) {
    commands.spawn((
        MenuButton,
        UiNode {
            action: "cloudstep.continue".into(),
            size: [218., 44.],
            offset: [0., 62.],
            radius: 22.,
            background: [255, 209, 90, 255],
            foreground: [23, 39, 70, 255],
            font_size: 17.,
            ..Default::default()
        },
    ));
}
pub(super) fn keys(keys: Res<ButtonInput<Key>>, mut run: ResMut<Run>, mut input: ResMut<Controls>) {
    if run.screen == Screen::Title
        && (keys.just_pressed(Key::Digit1) || (run.has_night && keys.just_pressed(Key::Digit2)))
    {
        input.transition = Some(course::Intent::New(keys.just_pressed(Key::Digit2)));
        run.screen = Screen::Playing;
    } else if keys.just_pressed(Key::KeyR) && run.screen != Screen::Title {
        input.transition = Some(course::Intent::New(run.night));
        run.screen = Screen::Playing;
    } else if keys.just_pressed(Key::Enter) && run.screen != Screen::Playing {
        run.resume(&mut input);
    } else if keys.just_pressed(Key::KeyP) || keys.just_pressed(Key::Escape) {
        match run.screen {
            Screen::Playing => {
                run.screen = Screen::Paused;
                *input = Controls::default();
            }
            Screen::Paused => run.screen = Screen::Playing,
            _ => {}
        }
    }
}
pub(super) fn click(
    mut run: ResMut<Run>,
    mut input: ResMut<Controls>,
    mut clicks: MessageReader<UiClick>,
) {
    if clicks.read().any(|e| e.action == "cloudstep.continue") && run.screen != Screen::Playing {
        run.resume(&mut input);
    }
}

pub(super) fn show(
    mut time: ResMut<Time<bevy_time::Virtual>>,
    run: Res<Run>,
    profile: Res<save::Profile>,
    mut button: Query<&mut UiNode, With<MenuButton>>,
    mut previous: Local<Option<Screen>>,
    mut cues: MessageWriter<Cue>,
) {
    if *previous == Some(run.screen) {
        return;
    }
    if matches!(run.screen, Screen::Paused | Screen::Down | Screen::Summit) {
        time.pause()
    } else {
        time.unpause()
    }
    if run.screen == Screen::Playing {
        cues.write(Cue::Start);
    }
    *previous = Some(run.screen);
    let Ok(mut node) = button.single_mut() else {
        return;
    };
    node.visible = run.screen != Screen::Playing;
    node.text = match run.screen {
        Screen::Title if profile.resume.is_some() => "Continue journey",
        Screen::Title => "Start journey",
        Screen::Playing => "",
        Screen::Paused => "Resume",
        Screen::Down => "Try again",
        Screen::Summit if run.has_night && !run.night => "Enter Moonrise",
        Screen::Summit => "Play again",
    }
    .into();
}
