use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Motion {
    pub fade: Duration,
    /// A floating bar rising into place.
    pub rise: Duration,
}

pub(super) fn motion() -> Motion {
    Motion {
        fade: Duration::from_millis(80),
        rise: Duration::from_millis(160),
    }
}
