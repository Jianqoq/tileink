use crate::panel::Panel;
use tileink_runtime::playback::Mode;
impl Panel {
    pub fn update_mode(&self) {
        self.output.set(match self.transport.mode() {
            Mode::Edit => format!("   Edit      /      {:?}", self.tool.get()),
            Mode::Playing => "   Game      /      Playing".to_owned(),
            Mode::Paused => "   Game      /      Paused".to_owned(),
        });
    }
}
