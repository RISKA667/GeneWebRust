//! Décodage des fichiers : UTF-8 (avec ou sans BOM), UTF-16 (BOM), ANSEL
//! (norme bibliographique utilisée par de nombreux GEDCOM anciens) et
//! Windows-1252 (« ANSI »).

use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    Utf8,
    Utf16Le,
    Utf16Be,
    Ansel,
    Windows1252,
}

/// Décode `bytes` selon `charset`. Les séquences invalides sont remplacées
/// (U+FFFD) et signalées par le booléen renvoyé.
pub fn decode(bytes: &[u8], charset: Charset) -> (String, bool) {
    match charset {
        Charset::Utf8 => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            match std::str::from_utf8(bytes) {
                Ok(text) => (text.to_string(), false),
                Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
            }
        }
        Charset::Utf16Le | Charset::Utf16Be => {
            let body = bytes.get(2..).unwrap_or_default();
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|c| match charset {
                    Charset::Utf16Le => u16::from_le_bytes([c[0], c[1]]),
                    _ => u16::from_be_bytes([c[0], c[1]]),
                })
                .collect();
            let text = String::from_utf16_lossy(&units);
            let lossy = text.contains('\u{FFFD}');
            (text, lossy)
        }
        Charset::Windows1252 => (bytes.iter().map(|b| cp1252(*b)).collect(), false),
        Charset::Ansel => decode_ansel(bytes),
    }
}

/// Devine le jeu de caractères : BOM, puis déclaration `1 CHAR` d'un
/// GEDCOM, puis validité UTF-8, sinon Windows-1252.
pub fn detect(bytes: &[u8]) -> Charset {
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return Charset::Utf8;
    }
    if bytes.starts_with(b"\xFF\xFE") {
        return Charset::Utf16Le;
    }
    if bytes.starts_with(b"\xFE\xFF") {
        return Charset::Utf16Be;
    }
    // L'en-tête est en ASCII quel que soit l'encodage.
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_uppercase();
    for line in head.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("1 CHAR ") {
            match value.trim() {
                "UTF-8" | "UTF8" | "UNICODE" => return Charset::Utf8,
                "ANSEL" => return Charset::Ansel,
                "ANSI" | "IBMPC" | "IBM WINDOWS" | "WINDOWS-1252" | "CP1252" | "ISO-8859-1" | "LATIN1"
                | "ASCII" => {
                    return if std::str::from_utf8(bytes).is_ok() && value.trim() == "ASCII" {
                        Charset::Utf8
                    } else {
                        Charset::Windows1252
                    }
                }
                _ => {}
            }
        }
    }
    if std::str::from_utf8(bytes).is_ok() {
        Charset::Utf8
    } else {
        Charset::Windows1252
    }
}

fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
        '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

/// Caractères ANSEL autonomes.
fn ansel_spacing(b: u8) -> Option<char> {
    Some(match b {
        0xA1 => 'Ł',
        0xA2 => 'Ø',
        0xA3 => 'Đ',
        0xA4 => 'Þ',
        0xA5 => 'Æ',
        0xA6 => 'Œ',
        0xA7 => 'ʹ',
        0xA8 => '·',
        0xA9 => '♭',
        0xAA => '®',
        0xAB => '±',
        0xAC => 'Ơ',
        0xAD => 'Ư',
        0xAE => 'ʼ',
        0xB0 => 'ʻ',
        0xB1 => 'ł',
        0xB2 => 'ø',
        0xB3 => 'đ',
        0xB4 => 'þ',
        0xB5 => 'æ',
        0xB6 => 'œ',
        0xB7 => 'ʺ',
        0xB8 => 'ı',
        0xB9 => '£',
        0xBA => 'ð',
        0xBC => 'ơ',
        0xBD => 'ư',
        0xC0 => '°',
        0xC1 => 'ℓ',
        0xC2 => '℗',
        0xC3 => '©',
        0xC4 => '♯',
        0xC5 => '¿',
        0xC6 => '¡',
        0xC7 => 'ß',
        0xC8 => '€',
        0xCF => 'ß',
        _ => return None,
    })
}

/// Diacritiques ANSEL (placés avant la lettre qu'ils modifient).
fn ansel_combining(b: u8) -> Option<char> {
    Some(match b {
        0xE0 => '\u{0309}',
        0xE1 => '\u{0300}',
        0xE2 => '\u{0301}',
        0xE3 => '\u{0302}',
        0xE4 => '\u{0303}',
        0xE5 => '\u{0304}',
        0xE6 => '\u{0306}',
        0xE7 => '\u{0307}',
        0xE8 => '\u{0308}',
        0xE9 => '\u{030C}',
        0xEA => '\u{030A}',
        0xEB => '\u{FE20}',
        0xEC => '\u{FE21}',
        0xED => '\u{0315}',
        0xEE => '\u{030B}',
        0xEF => '\u{0310}',
        0xF0 => '\u{0327}',
        0xF1 => '\u{0328}',
        0xF2 => '\u{0323}',
        0xF3 => '\u{0324}',
        0xF4 => '\u{0325}',
        0xF5 => '\u{0333}',
        0xF6 => '\u{0332}',
        0xF7 => '\u{0326}',
        0xF8 => '\u{031C}',
        0xF9 => '\u{032E}',
        0xFA => '\u{FE22}',
        0xFB => '\u{FE23}',
        0xFE => '\u{0313}',
        _ => return None,
    })
}

fn decode_ansel(bytes: &[u8]) -> (String, bool) {
    let mut out = String::with_capacity(bytes.len());
    let mut pending: Vec<char> = Vec::new();
    let mut lossy = false;
    for &b in bytes {
        if b < 0x80 {
            out.push(b as char);
            // Les diacritiques précèdent la lettre en ANSEL, la suivent en
            // Unicode.
            out.extend(pending.drain(..));
        } else if let Some(mark) = ansel_combining(b) {
            pending.push(mark);
        } else if let Some(c) = ansel_spacing(b) {
            out.push(c);
            out.extend(pending.drain(..));
        } else {
            out.push('\u{FFFD}');
            lossy = true;
        }
    }
    out.extend(pending);
    // Forme composée : « e » + accent aigu → « é ».
    (out.nfc().collect(), lossy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansel_accents_francais() {
        // « Hélène Françoise, Noël, côte » en ANSEL.
        let bytes = b"H\xE2el\xE1ene Fran\xF0coise, No\xE8el, c\xE3ote";
        let (text, lossy) = decode(bytes, Charset::Ansel);
        assert_eq!(text, "Hélène Françoise, Noël, côte");
        assert!(!lossy);
    }

    #[test]
    fn ansel_ligatures_et_octet_inconnu() {
        let (text, lossy) = decode(b"\xB6uvre \xA5", Charset::Ansel);
        assert_eq!(text, "œuvre Æ");
        assert!(!lossy);
        let (_, lossy) = decode(b"a\xFFb", Charset::Ansel);
        assert!(lossy);
    }

    #[test]
    fn windows_1252() {
        let (text, _) = decode(b"\xC9milie \x9Cuvre \x80", Charset::Windows1252);
        assert_eq!(text, "Émilie œuvre €");
    }

    #[test]
    fn utf8_avec_bom_et_invalide() {
        assert_eq!(decode("\u{FEFF}Élise".as_bytes(), Charset::Utf8).0, "Élise");
        let (_, lossy) = decode(b"\xC3", Charset::Utf8);
        assert!(lossy);
    }

    #[test]
    fn utf16() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "Zoé".encode_utf16() {
            bytes.extend(u.to_le_bytes());
        }
        assert_eq!(decode(&bytes, Charset::Utf16Le).0, "Zoé");
    }

    #[test]
    fn detection() {
        assert_eq!(detect(b"0 HEAD\n1 CHAR ANSEL\n"), Charset::Ansel);
        assert_eq!(detect(b"0 HEAD\n1 CHAR ANSI\n0 @I1@ INDI\n1 NAME \xC9mile"), Charset::Windows1252);
        assert_eq!(detect("0 HEAD\n1 CHAR UTF-8\n".as_bytes()), Charset::Utf8);
        assert_eq!(detect(b"\xEF\xBB\xBF0 HEAD"), Charset::Utf8);
        assert_eq!(detect(b"fam Martin Louis\n"), Charset::Utf8);
        assert_eq!(detect(b"fam Martin \xC9mile\n"), Charset::Windows1252);
    }
}
