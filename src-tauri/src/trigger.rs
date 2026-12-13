//! The decision "show the menu now?" as a plain state machine, separate from the Windows hooks so it can be
//! tested with a list of events. The hook callbacks only translate raw input into `Ev` and call `Trigger::on`:
//! a few comparisons, no allocation, no lock.

/// Modifier keys the trigger can be built from. Left and right keys are tracked apart so releasing one of
/// two held keys does not count as releasing the modifier.
pub const L_CTRL: u8 = 1;
pub const R_CTRL: u8 = 2;
pub const L_ALT: u8 = 4;
pub const R_ALT: u8 = 8;
pub const L_SHIFT: u8 = 16;
pub const R_SHIFT: u8 = 32;

const CTRL: u8 = L_CTRL | R_CTRL;
const ALT: u8 = L_ALT | R_ALT;
const SHIFT: u8 = L_SHIFT | R_SHIFT;

/// Movement after the button went down that makes it a drag (physical pixels).
pub const DRAG_THRESHOLD: i32 = 8;

/// Which modifier groups must be held, from the `trigger` setting (`ctrl`, `alt`, `shift`, `ctrl+shift`).
pub fn required_groups(setting: &str) -> u8 {
    // One bit per group: 1 = Ctrl, 2 = Alt, 4 = Shift.
    match setting {
        "alt" => 2,
        "shift" => 4,
        "ctrl+shift" => 5,
        _ => 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ev {
    /// Left button went down at a screen position.
    Down(i32, i32),
    /// Left button went up.
    Up,
    Move(i32, i32),
    /// One of the six modifier bits (`L_CTRL`...) changed.
    Key { bit: u8, down: bool },
    Esc,
    /// Tab key or mouse wheel while the menu is visible.
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    None,
    /// Show the menu centred on this point.
    Show(i32, i32),
    /// Hide it now (Esc, or the cursor went too far).
    Hide,
    /// The button was released while the menu was visible: the target decides whether a drop is coming.
    Release(i32, i32),
    /// Switch Convert / Edit.
    Mode,
}

#[derive(Clone, Copy, Debug)]
pub struct Trigger {
    pub held: u8,
    pub groups: u8,
    pub left: bool,
    origin: (i32, i32),
    last: (i32, i32),
    moved: bool,
    /// Menu is visible.
    pub shown: bool,
    center: (i32, i32),
    /// Esc, a distant cursor or a hidden menu keep it away until the button goes up.
    suppressed: bool,
    /// Distance from the menu centre after which it hides (physical pixels).
    pub radius: i32,
}

impl Trigger {
    pub const fn new() -> Self {
        Self { held: 0, groups: 1, left: false, origin: (0, 0), last: (0, 0), moved: false, shown: false, center: (0, 0), suppressed: false, radius: 250 }
    }

    /// Whether the held keys satisfy the setting.
    pub fn trigger_held(&self) -> bool {
        let ok = |on: bool, mask: u8| !on || self.held & mask != 0;
        ok(self.groups & 1 != 0, CTRL) && ok(self.groups & 2 != 0, ALT) && ok(self.groups & 4 != 0, SHIFT)
    }

    fn dist(a: (i32, i32), b: (i32, i32)) -> i32 {
        let (dx, dy) = ((a.0 - b.0) as f64, (a.1 - b.1) as f64);
        (dx * dx + dy * dy).sqrt() as i32
    }

    /// Menu may be shown now.
    fn ready(&self) -> bool {
        self.left && self.moved && !self.shown && !self.suppressed && self.trigger_held()
    }

    fn show(&mut self, at: (i32, i32)) -> Act {
        self.shown = true;
        self.center = at;
        Act::Show(at.0, at.1)
    }

    /// The app decided not to show the menu (full-screen window in front, excluded program): forget it until the button goes up.
    pub fn refuse(&mut self) {
        self.shown = false;
        self.suppressed = true;
    }

    pub fn on(&mut self, ev: Ev) -> Act {
        match ev {
            Ev::Down(x, y) => {
                self.left = true;
                self.origin = (x, y);
                self.last = (x, y);
                self.moved = false;
                self.suppressed = false;
                Act::None
            }
            Ev::Move(x, y) => {
                self.last = (x, y);
                if !self.left {
                    return Act::None;
                }
                if !self.moved && Self::dist(self.origin, (x, y)) > DRAG_THRESHOLD {
                    self.moved = true;
                }
                if self.ready() {
                    return self.show((x, y));
                }
                if self.shown && Self::dist(self.center, (x, y)) > self.radius {
                    self.shown = false;
                    self.suppressed = true;
                    return Act::Hide;
                }
                Act::None
            }
            Ev::Key { bit, down } => {
                if down {
                    self.held |= bit;
                } else {
                    self.held &= !bit;
                }
                // The key may come after the drag has begun.
                if down && self.ready() {
                    let at = self.last;
                    return self.show(at);
                }
                Act::None
            }
            Ev::Esc => {
                if self.shown {
                    self.shown = false;
                    self.suppressed = true;
                    Act::Hide
                } else {
                    if self.left {
                        self.suppressed = true;
                    }
                    Act::None
                }
            }
            Ev::Up => {
                let was = self.shown;
                self.left = false;
                self.moved = false;
                self.shown = false;
                self.suppressed = false;
                if was { Act::Release(self.last.0, self.last.1) } else { Act::None }
            }
            Ev::Toggle => {
                if self.shown { Act::Mode } else { Act::None }
            }
        }
    }
}

impl Default for Trigger {
    fn default() -> Self {
        Self::new()
    }
}
