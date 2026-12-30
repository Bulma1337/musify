//! Colors derived from a genre name (stable hue from a string hash), so a genre keeps its color
//! across sessions. Colors are `0xRRGGBB`.

use crate::color::hsl_to_hex;

fn hue(name: &str) -> u32 {
    name.chars().fold(0u32, |hash, c| {
        hash.wrapping_mul(31).wrapping_add(u32::from(c))
    }) % 360
}

/// The tile in the genre grid of the search page: `hsl(hue 52% 34%)`.
pub fn genre_color(name: &str) -> u32 {
    hsl_to_hex(f64::from(hue(name)), 0.52, 0.34)
}

/// The colors of a genre page's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenrePageColors {
    /// `hsl(hue 55% 38%)`
    pub base: u32,
    /// `hsl(hue 55% 22%)`
    pub dark: u32,
}

/// Unlike the grid tile, the page ignores the case of the name.
pub fn genre_page_colors(name: &str) -> GenrePageColors {
    let hue = f64::from(hue(&name.to_lowercase()));
    GenrePageColors {
        base: hsl_to_hex(hue, 0.55, 0.38),
        dark: hsl_to_hex(hue, 0.55, 0.22),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_the_code_points_of_the_name() {
        assert_eq!(hue(""), 0);
        assert_eq!(hue("a"), 97);
        // 97 * 31 + 98 = 3105
        assert_eq!(hue("ab"), 225);
        // Long names wrap around like the 32-bit hash of the web app.
        assert!(hue(&"Progressive Rock ".repeat(20)) < 360);
        assert_eq!(genre_color("a"), hsl_to_hex(97.0, 0.52, 0.34));
    }

    #[test]
    fn derives_a_stable_color_from_the_name() {
        assert_eq!(genre_page_colors("Jazz"), genre_page_colors("jazz"));
        assert_ne!(genre_page_colors("Jazz"), genre_page_colors("Metal"));
        assert_eq!(genre_color("Jazz"), genre_color("Jazz"));
    }
}
