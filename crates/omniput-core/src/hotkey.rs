//! Ctrl+Alt+1 = this computer, Ctrl+Alt+2..9 = paired computers in order.
//! Either Ctrl and either Alt count; other modifiers don't matter.

use crate::Target;
use crate::keymap::Usage;

const CTRL: u8 = 0x01 | 0x10;
const ALT: u8 = 0x04 | 0x40;

/// The target a key press selects, if it is a hotkey for this computer or a
/// paired one. `mods` is the modifier byte of the keys physically held;
/// `paired` is how many computers are paired. A digit beyond the paired
/// computers is not a hotkey and is typed as usual.
pub fn detect(pressed: Usage, mods: u8, paired: u8) -> Option<Target> {
    if mods & CTRL == 0 || mods & ALT == 0 {
        return None;
    }
    let n = pressed.0.checked_sub(Usage::DIGIT_1.0)?; // 0 for the digit 1
    match n {
        0 => Some(Target::Here),
        1..=8 if n <= paired => Some(Target::Remote(n)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: u8 = 0x01 | 0x04; // left Ctrl + left Alt

    #[test]
    fn digits() {
        assert_eq!(detect(Usage::digit(1), L, 0), Some(Target::Here));
        assert_eq!(detect(Usage::digit(2), L, 1), Some(Target::Remote(1)));
        assert_eq!(detect(Usage::digit(9), L, 8), Some(Target::Remote(8)));
    }

    #[test]
    fn only_paired_computers() {
        assert_eq!(detect(Usage::digit(3), L, 1), None);
        assert_eq!(detect(Usage(0x27), L, 8), None); // digit 0
        assert_eq!(detect(Usage::A, L, 8), None);
    }

    #[test]
    fn needs_ctrl_and_alt_from_either_side() {
        assert_eq!(detect(Usage::digit(2), 0x01, 1), None);
        assert_eq!(detect(Usage::digit(2), 0x04, 1), None);
        assert_eq!(
            detect(Usage::digit(2), 0x10 | 0x40, 1),
            Some(Target::Remote(1))
        );
        assert_eq!(
            detect(Usage::digit(2), 0x01 | 0x40, 1),
            Some(Target::Remote(1))
        );
        assert_eq!(
            detect(Usage::digit(2), L | 0x02, 1),
            Some(Target::Remote(1))
        );
    }
}
