mod japanese;
mod mecab;
mod pinyin;

use std::path::PathBuf;
use std::sync::LazyLock;

use any_ascii::any_ascii;
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;

use crate::state::Line;
use crate::text::{self, is_word};
use crate::{clock, config};
use japanese::Japanese;

const NO_SPACE_AFTER: &str = "([\"'";
const NO_SPACE_BEFORE: &str = ")]\"'.,!?~";

const LATIN: [(u32, u32); 39] = [
    (0x41, 0x5a),
    (0x61, 0x7a),
    (0xc0, 0xd6),
    (0xd8, 0xf6),
    (0xf8, 0x2af),
    (0x363, 0x36f),
    (0x1abf, 0x1ac0),
    (0x1acc, 0x1ace),
    (0x1d00, 0x1d25),
    (0x1d62, 0x1d65),
    (0x1d6b, 0x1d77),
    (0x1d79, 0x1d9a),
    (0x1dca, 0x1dca),
    (0x1dd3, 0x1df4),
    (0x1e00, 0x1eff),
    (0x2071, 0x2071),
    (0x207f, 0x207f),
    (0x2090, 0x209c),
    (0x2184, 0x2184),
    (0x2c2e, 0x2c2e),
    (0x2c5e, 0x2c5e),
    (0x2c60, 0x2c7c),
    (0x2c7e, 0x2c7f),
    (0xa722, 0xa76f),
    (0xa771, 0xa787),
    (0xa78b, 0xa7ca),
    (0xa7d0, 0xa7d1),
    (0xa7d3, 0xa7d3),
    (0xa7d5, 0xa7d9),
    (0xa7f5, 0xa7f7),
    (0xa7fa, 0xa7ff),
    (0xab30, 0xab5a),
    (0xab60, 0xab64),
    (0xab66, 0xab68),
    (0xfb00, 0xfb06),
    (0xff21, 0xff3a),
    (0xff41, 0xff5a),
    (0x1df00, 0x1df1e),
    (0x1df25, 0x1df2a),
];

static JAPANESE: LazyLock<Option<Japanese>> = LazyLock::new(|| {
    let folder = dictionary();
    let opened = Japanese::open(&folder);
    opened.inspect_err(|error| clock::info(format!("no Japanese dictionary in {} ({error})", folder.display()))).ok()
});

enum Speller {
    Japanese(&'static Japanese),
    Chinese,
    Other,
}

fn dictionary() -> PathBuf {
    std::env::var_os("NOWPLAYING_UNIDIC").map_or_else(|| config::data_dir().join("unidic"), PathBuf::from)
}

fn is_foreign(letter: char) -> bool {
    use GeneralCategory::{
        EnclosingMark, LowercaseLetter, ModifierLetter, NonspacingMark, OtherLetter, SpacingMark, TitlecaseLetter,
        UppercaseLetter,
    };
    let code = u32::from(letter);
    let kind = get_general_category(letter);
    let mark = matches!(kind, NonspacingMark | SpacingMark | EnclosingMark);
    let written = matches!(kind, UppercaseLetter | LowercaseLetter | TitlecaseLetter | ModifierLetter | OtherLetter);
    (mark || written) && !LATIN.iter().any(|(first, last)| (*first..=*last).contains(&code))
}

fn is_caseless(letter: char) -> bool {
    letter.to_lowercase().eq(letter.to_uppercase())
}

fn is_kana(letter: char) -> bool {
    ('\u{3040}'..='\u{30ff}').contains(&letter)
}

fn is_han(letter: char) -> bool {
    matches!(letter, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

fn plain_punctuation(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for letter in text.nfkc() {
        match letter {
            '「' | '」' | '『' | '』' => plain.push('"'),
            '、' => plain.push_str(", "),
            '。' => plain.push_str(". "),
            '・' | '\u{3000}' => plain.push(' '),
            '〜' | '～' => plain.push('~'),
            '…' => plain.push_str("..."),
            _ => plain.push(letter),
        }
    }
    plain
}

fn runs(text: &str) -> Vec<(bool, &str)> {
    let mut runs = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let foreign = is_foreign(first);
        let end = rest.find(|letter| is_foreign(letter) != foreign).unwrap_or(rest.len());
        runs.push((foreign, &rest[..end]));
        rest = &rest[end..];
    }
    runs
}

fn one_space(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut spaces = text.trim().chars().peekable();
    while let Some(letter) = spaces.next() {
        let several = letter.is_whitespace() && spaces.peek().is_some_and(|next| next.is_whitespace());
        while letter.is_whitespace() && spaces.next_if(|next| next.is_whitespace()).is_some() {}
        out.push(if several { ' ' } else { letter });
    }
    out
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

impl Speller {
    // Chosen for the whole track: a Japanese line can be all kanji, and only the kana in the rest of
    // the song tell it from Chinese.
    fn for_track(texts: &[&str]) -> Option<Self> {
        let any = |test: fn(char) -> bool| texts.iter().any(|text| text.contains(test));
        if any(is_kana) {
            return JAPANESE.as_ref().map(Self::Japanese);
        }
        Some(if any(is_han) { Self::Chinese } else { Self::Other })
    }

    fn spell(&self, run: &str) -> String {
        match self {
            Self::Japanese(dictionary) => dictionary.romaji(run),
            Self::Chinese if run.contains(is_han) => pinyin::spell(run),
            _ if run.starts_with(is_caseless) => any_ascii(run).to_lowercase(),
            _ => any_ascii(run),
        }
    }

    fn line(&self, text: &str) -> String {
        if !text.contains(is_foreign) {
            return text.to_string();
        }
        let text = plain_punctuation(text);
        let mut out = String::new();
        for (index, (foreign, run)) in runs(&text).into_iter().enumerate() {
            let chunk = if foreign { self.spell(run) } else { run.to_string() };
            let before = out.chars().next_back();
            let after_word = before.is_some_and(|before| !before.is_whitespace() && !NO_SPACE_AFTER.contains(before));
            let next = chunk.chars().next();
            let before_word = next.is_some_and(|next| !next.is_whitespace() && !NO_SPACE_BEFORE.contains(next));
            if index > 0 && (foreign && after_word || before.is_some_and(is_word) && before_word) {
                out.push(' ');
            }
            out.push_str(&chunk);
        }
        let out = one_space(&out);
        let first = text.trim_start().chars().next();
        if first.is_some_and(|first| is_foreign(first) && is_caseless(first)) { capitalised(&out) } else { out }
    }
}

pub struct Latin {
    pub lines: Vec<Line>,
    pub plain: String,
}

pub fn lyrics(lines: &[Line], plain: &str) -> Option<Latin> {
    let off = std::env::var("NOWPLAYING_TRANSLITERATE").is_ok_and(|set| set == "0");
    let texts: Vec<&str> = lines.iter().map(|(_, words)| words.as_str()).chain([plain]).collect();
    if off || !texts.iter().any(|text| text.contains(is_foreign)) {
        return None;
    }
    let speller = Speller::for_track(&texts)?;
    Some(Latin {
        lines: lines.iter().map(|(start, words)| (*start, speller.line(words))).collect(),
        plain: text::lines(plain).into_iter().map(|line| speller.line(line)).collect::<Vec<_>>().join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latin(text: &str) -> String {
        lyrics(&[], text).map_or_else(|| text.to_string(), |latin| latin.plain)
    }

    #[test]
    fn latin_text_is_left_as_it_is() {
        assert_eq!(latin("Café  déjà vu ﬁn"), "Café  déjà vu ﬁn");
        assert_eq!(latin("Привет, café"), "Privet, café");
    }

    #[test]
    fn other_scripts_are_spelled_out() {
        assert_eq!(latin("사랑해 baby"), "Salanghae baby");
        assert_eq!(latin("Καλημέρα"), "Kalimera");
        assert_eq!(latin("我爱你baby！"), "Wǒ ài nǐ baby!");
        assert_eq!(latin("(我)"), "(wǒ)");
    }
}
