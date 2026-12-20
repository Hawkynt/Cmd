//! The OEM code pages a batch file saved by DOS or a Windows editor is written in (spec §3,
//! phase 0). The tables for bytes 0x80–0xFF are copied exactly from the Unicode Consortium's mapping
//! files `MAPPINGS/VENDORS/MICSFT/PC/CP437.TXT` and `CP850.TXT` (spec §10); below 0x80 every page is
//! ASCII.

/// An OEM code page this interpreter can decode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodePage {
    /// IBM PC, United States: the default.
    Cp437,
    /// Multilingual Latin 1 (Western Europe).
    Cp850,
}

impl CodePage {
    /// The page with this number, if it is one of ours.
    pub fn from_number(n: u32) -> Option<Self> {
        match n {
            437 => Some(Self::Cp437),
            850 => Some(Self::Cp850),
            _ => None,
        }
    }

    /// The page's number, as `CHCP` reports it.
    pub fn number(self) -> u32 {
        match self {
            Self::Cp437 => 437,
            Self::Cp850 => 850,
        }
    }

    fn table(self) -> &'static [char; 128] {
        match self {
            Self::Cp437 => &CP437,
            Self::Cp850 => &CP850,
        }
    }

    /// The character of one byte on this page.
    pub fn char_of(self, byte: u8) -> char {
        if byte < 0x80 { byte as char } else { self.table()[usize::from(byte - 0x80)] }
    }
}

/// Decodes text line by line: a line that is valid UTF-8 is read as UTF-8, any other line byte by
/// byte through `page`. Line endings are kept.
pub fn decode(bytes: &[u8], page: CodePage) -> String {
    let mut text = String::with_capacity(bytes.len());
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        match std::str::from_utf8(line) {
            Ok(s) => text.push_str(s),
            Err(_) => text.extend(line.iter().map(|&b| page.char_of(b))),
        }
    }
    text
}

/// Encodes text for a file or pipe on `page`: ASCII as is, every other character as its byte on the
/// page, `?` where the page has none.
pub fn encode(text: &str, page: CodePage) -> Vec<u8> {
    text.chars()
        .map(|c| match c {
            '\0'..='\x7f' => c as u8,
            _ => page.table().iter().position(|&t| t == c).map_or(b'?', |i| 0x80 + i as u8),
        })
        .collect()
}

/// CP437.TXT, bytes 0x80–0xFF.
const CP437: [char; 128] = [
    '\u{00c7}', '\u{00fc}', '\u{00e9}', '\u{00e2}', '\u{00e4}', '\u{00e0}', '\u{00e5}', '\u{00e7}', '\u{00ea}',
    '\u{00eb}', '\u{00e8}', '\u{00ef}', '\u{00ee}', '\u{00ec}', '\u{00c4}', '\u{00c5}', '\u{00c9}', '\u{00e6}',
    '\u{00c6}', '\u{00f4}', '\u{00f6}', '\u{00f2}', '\u{00fb}', '\u{00f9}', '\u{00ff}', '\u{00d6}', '\u{00dc}',
    '\u{00a2}', '\u{00a3}', '\u{00a5}', '\u{20a7}', '\u{0192}', '\u{00e1}', '\u{00ed}', '\u{00f3}', '\u{00fa}',
    '\u{00f1}', '\u{00d1}', '\u{00aa}', '\u{00ba}', '\u{00bf}', '\u{2310}', '\u{00ac}', '\u{00bd}', '\u{00bc}',
    '\u{00a1}', '\u{00ab}', '\u{00bb}', '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}',
    '\u{2562}', '\u{2556}', '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255d}', '\u{255c}', '\u{255b}',
    '\u{2510}', '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}', '\u{2500}', '\u{253c}', '\u{255e}', '\u{255f}',
    '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256c}', '\u{2567}', '\u{2568}',
    '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256b}', '\u{256a}', '\u{2518}',
    '\u{250c}', '\u{2588}', '\u{2584}', '\u{258c}', '\u{2590}', '\u{2580}', '\u{03b1}', '\u{00df}', '\u{0393}',
    '\u{03c0}', '\u{03a3}', '\u{03c3}', '\u{00b5}', '\u{03c4}', '\u{03a6}', '\u{0398}', '\u{03a9}', '\u{03b4}',
    '\u{221e}', '\u{03c6}', '\u{03b5}', '\u{2229}', '\u{2261}', '\u{00b1}', '\u{2265}', '\u{2264}', '\u{2320}',
    '\u{2321}', '\u{00f7}', '\u{2248}', '\u{00b0}', '\u{2219}', '\u{00b7}', '\u{221a}', '\u{207f}', '\u{00b2}',
    '\u{25a0}', '\u{00a0}',
];

/// CP850.TXT, bytes 0x80–0xFF.
const CP850: [char; 128] = [
    '\u{00c7}', '\u{00fc}', '\u{00e9}', '\u{00e2}', '\u{00e4}', '\u{00e0}', '\u{00e5}', '\u{00e7}', '\u{00ea}',
    '\u{00eb}', '\u{00e8}', '\u{00ef}', '\u{00ee}', '\u{00ec}', '\u{00c4}', '\u{00c5}', '\u{00c9}', '\u{00e6}',
    '\u{00c6}', '\u{00f4}', '\u{00f6}', '\u{00f2}', '\u{00fb}', '\u{00f9}', '\u{00ff}', '\u{00d6}', '\u{00dc}',
    '\u{00f8}', '\u{00a3}', '\u{00d8}', '\u{00d7}', '\u{0192}', '\u{00e1}', '\u{00ed}', '\u{00f3}', '\u{00fa}',
    '\u{00f1}', '\u{00d1}', '\u{00aa}', '\u{00ba}', '\u{00bf}', '\u{00ae}', '\u{00ac}', '\u{00bd}', '\u{00bc}',
    '\u{00a1}', '\u{00ab}', '\u{00bb}', '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{00c1}',
    '\u{00c2}', '\u{00c0}', '\u{00a9}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255d}', '\u{00a2}', '\u{00a5}',
    '\u{2510}', '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}', '\u{2500}', '\u{253c}', '\u{00e3}', '\u{00c3}',
    '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256c}', '\u{00a4}', '\u{00f0}',
    '\u{00d0}', '\u{00ca}', '\u{00cb}', '\u{00c8}', '\u{0131}', '\u{00cd}', '\u{00ce}', '\u{00cf}', '\u{2518}',
    '\u{250c}', '\u{2588}', '\u{2584}', '\u{00a6}', '\u{00cc}', '\u{2580}', '\u{00d3}', '\u{00df}', '\u{00d4}',
    '\u{00d2}', '\u{00f5}', '\u{00d5}', '\u{00b5}', '\u{00fe}', '\u{00de}', '\u{00da}', '\u{00db}', '\u{00d9}',
    '\u{00fd}', '\u{00dd}', '\u{00af}', '\u{00b4}', '\u{00ad}', '\u{00b1}', '\u{2017}', '\u{00be}', '\u{00b6}',
    '\u{00a7}', '\u{00f7}', '\u{00b8}', '\u{00b0}', '\u{00a8}', '\u{00b7}', '\u{00b9}', '\u{00b3}', '\u{00b2}',
    '\u{25a0}', '\u{00a0}',
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_encodes_back_to_the_bytes_it_was_read_from() {
        let bytes: Vec<u8> = (0..=255).collect();
        for page in [CodePage::Cp437, CodePage::Cp850] {
            let text: String = bytes.iter().map(|&b| page.char_of(b)).collect();
            assert_eq!(encode(&text, page), bytes);
        }
        assert_eq!(encode("a€b", CodePage::Cp850), b"a?b");
    }

    #[test]
    fn oem_bytes_decode_by_the_active_page() {
        let cases = [
            (CodePage::Cp850, 0x84, 'ä'),
            (CodePage::Cp850, 0x81, 'ü'),
            (CodePage::Cp850, 0xE1, 'ß'),
            (CodePage::Cp850, 0xD5, 'ı'),
            (CodePage::Cp437, 0xC4, '─'),
            (CodePage::Cp437, 0xDA, '┌'),
            (CodePage::Cp437, 0xD5, '╒'),
        ];
        for (page, byte, ch) in cases {
            assert_eq!(page.char_of(byte), ch, "{page:?} {byte:#x}");
        }
    }

    #[test]
    fn ascii_and_utf8_lines_are_untouched_on_every_page() {
        for page in [CodePage::Cp437, CodePage::Cp850] {
            assert_eq!(decode("echo grün\r\n".as_bytes(), page), "echo grün\r\n");
            let ascii: Vec<u8> = (0..0x80).collect();
            assert_eq!(
                decode(&ascii, page).chars().map(|c| c as u32).collect::<Vec<_>>(),
                (0..0x80).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn only_the_line_that_is_not_utf8_goes_through_the_table() {
        let bytes = b"echo gr\xc3\xbcn\r\necho \x84\r\n";
        assert_eq!(decode(bytes, CodePage::Cp850), "echo grün\r\necho ä\r\n");
    }

    #[test]
    fn numbers_round_trip() {
        for n in [437, 850] {
            assert_eq!(CodePage::from_number(n).map(CodePage::number), Some(n));
        }
        assert_eq!(CodePage::from_number(65001), None);
    }
}
