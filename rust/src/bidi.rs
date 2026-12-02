use arabic::{Direction, reshape};
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

pub fn display(logical: &str, rtl: bool) -> String {
    if !has_rtl(logical) {
        return logical.to_owned();
    }

    // egui draws glyphs in input order. Shape logical text first, then give it visual runs.
    let shaped = reshape(logical, Direction::Logical);
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let mut visual = String::with_capacity(shaped.len());
    for (index, line) in shaped.split('\n').enumerate() {
        if index != 0 {
            visual.push('\n');
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        let bidi = BidiInfo::new(line, Some(base));
        for paragraph in &bidi.paragraphs {
            let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
            for run in runs {
                let is_rtl = levels[run.start].is_rtl();
                let text = &line[run];
                if is_rtl {
                    for cluster in text.graphemes(true).rev() {
                        visual.extend(cluster.chars().filter(|ch| visible(*ch)).map(mirror));
                    }
                } else {
                    visual.extend(text.chars().filter(|ch| visible(*ch)));
                }
            }
        }
    }
    visual
}

pub fn wrap_display(
    logical: &str,
    rtl: bool,
    width: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> String {
    if !has_rtl(logical) || width <= 0.0 || !width.is_finite() {
        return display(logical, rtl);
    }

    let mut lines = Vec::new();
    for line in logical.split('\n') {
        let unwrapped = display(line, rtl);
        if measure(&unwrapped) <= width {
            lines.push(unwrapped);
            continue;
        }

        let mut pending = String::new();
        let mut visible = String::new();
        for segment in line.trim_end().split_inclusive(char::is_whitespace) {
            let previous = pending.len();
            pending.push_str(segment);
            let candidate = display(pending.trim_end(), rtl);
            if previous > 0 && measure(&candidate) > width {
                lines.push(visible);
                pending = segment.trim_start().to_owned();
                visible = display(pending.trim_end(), rtl);
            } else {
                visible = candidate;
            }
        }
        lines.push(visible);
    }
    lines.join("\n")
}

fn has_rtl(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            bidi_class(ch),
            BidiClass::R | BidiClass::AL | BidiClass::AN | BidiClass::RLI | BidiClass::RLE
        )
    })
}

fn visible(ch: char) -> bool {
    !matches!(
        ch,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

fn mirror(ch: char) -> char {
    match ch {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        _ => ch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_uses_joined_glyphs_in_display_order() {
        assert_eq!(display("السلام عليكم", true), "ﻢﻜﻴﻠﻋ ﻡﻼﺴﻟﺍ");
    }

    #[test]
    fn embedded_acronyms_numbers_and_parentheses_keep_their_direction() {
        let visual = display("النظام (EPSG:4326)\nالحجم 256 × 512", true);
        assert!(visual.lines().next().unwrap().starts_with("(EPSG:4326)"));
        let size = visual.lines().nth(1).unwrap();
        assert!(size.contains("256") && size.contains("512"));
    }

    #[test]
    fn file_paths_keep_their_order_in_an_arabic_interface() {
        let path = r"D:\geo tiles\測試 2.tiff";
        assert_eq!(display(path, true), path);
    }

    #[test]
    fn wrap_starts_with_the_logically_first_arabic_words() {
        let actual = wrap_display("مرحبا بالعالم\nصف آخر", true, 7.0, |line| {
            line.chars().count() as f32
        });
        let expected = ["مرحبا", "بالعالم", "صف آخر"].map(|line| display(line, true));
        assert_eq!(actual.lines().collect::<Vec<_>>(), expected);
    }
}
