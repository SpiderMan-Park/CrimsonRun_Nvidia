//! XInput follows the selected controller source independently of mouse look.
use super::Controls;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum XInputRoute {
    Gameplay,
    Off,
}

impl XInputRoute {
    pub(super) fn for_poll(mode: Controls) -> Self {
        match mode {
            Controls::Auto | Controls::Gamepad => Self::Gameplay,
            Controls::DualSense | Controls::Keyboard => Self::Off,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_input_shares_the_pad() {
        assert_eq!(XInputRoute::for_poll(Controls::Auto), XInputRoute::Gameplay);
    }

    #[test]
    fn gamepad_mode_keeps_xinput() {
        assert_eq!(XInputRoute::for_poll(Controls::Gamepad), XInputRoute::Gameplay);
    }

    #[test]
    fn dualsense_only_leaves_xinput_off() {
        assert_eq!(XInputRoute::for_poll(Controls::DualSense), XInputRoute::Off);
    }

    #[test]
    fn keyboard_only_leaves_xinput_off() {
        assert_eq!(XInputRoute::for_poll(Controls::Keyboard), XInputRoute::Off);
    }
}
