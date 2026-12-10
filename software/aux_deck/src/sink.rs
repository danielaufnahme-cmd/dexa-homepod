//! The only way keys and mouse events leave the app: a small trait, so tests use a recording fake.

pub trait InputSink {
    fn key(&mut self, code: u16, down: bool);
    fn rel(&mut self, dx: i32, dy: i32);
    /// Vertical and horizontal wheel notches (positive = up / right).
    fn wheel(&mut self, v: i32, h: i32);
    fn button(&mut self, code: u16, down: bool);
    /// False when `/dev/uinput` could not be opened: the UI then shows "input not available".
    fn available(&self) -> bool {
        true
    }
}

/// Used when uinput is missing: everything is dropped.
pub struct NullSink;

impl InputSink for NullSink {
    fn key(&mut self, _: u16, _: bool) {}
    fn rel(&mut self, _: i32, _: i32) {}
    fn wheel(&mut self, _: i32, _: i32) {}
    fn button(&mut self, _: u16, _: bool) {}
    fn available(&self) -> bool {
        false
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Debug, Clone, PartialEq)]
    pub enum Ev {
        Key(u16, bool),
        Rel(i32, i32),
        Wheel(i32, i32),
        Button(u16, bool),
    }

    /// Records everything; clone the `log` handle before boxing the sink.
    #[derive(Default)]
    pub struct RecordingSink {
        pub log: Rc<RefCell<Vec<Ev>>>,
    }

    impl InputSink for RecordingSink {
        fn key(&mut self, c: u16, d: bool) {
            self.log.borrow_mut().push(Ev::Key(c, d));
        }
        fn rel(&mut self, x: i32, y: i32) {
            self.log.borrow_mut().push(Ev::Rel(x, y));
        }
        fn wheel(&mut self, v: i32, h: i32) {
            self.log.borrow_mut().push(Ev::Wheel(v, h));
        }
        fn button(&mut self, c: u16, d: bool) {
            self.log.borrow_mut().push(Ev::Button(c, d));
        }
    }
}
