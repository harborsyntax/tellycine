//! What to call a channel's sound tracks.

use stream::ts::{Codec, Track};

/// Languages by the codes channels use for them: ISO 639-2, where some have two.
const NAMES: &[(&str, &str)] = &[
    ("ara", "Arabic"),
    ("baq eus", "Basque"),
    ("ben", "Bengali"),
    ("bos", "Bosnian"),
    ("bul", "Bulgarian"),
    ("cat", "Catalan"),
    ("chi zho", "Chinese"),
    ("cze ces", "Czech"),
    ("dan", "Danish"),
    ("dut nld", "Dutch"),
    ("eng", "English"),
    ("est", "Estonian"),
    ("fin", "Finnish"),
    ("fre fra", "French"),
    ("ger deu", "German"),
    ("gla", "Scottish Gaelic"),
    ("gle", "Irish"),
    ("glg", "Galician"),
    ("gre ell", "Greek"),
    ("heb", "Hebrew"),
    ("hin", "Hindi"),
    ("hrv scr", "Croatian"),
    ("hun", "Hungarian"),
    ("ice isl", "Icelandic"),
    ("ind", "Indonesian"),
    ("ita", "Italian"),
    ("jpn", "Japanese"),
    ("kor", "Korean"),
    ("kur", "Kurdish"),
    ("lav", "Latvian"),
    ("lit", "Lithuanian"),
    ("mac mkd", "Macedonian"),
    ("may msa", "Malay"),
    ("nor nob nno", "Norwegian"),
    ("pan", "Punjabi"),
    ("per fas", "Persian"),
    ("pol", "Polish"),
    ("por", "Portuguese"),
    ("rum ron", "Romanian"),
    ("rus", "Russian"),
    ("alb sqi", "Albanian"),
    ("slo slk", "Slovak"),
    ("slv", "Slovenian"),
    ("spa", "Spanish"),
    ("srp scc", "Serbian"),
    ("swe", "Swedish"),
    ("tam", "Tamil"),
    ("tha", "Thai"),
    ("tur", "Turkish"),
    ("ukr", "Ukrainian"),
    ("urd", "Urdu"),
    ("vie", "Vietnamese"),
    ("wel cym", "Welsh"),
    // What broadcasters put for the sound a programme was made with.
    ("qaa mul", "Original"),
];

fn language(code: &str) -> Option<&'static str> {
    NAMES.iter().find(|(codes, _)| codes.split(' ').any(|c| c == code)).map(|(_, name)| *name)
}

/// A name for each track, all different.
pub fn names(tracks: &[Track]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (i, track) in tracks.iter().enumerate() {
        let mut words = vec![match track.language.as_deref() {
            Some("nar") => "English".to_owned(),
            Some(code) => language(code).map_or_else(|| format!("Track {}", i + 1), str::to_owned),
            None => format!("Track {}", i + 1),
        }];
        if track.described {
            words.push("audio description".into());
        }
        if matches!(track.codec, Codec::Ac3 | Codec::Eac3) {
            words.push("Dolby".into());
        }
        let name = words.join("  ·  ");
        let numbered = (2..).map(|n| format!("{name} ({n})"));
        names.extend(std::iter::once(name.clone()).chain(numbered).find(|name| !names.contains(name)));
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_are_named_apart() {
        let track = |language: Option<&str>, codec, described| Track {
            pid: 0,
            codec,
            language: language.map(str::to_owned),
            described,
        };
        let tracks = [
            track(Some("eng"), Codec::Aac, false),
            track(Some("eng"), Codec::Ac3, false),
            track(Some("nar"), Codec::Aac, true),
            track(Some("deu"), Codec::Aac, false),
            track(Some("ger"), Codec::Aac, false),
            track(Some("und"), Codec::Aac, false),
            track(None, Codec::Aac, false),
        ];
        let expected = [
            "English",
            "English  ·  Dolby",
            "English  ·  audio description",
            "German",
            "German (2)",
            "Track 6",
            "Track 7",
        ];
        assert_eq!(names(&tracks), expected);
    }
}
