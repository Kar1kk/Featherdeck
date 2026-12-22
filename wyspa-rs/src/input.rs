//! Pole tekstowe rysowane samodzielnie (okna warstwowe nie pokazują kontrolek Windows): tekst, kursor, klawisze.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Default)]
pub struct Field {
    pub text: String,
    /// Miejsce kursora w bajtach, zawsze na granicy znaku.
    caret: usize,
    pub multiline: bool,
    pub max: usize,
    /// Pierwsza połowa znaku spoza BMP (emoji), WM_CHAR podaje je po kolei.
    high: Option<u16>,
}

#[derive(PartialEq, Debug)]
pub enum Key {
    Ignored,
    Changed,
    Submit,
}

impl Field {
    pub fn new(max: usize, multiline: bool) -> Self {
        Self { max, multiline, ..Default::default() }
    }

    pub fn take(&mut self) -> String {
        self.caret = 0;
        std::mem::take(&mut self.text)
    }

    /// Kursor jako numer znaku UTF-16 (tak liczy DirectWrite).
    pub fn caret16(&self) -> u32 {
        self.text[..self.caret].encode_utf16().count() as u32
    }

    pub fn set_caret16(&mut self, at: u32) {
        let mut n = 0;
        self.caret = self.text.char_indices().find(|(_, c)| {
            let here = n >= at;
            n += c.len_utf16() as u32;
            here
        }).map_or(self.text.len(), |(i, _)| i);
    }

    pub fn insert(&mut self, s: &str) {
        let room = self.max.saturating_sub(self.text.chars().count());
        let s: String = s
            .replace("\r\n", "\n")
            .chars()
            .map(|c| if c == '\n' && !self.multiline || c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control() || *c == '\n')
            .take(room)
            .collect();
        self.text.insert_str(self.caret, &s);
        self.caret += s.len();
    }

    /// WM_CHAR. Enter wysyła, a Shift+Enter w polu wielowierszowym łamie linijkę.
    pub fn char(&mut self, unit: u32, shift: bool) -> Key {
        let unit = unit as u16;
        match unit {
            0x0D if self.multiline && shift => self.insert("\n"),
            0x0D => return Key::Submit,
            0x08 => {
                let from = self.prev();
                self.cut(from, self.caret);
            }
            0x7F => {
                let from = self.word_left(); // Ctrl+Backspace
                self.cut(from, self.caret);
            }
            0..0x20 => return Key::Ignored,
            0xD800..0xDC00 => {
                self.high = Some(unit);
                return Key::Ignored;
            }
            _ => {
                let units = self.high.take().into_iter().chain([unit]).collect::<Vec<_>>();
                self.insert(&String::from_utf16(&units).unwrap_or_default());
            }
        }
        Key::Changed
    }

    /// WM_KEYDOWN dla klawiszy, które nie dają WM_CHAR. Strzałki w górę i w dół obsługuje okno, bo zna układ linijek.
    pub fn key(&mut self, vk: u32, ctrl: bool) -> Key {
        match VIRTUAL_KEY(vk as u16) {
            VK_LEFT if ctrl => self.caret = self.word_left(),
            VK_LEFT => self.caret = self.prev(),
            VK_RIGHT if ctrl => self.caret = self.word_right(),
            VK_RIGHT => self.caret = self.next(),
            VK_HOME => self.caret = self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1),
            VK_END => self.caret = self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i),
            VK_DELETE => {
                let to = if ctrl { self.word_right() } else { self.next() };
                self.cut(self.caret, to);
            }
            _ => return Key::Ignored,
        }
        Key::Changed
    }

    fn cut(&mut self, from: usize, to: usize) {
        self.text.replace_range(from..to, "");
        self.caret = from;
    }

    fn prev(&self) -> usize {
        self.text[..self.caret].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    fn word_left(&self) -> usize {
        let head = self.text[..self.caret].trim_end();
        head.rfind(char::is_whitespace).map_or(0, |i| i + head[i..].chars().next().map_or(0, char::len_utf8))
    }

    fn word_right(&self) -> usize {
        let tail = &self.text[self.caret..];
        let word = tail.find(char::is_whitespace).unwrap_or(tail.len());
        let gap = tail[word..].find(|c: char| !c.is_whitespace()).unwrap_or(tail.len() - word);
        self.caret + word + gap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(f: &mut Field, s: &str) {
        for u in s.encode_utf16() {
            f.char(u as u32, false);
        }
    }

    #[test]
    fn pisanie_i_kasowanie() {
        let mut f = Field::new(40, false);
        typed(&mut f, "zażółć 🦀 gęś");
        assert_eq!(f.text, "zażółć 🦀 gęś");
        f.char(0x7F, false);
        assert_eq!(f.text, "zażółć 🦀 ");
        f.char(8, false);
        f.char(8, false);
        assert_eq!(f.text, "zażółć ", "emoji znika w całości");
        f.key(VK_HOME.0 as u32, false);
        f.key(VK_DELETE.0 as u32, false);
        typed(&mut f, "Z");
        assert_eq!((f.text.as_str(), f.caret16()), ("Zażółć ", 1));
        assert_eq!(f.char(13, false), Key::Submit);
        assert_eq!(f.take(), "Zażółć ");
        typed(&mut f, "a"); // kursor po opróżnieniu wraca na początek
        assert_eq!(f.text, "a");
    }

    #[test]
    fn limit_linijki_i_kursor() {
        let mut f = Field::new(5, false);
        f.insert("a\r\nb\tcdefg");
        assert_eq!(f.text, "a b c", "jedna linijka, najwyżej pięć znaków");
        let mut f = Field::new(99, true);
        f.insert("raz dwa");
        assert_eq!(f.char(13, true), Key::Changed);
        f.insert("trzy");
        assert_eq!(f.text, "raz dwa\ntrzy");
        f.key(VK_HOME.0 as u32, false);
        assert_eq!(f.caret16(), 8, "początek linijki, nie całego tekstu");
        f.key(VK_LEFT.0 as u32, true);
        assert_eq!(f.caret16(), 4);
        f.key(VK_RIGHT.0 as u32, true);
        assert_eq!(f.caret16(), 8);
        f.set_caret16(3);
        assert_eq!(f.caret16(), 3);
        f.set_caret16(99);
        assert_eq!(f.caret16(), 12);
    }
}
