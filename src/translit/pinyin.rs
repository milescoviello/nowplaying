use std::sync::LazyLock;

const CHARACTERS: &str = include_str!("../../data/pinyin-characters.txt");
const PHRASES: &str = include_str!("../../data/pinyin-phrases.txt");

type Table = Vec<(&'static str, &'static str)>;

static CHARACTER_READINGS: LazyLock<Table> = LazyLock::new(|| table(CHARACTERS));
static PHRASE_READINGS: LazyLock<Table> = LazyLock::new(|| table(PHRASES));

fn table(text: &'static str) -> Table {
    text.lines().filter_map(|line| line.split_once('\t')).collect()
}

fn from<'t>(table: &'t Table, word: &str) -> Option<&'t (&'static str, &'static str)> {
    table.get(table.partition_point(|(entry, _)| *entry < word))
}

fn reading(table: &Table, word: &str) -> Option<&'static str> {
    from(table, word).filter(|(entry, _)| *entry == word).map(|(_, reading)| *reading)
}

fn starts_a_phrase(word: &str) -> bool {
    from(&PHRASE_READINGS, word).is_some_and(|(entry, _)| entry.starts_with(word))
}

fn is_hanzi(letter: char) -> bool {
    matches!(u32::from(letter), 0x3007 | 0xe815..=0xe864 | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff
        | 0x20000..=0x2a6df | 0x2a703..=0x2b73f | 0x2b740..=0x2b81d | 0x2b825..=0x2bf6e | 0x2c029..=0x2ce93
        | 0x2d016 | 0x2d11b..=0x2ebd9 | 0x2f80a..=0x2fa1f | 0x30000..=0x3134a | 0x31350..=0x32389)
}

fn each(text: &str) -> impl Iterator<Item = &str> {
    text.char_indices().map(|(at, letter)| {
        let letter = &text[at..at + letter.len_utf8()];
        reading(&CHARACTER_READINGS, letter).unwrap_or(letter)
    })
}

fn hanzi(mut rest: &str) -> Vec<&str> {
    let mut spelled = Vec::new();
    while !rest.is_empty() {
        let ends = rest.char_indices().map(|(at, letter)| at + letter.len_utf8());
        let ends: Vec<usize> = ends.take_while(|end| starts_a_phrase(&rest[..*end])).collect();
        let longest =
            ends.iter().rev().find_map(|end| reading(&PHRASE_READINGS, &rest[..*end]).map(|found| (found, *end)));
        if let Some((phrase, end)) = longest {
            spelled.extend(phrase.split(' '));
            rest = &rest[end..];
        } else if ends.last() == Some(&rest.len()) {
            spelled.extend(each(rest));
            break;
        } else {
            let end = rest.chars().next().map_or(0, char::len_utf8);
            spelled.extend(each(&rest[..end]));
            rest = &rest[end..];
        }
    }
    spelled
}

pub fn spell(run: &str) -> String {
    let mut spelled = Vec::new();
    let mut rest = run;
    while let Some(first) = rest.chars().next() {
        let chinese = is_hanzi(first);
        let end = rest.find(|letter| is_hanzi(letter) != chinese).unwrap_or(rest.len());
        if chinese {
            spelled.extend(hanzi(&rest[..end]));
        } else {
            spelled.push(&rest[..end]);
        }
        rest = &rest[end..];
    }
    spelled.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_decides_how_a_character_is_read() {
        assert_eq!(spell("银行"), "yín háng");
        assert_eq!(spell("行走"), "xíng zǒu");
        assert_eq!(spell("我爱你"), "wǒ ài nǐ");
    }

    #[test]
    fn the_tables_are_sorted_for_searching() {
        assert!(CHARACTER_READINGS.is_sorted_by_key(|entry| entry.0));
        assert!(PHRASE_READINGS.is_sorted_by_key(|entry| entry.0));
    }
}
