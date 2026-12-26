//! Real song names for the website's screenshots, used when `SPOWIFY_SHOWCASE` is set.
//!
//! Pictures, lyrics and counts stay made up.

use std::sync::LazyLock;

/// Returns whether the mock shows real names.
pub fn on() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("SPOWIFY_SHOWCASE").is_some());
    *ON
}

pub const ARTISTS: [&str; 5] = [
    "The Chainsmokers",
    "Phoebe Bridgers",
    "Lorde",
    "Noah Kahan",
    "Sufjan Stevens",
];

pub const MIXES: [&str; 8] = [
    "Late night drives",
    "Sunday mornings",
    "Walking home",
    "Rainy bus rides",
    "Summer evenings",
    "Songs to sing along to",
    "Loud again",
    "Desk hours",
];

/// Album names and years. Album `i` is by artist `i % 5`.
pub const ALBUMS: [(&str, u32); 15] = [
    ("Collage", 2016),
    ("Punisher", 2020),
    ("Melodrama", 2017),
    ("Stick Season", 2022),
    ("Call Me by Your Name", 2017),
    ("Memories...Do Not Open", 2017),
    ("Stranger in the Alps", 2017),
    ("Pure Heroine", 2013),
    ("Busyhead", 2019),
    ("Carrie & Lowell", 2015),
    ("Sick Boy", 2018),
    ("Copycat Killer", 2020),
    ("Solar Power", 2021),
    ("I Was / I Am", 2021),
    ("Illinois", 2005),
];

/// Song titles with their album's number, taking the artists in turn.
pub const SONGS: [(&str, u32); 50] = [
    ("Closer", 0),
    ("Motion Sickness", 6),
    ("Ribs", 7),
    ("Stick Season", 3),
    ("Mystery of Love", 4),
    ("Don't Let Me Down", 0),
    ("Kyoto", 1),
    ("Royals", 7),
    ("Northern Attitude", 3),
    ("Visions of Gideon", 4),
    ("Paris", 5),
    ("Scott Street", 6),
    ("Green Light", 2),
    ("She Calls Me Back", 3),
    ("Futile Devices (Doveman Remix)", 4),
    ("Something Just Like This", 5),
    ("Garden Song", 1),
    ("Solar Power", 12),
    ("All My Love", 3),
    ("Should Have Known Better", 9),
    ("All We Know", 0),
    ("I Know the End", 1),
    ("Supercut", 2),
    ("Orange Juice", 3),
    ("Fourth of July", 9),
    ("Setting Fire", 0),
    ("Moon Song", 1),
    ("Liability", 2),
    ("Dial Drunk", 3),
    ("Death with Dignity", 9),
    ("Bloodstream", 5),
    ("Funeral", 6),
    ("Team", 7),
    ("Homesick", 3),
    ("The Only Thing", 9),
    ("The One", 5),
    ("Savior Complex", 1),
    ("Perfect Places", 2),
    ("False Confidence", 8),
    ("Chicago", 14),
    ("Sick Boy", 10),
    ("Chinese Satellite", 1),
    ("Tennis Court", 7),
    ("Mess", 8),
    ("Casimir Pulaski Day", 14),
    ("This Feeling", 10),
    ("Smoke Signals", 6),
    ("Mood Ring", 12),
    ("Godlight", 13),
    ("John Wayne Gacy, Jr.", 14),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_song_is_on_an_album_by_its_artist() {
        for (number, (title, album)) in SONGS.iter().enumerate() {
            let artists = ARTISTS.len();
            assert_eq!(*album as usize % artists, number % artists, "{title}");
            assert!((*album as usize) < ALBUMS.len(), "{title}");
        }
    }
}
