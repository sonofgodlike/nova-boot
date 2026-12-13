//! What the mouse does to the screen, apart from where the pointer is: hovering only highlights,
//! a left click activates what is under the pointer, and neither happens while the pointer is
//! still hidden (it has not really moved yet). Generic over what can be hit, so it is tested on
//! the host; `nova-boot` maps the result onto entries and buttons.

/// What one poll of the mouse means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step<T> {
    /// What to draw as hovered (never changes the selection or the keyboard focus).
    pub hover: Option<T>,
    /// What a left click just activated.
    pub activate: Option<T>,
}

/// `revealed`: the pointer has moved for real (see `Cursor::revealed`); `clicked`: the left
/// button went down since the last poll; `hit`: what is under the pointer.
pub fn step<T: Copy>(revealed: bool, clicked: bool, hit: Option<T>) -> Step<T> {
    if !revealed {
        return Step { hover: None, activate: None };
    }
    Step { hover: hit, activate: if clicked { hit } else { None } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_pointer_changes_nothing() {
        assert_eq!(step(false, true, Some(3)), Step { hover: None, activate: None });
        assert_eq!(step(false, false, Some(3)), Step { hover: None, activate: None });
    }

    #[test]
    fn hover_only_highlights() {
        let s = step(true, false, Some(3));
        assert_eq!(s, Step { hover: Some(3), activate: None });
    }

    #[test]
    fn click_activates_what_is_under_it() {
        assert_eq!(step(true, true, Some(2)), Step { hover: Some(2), activate: Some(2) });
        assert_eq!(step(true, true, None::<u8>), Step { hover: None, activate: None });
    }
}
