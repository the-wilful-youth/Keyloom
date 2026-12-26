//! The virtual keyboard keyloom-inputd types through (`/dev/uinput`), named [`VIRTUAL_KEYBOARD_NAME`] so device
//! enumeration skips it and typed text never loops back into matching.

use crate::keys::{MAX_TYPED_CODE, VIRTUAL_KEYBOARD_NAME, validate_steps};
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};
use keyloom_ipc::inputd::Step;
use std::collections::BTreeSet;
use std::io;
use std::time::Duration;

pub struct VirtualKeyboard {
    device: VirtualDevice,
}

impl VirtualKeyboard {
    pub fn new() -> io::Result<Self> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for code in 1..=MAX_TYPED_CODE {
            keys.insert(KeyCode(code));
        }
        let device = VirtualDevice::builder()?
            .name(VIRTUAL_KEYBOARD_NAME)
            .with_keys(&keys)?
            .build()?;
        Ok(VirtualKeyboard { device })
    }

    /// Sends `steps` with `delay` between them. Keys still down at the end (or after a failure) are released, so a
    /// broken request can't leave Shift or Ctrl stuck.
    pub fn send(&mut self, steps: &[Step], delay: Duration) -> io::Result<()> {
        validate_steps(steps).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let mut down = BTreeSet::new();
        let mut result = Ok(());
        for (i, s) in steps.iter().enumerate() {
            if i > 0 && !delay.is_zero() {
                std::thread::sleep(delay);
            }
            if let Err(e) = self.key(s.code, s.down) {
                result = Err(e);
                break;
            }
            if s.down {
                down.insert(s.code);
            } else {
                down.remove(&s.code);
            }
        }
        for code in down.into_iter().rev() {
            let r = self.key(code, false);
            if result.is_ok() {
                result = r;
            }
        }
        result
    }

    fn key(&mut self, code: u16, down: bool) -> io::Result<()> {
        self.device
            .emit(&[InputEvent::new(EventType::KEY.0, code, down as i32)])
    }
}
