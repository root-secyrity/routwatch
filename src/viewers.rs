//! The state of the windows that open over a tab from the `:` key: the
//! command menu, and the lists it opens. Pure state: the screen draws it and
//! the key handlers move it.

/// The `:` menu while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuState {
    /// The selected row, counted over the rows the menu lists.
    pub sel: usize,
    /// The rows listed when the menu opened: the window keeps the size they
    /// asked for until it closes.
    pub rows_at_open: usize,
}

impl MenuState {
    /// Move the selection by `delta` rows within `rows`.
    pub fn step(&mut self, delta: isize, rows: usize) {
        let last = rows.saturating_sub(1);
        self.sel = self.sel.saturating_add_signed(delta).min(last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_selection_stays_on_its_rows() {
        let mut m = MenuState::default();
        m.step(-1, 3);
        assert_eq!(m.sel, 0);
        m.step(5, 3);
        assert_eq!(m.sel, 2);
        m.step(1, 0);
        assert_eq!(m.sel, 0);
    }
}
