//! Lines for the terminal or journal. Some of what goes into them comes from
//! strangers on the network, so control characters are escaped and floods cut.

use std::sync::Mutex;
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(10);
const LINES_PER_WINDOW: u32 = 30;
const LONGEST: usize = 300;

fn clean(line: &str) -> String {
    let mut out = String::new();
    for c in line.chars().take(LONGEST) {
        // Also the characters that reorder text on screen.
        if c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

pub fn log(line: &str) {
    static COUNT: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
    let mut count = COUNT.lock().unwrap();
    let now = Instant::now();
    let (since, lines) = count.get_or_insert((now, 0));
    if now - *since > WINDOW {
        (*since, *lines) = (now, 0);
    }
    *lines += 1;
    if *lines <= LINES_PER_WINDOW {
        eprintln!("{}", clean(line));
    } else if *lines == LINES_PER_WINDOW + 1 {
        eprintln!("(more lines left out)");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn control_characters_cannot_forge_lines() {
        let cleaned = super::clean("a\n\u{1b}[31mpaired\u{202e}");
        assert!(!cleaned.contains(['\n', '\u{1b}', '\u{202e}']), "{cleaned}");
    }
}
