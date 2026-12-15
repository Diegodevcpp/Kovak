use super::*;
impl Builder<'_> {
    pub(super) fn input(&mut self) {
        let config = self.config;
        let launch = &config.launch;
        let child = &mut self.plan;
        // Auto inherits both overrides, including a disabled HID reader. Native
        // wins over SDL in the runtime, so reset that preference when requesting
        // SDL. Auto mode still allows HID fallback if SDL cannot open the pad.
        match launch.ds_input {
            PlayStationInput::Auto => {}
            PlayStationInput::Native => {
                child
                    .env("KOVAK_DUALSENSE", "native")
                    .env("KOVAK_DS_SDL", "0");
            }
            PlayStationInput::Sdl => {
                child
                    .env("KOVAK_DUALSENSE", "auto")
                    .env("KOVAK_DS_SDL", "1");
            }
        }
        // DualSense: left unset when on, so they turn on only while a PlayStation
        // pad is connected (`1` would force the PS5 rumble curve on Xbox pads too).
        if !launch.ds_triggers {
            child.env("KOVAK_DS_TRIGGERS", "0");
        }
        if !launch.ds_haptics {
            child.env("KOVAK_DS_HAPTICS", "0");
        }
        if matches!(
            launch.ds_trigger_strength.as_str(),
            "strong" | "medium" | "weak" | "off"
        ) {
            child.env("KOVAK_DS_TRIGGER_STRENGTH", &launch.ds_trigger_strength);
        }
        if launch.ds_lightbar != "dynamic" && !launch.ds_lightbar.is_empty() {
            child.env("KOVAK_DS_LIGHTBAR", &launch.ds_lightbar);
        }
    }
}
