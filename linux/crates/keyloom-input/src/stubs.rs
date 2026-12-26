//! Non-Linux stand-ins for the kernel/XKB modules: same names, constructors fail with `Unsupported`, so the types
//! are uninhabited and their methods unreachable.

pub mod keymap {
    use crate::layout::Rmlvo;
    use keyloom_ipc::inputd::{KeyValue, Step};
    use std::convert::Infallible;
    use std::io;

    pub struct Keymap(Infallible);
    pub struct Translator(Infallible);
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct KeyOutput {
        pub keysym: u32,
        pub text: String,
        pub mask: u64,
        pub composing: bool,
    }
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Stroke {
        pub code: u16,
        pub mods: Vec<u16>,
    }
    pub struct ReverseMap(Infallible);

    pub fn compose_locale() -> std::ffi::OsString {
        "C".into()
    }

    impl Keymap {
        pub fn new(_: &Rmlvo, _: &std::ffi::OsStr) -> io::Result<Self> {
            Err(crate::unsupported("XKB"))
        }
        pub fn num_layouts(&self) -> u32 {
            match self.0 {}
        }
        pub fn translator(&self) -> Translator {
            match self.0 {}
        }
        pub fn reverse(&self, _: u32) -> ReverseMap {
            match self.0 {}
        }
    }
    impl Translator {
        pub fn feed(&mut self, _: u16, _: KeyValue) -> Option<KeyOutput> {
            match self.0 {}
        }
        pub fn layout(&self) -> u32 {
            match self.0 {}
        }
        pub fn mask(&self) -> u64 {
            match self.0 {}
        }
        pub fn held_modifiers(&self) -> Vec<u16> {
            match self.0 {}
        }
        pub fn reset(&mut self) {
            match self.0 {}
        }
    }
    impl ReverseMap {
        pub fn strokes(&self, _: char) -> Option<&[Stroke]> {
            match self.0 {}
        }
        pub fn can_type(&self, _: &str) -> bool {
            match self.0 {}
        }
        pub fn steps(&self, _: &str) -> Result<Vec<Step>, char> {
            match self.0 {}
        }
    }
}

pub mod uinput {
    use keyloom_ipc::inputd::Step;
    use std::convert::Infallible;
    use std::io;
    use std::time::Duration;

    pub struct VirtualKeyboard(Infallible);

    impl VirtualKeyboard {
        pub fn new() -> io::Result<Self> {
            Err(crate::unsupported("uinput"))
        }
        pub fn send(&mut self, _: &[Step], _: Duration) -> io::Result<()> {
            match self.0 {}
        }
    }
}

pub mod devices {
    use std::convert::Infallible;
    use std::io;
    use std::path::{Path, PathBuf};

    pub const INPUT_DIR: &str = "/dev/input";

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Change {
        Added(PathBuf),
        Removed(PathBuf),
    }

    pub struct HotPlug(Infallible);

    impl HotPlug {
        pub fn new(_: &Path) -> io::Result<Self> {
            Err(crate::unsupported("evdev hot-plug"))
        }
        pub fn wait(&mut self) -> io::Result<Vec<Change>> {
            match self.0 {}
        }
    }

    pub fn event_nodes(_: &Path) -> io::Result<Vec<PathBuf>> {
        Err(crate::unsupported("evdev"))
    }
}
