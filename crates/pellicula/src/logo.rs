//! The logo shown when the program starts asking and above `pellicula -h`.

/// A snail that carries its things in a film reel and is itself a strip of
/// film. The help uses it as it is: clap miscounts the width of text with
/// colour codes.
pub(crate) const LOGO: &str = include_str!("logo.txt");

const REEL: &str = "\x1b[33m";
const EYES: &str = "\x1b[1;97m";
const HOLES: &str = "\x1b[90m";
const BODY: &str = "\x1b[36m";
const PLAIN: &str = "\x1b[0m";

/// Colour of one mark of the picture.
fn colour(row: usize, column: usize, mark: char) -> &'static str {
    match (row, column, mark) {
        (0..=11, 0..=30, _) => REEL,
        (1..=3, _, _) => EYES,
        (_, _, '[' | ']') => HOLES,
        _ => BODY,
    }
}

/// The logo in colour. Print it through `anstream`, which takes the colour
/// out where it is not wanted: in files, pipes and with `NO_COLOR`.
pub(crate) fn coloured() -> String {
    let mut text = String::new();
    for (row, line) in LOGO.lines().enumerate() {
        let mut current = "";
        for (column, mark) in line.chars().enumerate() {
            let wanted = colour(row, column, mark);
            if mark != ' ' && wanted != current {
                text.push_str(wanted);
                current = wanted;
            }
            text.push(mark);
        }
        text.push_str(PLAIN);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_leaves_room_for_the_menu_in_a_small_terminal() {
        assert!(LOGO.lines().count() <= 15);
        assert!(LOGO.lines().all(|line| line.len() < 60));
        assert!(LOGO.chars().all(|c| c == '\n' || c == ' ' || c.is_ascii_punctuation()));
    }

    #[test]
    fn colour_changes_nothing_but_colour() {
        assert_eq!(anstream::adapter::strip_str(&coloured()).to_string(), LOGO);
    }
}
