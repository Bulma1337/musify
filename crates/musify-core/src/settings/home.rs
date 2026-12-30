//! Order and visibility of the home page rows, and which automatic playlists may appear.

use serde::{Deserialize, Serialize};

/// Rows of the home page below the quick-access grid, in the default order.
pub const HOME_SECTION_IDS: [&str; 7] = [
    "autoPlaylists",
    "recentlyPlayed",
    "recentlyAdded",
    "mostPlayed",
    "random",
    "starred",
    "playlists",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeSectionPref {
    pub id: String,
    pub visible: bool,
}

pub fn default_home_sections() -> Vec<HomeSectionPref> {
    normalize_home_sections(&[])
}

/// Keeps the saved order, drops unknown ids and appends sections added in newer versions.
pub fn normalize_home_sections(saved: &[HomeSectionPref]) -> Vec<HomeSectionPref> {
    let mut result: Vec<HomeSectionPref> = Vec::new();
    for entry in saved {
        let known = HOME_SECTION_IDS.contains(&entry.id.as_str());
        if known && !result.iter().any(|s| s.id == entry.id) {
            result.push(entry.clone());
        }
    }
    for id in HOME_SECTION_IDS {
        if !result.iter().any(|s| s.id == id) {
            result.push(HomeSectionPref {
                id: id.to_owned(),
                visible: true,
            });
        }
    }
    result
}

/// Moves a section one step up (`-1`) or down (`1`).
pub fn move_home_section(sections: &mut [HomeSectionPref], id: &str, step: isize) {
    let Some(index) = sections.iter().position(|s| s.id == id) else {
        return;
    };
    if let Some(target) = index
        .checked_add_signed(step)
        .filter(|&t| t < sections.len())
    {
        sections.swap(index, target);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoPlaylistPrefs {
    pub enabled: bool,
    pub heavy_rotation: bool,
    pub rediscovered: bool,
    pub all_time: bool,
    pub top_year: bool,
}

impl Default for AutoPlaylistPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            heavy_rotation: true,
            rediscovered: true,
            all_time: true,
            top_year: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_move_within_the_list() {
        let mut sections = default_home_sections();
        move_home_section(&mut sections, "recentlyPlayed", -1);
        assert_eq!(sections[0].id, "recentlyPlayed");
        move_home_section(&mut sections, "recentlyPlayed", -1);
        assert_eq!(sections[0].id, "recentlyPlayed", "already at the top");
        move_home_section(&mut sections, "playlists", 1);
        assert_eq!(sections[6].id, "playlists", "already at the bottom");
    }
}
