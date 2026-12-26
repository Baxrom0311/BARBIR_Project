//! How receipt text reaches the printer. Cheap thermal printers are ASCII-only unless a code page is
//! selected, so there are two modes: `translit` (Cyrillic -> Latin, works on every printer) and
//! `cp866` (real Cyrillic via ESC t 17, needs a printer that has the PC866 table).
use std::cell::Cell;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextEnc {
    #[default]
    Translit,
    Cp866,
}

impl TextEnc {
    pub fn from_setting(v: &str) -> Self {
        if v.trim() == "cp866" { Self::Cp866 } else { Self::Translit }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Self::Translit => "translit",
            Self::Cp866 => "cp866",
        }
    }

    /// Printer init bytes for this mode (selects the code page when needed).
    pub fn init_bytes(self) -> &'static [u8] {
        match self {
            Self::Translit => &[],
            Self::Cp866 => &[0x1B, 0x74, 0x11], // ESC t 17 = PC866 (Cyrillic #2)
        }
    }
}

thread_local! {
    static ACTIVE: Cell<TextEnc> = const { Cell::new(TextEnc::Translit) };
}

/// Sets the encoding used by `fold`/`encode` on this thread until dropped. The ESC/POS builders are
/// synchronous, so this avoids threading an extra argument through every line helper.
pub struct EncGuard(TextEnc);

impl EncGuard {
    pub fn set(enc: TextEnc) -> Self {
        Self(ACTIVE.with(|a| a.replace(enc)))
    }
}

impl Drop for EncGuard {
    fn drop(&mut self) {
        ACTIVE.with(|a| a.set(self.0));
    }
}

fn translit(c: char) -> Option<&'static str> {
    Some(match c {
        'А' => "A", 'Б' => "B", 'В' => "V", 'Г' => "G", 'Д' => "D", 'Е' | 'Э' => "E", 'Ё' => "Yo", 'Ж' => "J",
        'З' => "Z", 'И' => "I", 'Й' => "Y", 'К' => "K", 'Л' => "L", 'М' => "M", 'Н' => "N", 'О' => "O",
        'П' => "P", 'Р' => "R", 'С' => "S", 'Т' => "T", 'У' => "U", 'Ф' => "F", 'Х' => "X", 'Ц' => "Ts",
        'Ч' => "Ch", 'Ш' => "Sh", 'Щ' => "Sh", 'Ъ' | 'ъ' => "'", 'Ы' => "I", 'Ь' | 'ь' => "", 'Ю' => "Yu", 'Я' => "Ya",
        'Ў' => "O'", 'Қ' => "Q", 'Ғ' => "G'", 'Ҳ' => "H",
        'а' => "a", 'б' => "b", 'в' => "v", 'г' => "g", 'д' => "d", 'е' | 'э' => "e", 'ё' => "yo", 'ж' => "j",
        'з' => "z", 'и' => "i", 'й' => "y", 'к' => "k", 'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o",
        'п' => "p", 'р' => "r", 'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "x", 'ц' => "ts",
        'ч' => "ch", 'ш' => "sh", 'щ' => "sh", 'ы' => "i", 'ю' => "yu", 'я' => "ya",
        'ў' => "o'", 'қ' => "q", 'ғ' => "g'", 'ҳ' => "h",
        _ => return None,
    })
}

/// Characters PC866 can print (Russian block + Belarusian short U).
fn in_cp866(c: char) -> bool {
    matches!(c, 'А'..='я' | 'Ё' | 'ё' | 'Ў' | 'ў')
}

fn cp866_byte(c: char) -> u8 {
    match c {
        'А'..='п' => 0x80 + (c as u32 - 'А' as u32) as u8,
        'р'..='я' => 0xE0 + (c as u32 - 'р' as u32) as u8,
        'Ё' => 0xF0,
        'ё' => 0xF1,
        'Ў' => 0xF6,
        'ў' => 0xF7,
        _ => b'?',
    }
}

/// Normalizes text for the active mode: unicode quotes -> ASCII, unsupported letters transliterated
/// or blanked. In `cp866` mode the result may still contain Cyrillic (one char = one printed byte).
pub fn fold(s: &str) -> String {
    let enc = ACTIVE.with(|a| a.get());
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '‘' | '’' | 'ʼ' | '`' => out.push('\''),
            '—' | '–' => out.push('-'),
            // Control bytes (ESC, GS, CR/LF, ...) in names or marking codes would be executed by the
            // printer as commands (cut, drawer kick, code page switch): print them as a space.
            c if c.is_ascii_control() => out.push(' '),
            c if c.is_ascii() => out.push(c),
            c if enc == TextEnc::Cp866 && in_cp866(c) => out.push(c),
            c => match translit(c) {
                Some(t) => out.push_str(t),
                None => out.push(' '),
            },
        }
    }
    out
}

/// Bytes for one folded line in the active mode.
pub fn encode(s: &str) -> Vec<u8> {
    fold(s).chars().map(|c| if c.is_ascii() { c as u8 } else { cp866_byte(c) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_bytes_never_reach_the_printer() {
        let _g = EncGuard::set(TextEnc::Translit);
        let bytes = encode("A\x1bp\x00\x19\u{fa}B\x1d01C\r\nD\x7f");
        assert!(bytes.iter().all(|b| *b >= 0x20 && *b != 0x7f), "{bytes:?}");
    }

    #[test]
    fn translit_mode_makes_ascii_only() {
        let _g = EncGuard::set(TextEnc::Translit);
        assert_eq!(fold("Кока-Кола Ўзбекистон қанд"), "Koka-Kola O'zbekiston qand");
        assert!(encode("Молоко ҳафта").iter().all(|b| b.is_ascii()));
        assert_eq!(fold("it’s — ok"), "it's - ok");
    }

    #[test]
    fn cp866_mode_keeps_russian_and_translits_uzbek_extras() {
        let _g = EncGuard::set(TextEnc::Cp866);
        assert_eq!(encode("АБВ абв яЁё"), vec![0x80, 0x81, 0x82, b' ', 0xA0, 0xA1, 0xA2, b' ', 0xEF, 0xF0, 0xF1]);
        assert_eq!(fold("қанд"), "qанд"); // қ has no PC866 glyph -> Latin, rest stays Cyrillic
        assert_eq!(encode("ш")[0], 0xE8);
    }

    #[test]
    fn guard_restores_previous_mode() {
        let _a = EncGuard::set(TextEnc::Cp866);
        {
            let _b = EncGuard::set(TextEnc::Translit);
            assert_eq!(fold("я"), "ya");
        }
        assert_eq!(fold("я"), "я");
    }
}
