use std::io;
use std::path::Path;

use super::mecab::{Mecab, Word};

const HIRAGANA: usize = 6;
const KATAKANA: usize = 7;
const SMALL: &str = "ゃゅょぁぃぅぇぉ";
const REPEATS: &str = "々〃ゝゞ";
const PLAIN: &str = "かきくけこさしすせそたちつてとはひふへほ";
const VOICED: &str = "がぎぐげござじずぜぞだぢづでどばびぶべぼ";

const READINGS: [(&str, &str); 8] = [
    ("ホッピー", "Hoppy"),
    ("東京", "Tokyo"),
    ("大阪", "Osaka"),
    ("京都", "Kyoto"),
    ("柔道", "judo"),
    ("弁当", "bento"),
    ("ヒルズ", "hills"),
    ("カービィ", "Kirby"),
];

pub struct Japanese(Mecab);

struct Token {
    text: String,
    space: bool,
}

fn feature(word: &Word, index: usize) -> &str {
    word.features.get(index).map_or("", String::as_str)
}

fn part_of_speech(word: &Word) -> &str {
    feature(word, 0)
}

fn kind(word: &Word) -> &str {
    feature(word, 1)
}

fn hiragana(text: &str) -> String {
    let shifted = |letter: char| match letter {
        'ァ'..='ヶ' | 'ヽ' | 'ヾ' => char::from_u32(u32::from(letter) - 0x60).unwrap_or(letter),
        _ => letter,
    };
    text.chars().map(shifted).collect()
}

fn voiced(kana: char) -> Option<char> {
    VOICED.chars().nth(PLAIN.chars().position(|plain| plain == kana)?)
}

fn single(kana: char) -> Option<&'static str> {
    Some(match kana {
        'あ' | 'ぁ' => "a",
        'い' | 'ぃ' => "i",
        'う' | 'ぅ' => "u",
        'え' | 'ぇ' => "e",
        'お' | 'ぉ' => "o",
        'か' | 'ゕ' => "ka",
        'き' => "ki",
        'く' => "ku",
        'け' | 'ゖ' => "ke",
        'こ' => "ko",
        'が' | 'ヶ' => "ga",
        'ぎ' => "gi",
        'ぐ' => "gu",
        'げ' => "ge",
        'ご' => "go",
        'さ' => "sa",
        'し' | 'ㇱ' => "shi",
        'す' | 'ㇲ' => "su",
        'せ' => "se",
        'そ' => "so",
        'ざ' => "za",
        'じ' | 'ぢ' => "ji",
        'ず' | 'づ' => "zu",
        'ぜ' => "ze",
        'ぞ' => "zo",
        'た' => "ta",
        'ち' => "chi",
        'つ' => "tsu",
        'て' => "te",
        'と' | 'ㇳ' => "to",
        'だ' => "da",
        'で' => "de",
        'ど' => "do",
        'な' => "na",
        'に' => "ni",
        'ぬ' | 'ㇴ' => "nu",
        'ね' => "ne",
        'の' => "no",
        'は' | 'ㇵ' => "ha",
        'ひ' | 'ㇶ' => "hi",
        'ふ' | 'ㇷ' => "fu",
        'へ' | 'ㇸ' => "he",
        'ほ' | 'ㇹ' => "ho",
        'ば' => "ba",
        'び' => "bi",
        'ぶ' => "bu",
        'べ' => "be",
        'ぼ' => "bo",
        'ぱ' => "pa",
        'ぴ' => "pi",
        'ぷ' => "pu",
        'ぺ' => "pe",
        'ぽ' => "po",
        'ま' => "ma",
        'み' => "mi",
        'む' | 'ㇺ' => "mu",
        'め' => "me",
        'も' => "mo",
        'や' | 'ゃ' => "ya",
        'ゆ' | 'ゅ' => "yu",
        'よ' | 'ょ' => "yo",
        'ら' | 'ㇻ' => "ra",
        'り' | 'ㇼ' => "ri",
        'る' | 'ㇽ' => "ru",
        'れ' | 'ㇾ' => "re",
        'ろ' | 'ㇿ' => "ro",
        'わ' | 'ゎ' => "wa",
        'ゐ' | '𛅐' | '𛅤' => "wi",
        'ゑ' | '𛅑' | '𛅥' => "we",
        'を' | '𛅒' | '𛅦' => "wo",
        'ん' | '𛅧' => "n",
        'ゔ' => "vu",
        'ヸ' => "vi",
        'ヷ' => "va",
        'ヹ' => "ve",
        'ヺ' => "vo",
        'ㇰ' => "k",
        'ー' => "-",
        '゚' | '゙' => "",
        _ => return None,
    })
}

fn digraph(first: char, second: char) -> Option<&'static str> {
    Some(match (first, second) {
        ('し', 'ゃ') => "sha",
        ('し', 'ゅ') => "shu",
        ('し', 'ょ') => "sho",
        ('じ', 'ゃ') => "ja",
        ('じ', 'ゅ') => "ju",
        ('じ', 'ょ') => "jo",
        ('ち', 'ゃ') => "cha",
        ('ち', 'ゅ') => "chu",
        ('ち', 'ょ') => "cho",
        ('わ', '゙') => "va",
        ('ゑ', '゙') => "ve",
        ('を', '゙') => "vo",
        ('ㇷ', '゚') => "p",
        _ => return None,
    })
}

fn mark(surface: &str) -> &'static str {
    let mut letters = surface.chars();
    letters.next().filter(|_| letters.next().is_none()).and_then(single).unwrap_or("")
}

fn repeat(mark: char, before: Option<char>) -> String {
    let again = match mark {
        'ゝ' => return before.map_or_else(String::new, String::from),
        'ゞ' => before.and_then(voiced).and_then(single),
        _ => None,
    };
    again.unwrap_or("").to_string()
}

fn doubled(after: Option<char>) -> String {
    match after {
        None => "っ".to_string(),
        Some('ち') => "t".to_string(),
        Some(vowel) if "あいうえおっ".contains(vowel) => "-".to_string(),
        Some(kana) => single(kana).unwrap_or("").chars().take(1).collect(),
    }
}

fn romaji_of(before: Option<char>, kana: char, after: Option<char>) -> String {
    if REPEATS.contains(kana) {
        return repeat(kana, before);
    }
    if let Some(pair) = before.and_then(|before| digraph(before, kana)) {
        return pair.to_string();
    }
    if after.is_some_and(|after| digraph(kana, after).is_some()) {
        return String::new();
    }
    if let Some(small) = after.filter(|after| SMALL.contains(*after)) {
        let sound = if kana == 'っ' { "" } else { single(kana).unwrap_or("") };
        let vowel = if kana == 'っ' { "" } else { single(small).unwrap_or("") };
        return sound.chars().take(sound.chars().count().saturating_sub(1)).collect::<String>() + vowel;
    }
    match kana {
        small if SMALL.contains(small) => String::new(),
        'ー' => before
            .and_then(single)
            .map_or("-", |sound| sound.get(sound.len().saturating_sub(1)..).unwrap_or(""))
            .to_string(),
        'っ' => doubled(after),
        'ん' if after.is_some_and(|after| "あいうえおやゆよ".contains(after)) => "n'".to_string(),
        _ => single(kana).map_or_else(|| kana.to_string(), str::to_string),
    }
}

fn romaji(kana: &str) -> String {
    let kana: Vec<char> = kana.chars().collect();
    let sound = |index: usize| {
        let before = index.checked_sub(1).map(|before| kana[before]);
        romaji_of(before, kana[index], kana.get(index + 1).copied())
    };
    (0..kana.len()).map(sound).collect()
}

fn reading(word: &Word) -> String {
    if let Some((_, reading)) = READINGS.iter().find(|(surface, _)| *surface == word.surface) {
        return reading.to_string();
    }
    if !word.known {
        let kana = matches!(word.category, HIRAGANA | KATAKANA);
        return if kana { romaji(&hiragana(&word.surface)) } else { "?".repeat(word.surface.chars().count()) };
    }
    match (part_of_speech(word), feature(word, 9), feature(word, 17)) {
        ("補助記号", ..) => mark(&word.surface).to_string(),
        ("助詞", "ワ", _) => "wa".to_string(),
        ("助詞", "エ", _) => "e".to_string(),
        (_, _, "") => word.surface.clone(),
        (_, _, kana) => romaji(&hiragana(kana)),
    }
}

fn joins_next(word: &Word, next: Option<&Word>) -> bool {
    if part_of_speech(word) == "接頭辞" {
        return true;
    }
    let Some(next) = next else { return false };
    let inflected = matches!(part_of_speech(word), "動詞" | "助動詞" | "形容詞");
    matches!(part_of_speech(next), "補助記号" | "接尾辞")
        || kind(next) == "接続助詞"
        || inflected && part_of_speech(next) == "助動詞" && next.surface != "です"
}

fn add(tokens: &mut Vec<Token>, word: &Word, next: Option<&Word>) {
    let text = reading(word);
    if let (Some(last), Some(first)) = (tokens.last_mut(), text.chars().next())
        && last.text.ends_with('っ')
    {
        last.text.pop();
        last.text.push(first);
    }
    if text.is_empty()
        && let Some(last) = tokens.last_mut()
    {
        last.space = true;
    }
    let space = !text.is_empty() && !joins_next(word, next);
    tokens.push(Token { text, space });
}

impl Japanese {
    pub fn open(folder: &Path) -> io::Result<Self> {
        Mecab::open(folder).map(Self)
    }

    pub fn romaji(&self, text: &str) -> String {
        let words = self.0.words(text);
        let mut tokens = Vec::new();
        for (index, word) in words.iter().enumerate() {
            add(&mut tokens, word, words.get(index + 1));
        }
        let spaced = tokens.iter().map(|token| token.text.replace('っ', "") + if token.space { " " } else { "" });
        spaced.collect::<String>().trim().to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kana_are_spelled_the_hepburn_way() {
        for (kana, latin) in [
            ("しゃしん", "shashin"),
            ("きょう", "kyou"),
            ("まっちゃ", "matcha"),
            ("がっこう", "gakkou"),
            ("しんいち", "shin'ichi"),
            ("ゔぉーかる", "vookaru"),
            ("てぃー", "tii"),
            ("のっ", "noっ"),
            ("いすゞ", "isuzu"),
        ] {
            assert_eq!(romaji(kana), latin, "{kana}");
        }
        assert_eq!(hiragana("カタカナ・ヴヶ"), "かたかな・ゔゖ");
    }
}
