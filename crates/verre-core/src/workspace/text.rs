//! Turning file bytes into text. Old sources, exported tables and logs are often not UTF-8, and
//! drawing them as if they were makes every changed word look the same.

use encoding_rs::{
    Encoding, BIG5, EUC_JP, EUC_KR, GB18030, SHIFT_JIS, UTF_16BE, UTF_16LE, WINDOWS_1252,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Undecodable {
    Binary,
    /// Text by the look of it, in an encoding this does not know.
    Unknown,
}

/// Text and, unless it was UTF-8, the encoding it was in.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Decoded {
    pub text: String,
    pub encoding: Option<&'static Encoding>,
}

impl Decoded {
    pub fn name(&self) -> Option<String> {
        self.encoding.map(|encoding| encoding.name().to_owned())
    }

    /// Whether ASCII in the file is the same bytes as in UTF-8, as Git's own output assumes.
    pub fn ascii(&self) -> bool {
        self.encoding.is_none_or(Encoding::is_ascii_compatible)
    }
}

/// `cut` when `data` may end inside a character because only the start of the file was read.
pub(super) fn decode(data: &[u8], cut: bool) -> Result<Decoded, Undecodable> {
    if let Some((encoding, mark)) = Encoding::for_bom(data) {
        let (text, failed) = read(encoding, &data[mark..], cut);
        if failed || !is_text(text.chars()) {
            return Err(Undecodable::Binary);
        }
        let wide = encoding == UTF_16LE || encoding == UTF_16BE;
        return Ok(Decoded {
            text,
            encoding: wide.then_some(encoding),
        });
    }
    if data.contains(&0) {
        return Err(Undecodable::Binary);
    }
    let valid = match std::str::from_utf8(data) {
        Ok(text) => Some(text),
        Err(error) if cut && error.error_len().is_none() => {
            std::str::from_utf8(&data[..error.valid_up_to()]).ok()
        }
        Err(_) => None,
    };
    if let Some(text) = valid {
        return Ok(Decoded {
            text: text.to_owned(),
            encoding: None,
        });
    }
    let encoding = legacy(data).ok_or(Undecodable::Unknown)?;
    let (text, failed) = read(encoding, data, cut);
    // Control characters no text uses show that the guess was wrong.
    if failed || text.chars().any(|ch| ('\u{80}'..='\u{9f}').contains(&ch)) {
        return Err(Undecodable::Unknown);
    }
    Ok(Decoded {
        text,
        encoding: Some(encoding),
    })
}

/// `data` as `encoding`, for bytes already known to hold it.
pub(super) fn decode_as(encoding: &'static Encoding, data: &[u8]) -> String {
    read(encoding, data, true).0
}

fn read(encoding: &'static Encoding, data: &[u8], cut: bool) -> (String, bool) {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut text = String::with_capacity(
        decoder
            .max_utf8_buffer_length(data.len())
            .unwrap_or(data.len()),
    );
    let (_, _, failed) = decoder.decode_to_string(data, &mut text, !cut);
    (text, failed)
}

fn is_text(mut chars: impl Iterator<Item = char>) -> bool {
    chars.all(|ch| ch >= ' ' || matches!(ch, '\n' | '\r' | '\t' | '\x0c'))
}

/// Guesses the encoding of text that is not UTF-8 from which bytes follow which.
fn legacy(data: &[u8]) -> Option<&'static Encoding> {
    // Two-byte characters by their lead and trail byte, and high bytes that stand alone.
    let mut pairs: Vec<(u8, u8)> = Vec::new();
    let (mut single, mut katakana) = (0, 0);
    let mut at = 0;
    while at < data.len() {
        if data[at] < 0x80 {
            at += 1;
            continue;
        }
        match data.get(at + 1) {
            Some(&trail) if trail >= 0x80 => {
                pairs.push((data[at], trail));
                at += 2;
            }
            _ => {
                single += 1;
                katakana += usize::from(data[at] == 0x83);
                at += 1;
            }
        }
    }
    let share = |test: fn(u8, u8) -> bool| {
        pairs.iter().filter(|(a, b)| test(*a, *b)).count() as f32 / pairs.len().max(1) as f32
    };
    let fits = |encoding: &'static Encoding| !read(encoding, data, true).1;
    let kana = pairs.iter().filter(|(a, _)| matches!(a, 0x82 | 0x83));
    if (kana.count() + katakana) * 3 >= pairs.len() + single && fits(SHIFT_JIS) {
        return Some(SHIFT_JIS);
    }
    // Accented letters among plain ones.
    let plain = data
        .iter()
        .filter(|byte| byte.is_ascii_alphabetic())
        .count();
    if single >= pairs.len() * 2 && plain >= (single + pairs.len()) * 2 {
        return Some(WINDOWS_1252);
    }
    let plane = |a: u8, b: u8| (0xa1..=0xf7).contains(&a) && b >= 0xa1;
    if single == 0 && share(plane) >= 0.95 {
        if share(|a, _| matches!(a, 0xa4 | 0xa5)) >= 0.3 && fits(EUC_JP) {
            return Some(EUC_JP);
        }
        // Hangul syllables all begin in this range, which common Chinese characters leave at once.
        if pairs.len() >= 20 && share(|a, _| (0xb0..=0xc8).contains(&a)) >= 0.95 && fits(EUC_KR) {
            return Some(EUC_KR);
        }
        return fits(GB18030).then_some(GB18030);
    }
    if pairs.len() + single >= 8 && share(plane) >= 0.4 && fits(BIG5) {
        return Some(BIG5);
    }
    if fits(GB18030) {
        return Some(GB18030);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guessed(encoding: &'static Encoding, text: &str) -> Option<Decoded> {
        let (bytes, _, failed) = encoding.encode(text);
        assert!(!failed);
        decode(&bytes, false).ok()
    }

    #[test]
    fn recognises_the_encodings_old_files_use() {
        for (encoding, text) in [
            (GB18030, "张伟,北京\n"),
            (
                GB18030,
                "// 读取客户名单,然后写入数据库\nint main() { return 0; }\n",
            ),
            (WINDOWS_1252, "Größe: für die Straße\nseñor café\n"),
            (
                SHIFT_JIS,
                "これは日本語のテキストです。\nファイルを読み込む\n",
            ),
            (EUC_JP, "これは日本語のテキストです。\nファイルを読み込む\n"),
            (
                EUC_KR,
                "이것은 한국어로 작성된 문서입니다. 파일을 읽어 주십시오.\n",
            ),
            (BIG5, "這是一個繁體中文的檔案,請讀取客戶名單與資料庫設定\n"),
        ] {
            let found = guessed(encoding, text).unwrap();
            assert_eq!(found.text, text, "{}", encoding.name());
            assert_eq!(found.encoding, Some(encoding));
        }
    }

    #[test]
    fn reads_byte_order_marks_and_leaves_binary_alone() {
        let wide: Vec<u8> = [0xff, 0xfe]
            .into_iter()
            .chain("名称,1\n".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let found = decode(&wide, false).unwrap();
        assert_eq!(
            (found.text.as_str(), found.encoding),
            ("名称,1\n", Some(UTF_16LE))
        );
        assert!(!found.ascii());
        let marked = decode(b"\xef\xbb\xbfplain", false).unwrap();
        assert_eq!((marked.text.as_str(), marked.encoding), ("plain", None));
        assert_eq!(decode(b"\x7fELF\0\0", false), Err(Undecodable::Binary));
        assert_eq!(decode("é".as_bytes(), false).unwrap().text, "é");
        assert_eq!(decode(b"ab\xc3", true).unwrap().text, "ab");
    }
}
