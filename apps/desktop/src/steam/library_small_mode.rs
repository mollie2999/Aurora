//! The list of games of Small Mode: the column of the library without the
//! buttons for its pages and without the filter panel.

use super::*;

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {}

impl Library {
    /// In place of the list in `Library::show_small_mode`.
    pub(crate) fn steam_small_mode(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        self.steam.side.small = true;
        let drawn = self.steam_sidebar(ui, t, ctx);
        self.steam.side.small = false;
        drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::library::steam::side::tests::Bench;

    #[test]
    fn the_list_has_no_pages_and_no_filter_button() {
        let mut bench = Bench::new(&[1, 2, 3]);
        let shapes = bench.small(Rect::from_min_max(pos2(1.0, 32.0), pos2(399.0, 799.0)));
        let sunken = Color32::from_rgba_unmultiplied(0x21, 0x21, 0x24, 0x99);
        let fields: Vec<Rect> = shapes.iter().filter(|s| s.1 == sunken).map(|s| s.0).collect();
        // The types at once under the menus, and the search over the whole width.
        assert_eq!(fields[0], Rect::from_min_size(pos2(7.0, 40.0), vec2(314.0, 32.0)));
        assert_eq!(fields[1], Rect::from_min_size(pos2(7.0, 78.0), vec2(386.0, 32.0)));
        assert!(!bench.library.steam.side.small, "the page of the library has them again");
    }
}
