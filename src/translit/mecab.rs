use std::fs::File;
use std::io;
use std::path::Path;

use memmap2::Mmap;

const DICTIONARY_MAGIC: u32 = 0xef71_8f77;
const DICTIONARY_HEADER: usize = 72;
const CATEGORY_NAME: usize = 32;
const LONGEST_GROUP: usize = 24;

struct Dictionary {
    data: Mmap,
    tokens: usize,
    features: usize,
}

#[derive(Clone, Copy)]
struct Category {
    kinds: u32,
    index: usize,
    length: usize,
    group: bool,
    invoke: bool,
}

#[derive(Clone, Copy)]
struct Entry {
    left: u16,
    right: u16,
    cost: i16,
    feature: usize,
}

struct Node {
    start: usize,
    end: usize,
    entry: Entry,
    category: usize,
    known: bool,
    total: i64,
    previous: usize,
}

struct Candidate {
    end: usize,
    entry: Entry,
    category: usize,
    known: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub surface: String,
    pub category: usize,
    pub known: bool,
    pub features: Vec<String>,
}

pub struct Mecab {
    words: Dictionary,
    unknown: Dictionary,
    costs: Mmap,
    letters: Mmap,
    unknown_entries: Vec<Vec<Entry>>,
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2).map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).map_or(0, |bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[allow(unsafe_code)]
fn map(path: &Path) -> io::Result<Mmap> {
    // SAFETY: the dictionary is only ever replaced by unpacking a new one, never written in place.
    unsafe { Mmap::map(&File::open(path)?) }
}

impl Dictionary {
    fn open(path: &Path) -> io::Result<Self> {
        let data = map(path)?;
        if u32_at(&data, 0) ^ DICTIONARY_MAGIC != data.len() as u32 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is no MeCab dictionary", path.display()),
            ));
        }
        let tokens = DICTIONARY_HEADER + u32_at(&data, 24) as usize;
        let features = tokens + u32_at(&data, 28) as usize;
        Ok(Self { data, tokens, features })
    }

    fn unit(&self, at: usize) -> (i32, u32) {
        let at = DICTIONARY_HEADER + at * 8;
        (u32_at(&self.data, at) as i32, u32_at(&self.data, at + 4))
    }

    fn prefixes(&self, key: &[u8]) -> Vec<(usize, i32)> {
        let mut found = Vec::new();
        let mut base = self.unit(0).0;
        for length in 0..=key.len() {
            let (value, check) = self.unit(base as usize);
            if check == base as u32 && value < 0 {
                found.push((length, -value - 1));
            }
            let Some(byte) = key.get(length) else { break };
            let (next, check) = self.unit(base as usize + usize::from(*byte) + 1);
            if check != base as u32 {
                break;
            }
            base = next;
        }
        found
    }

    fn entries(&self, value: i32) -> impl Iterator<Item = Entry> {
        let (first, count) = (value as usize >> 8, value as usize & 0xff);
        (first..first + count).map(|index| {
            let at = self.tokens + index * 16;
            Entry {
                left: u16_at(&self.data, at),
                right: u16_at(&self.data, at + 2),
                cost: u16_at(&self.data, at + 6) as i16,
                feature: u32_at(&self.data, at + 8) as usize,
            }
        })
    }

    fn features(&self, entry: Entry) -> Vec<String> {
        let text = &self.data[self.features + entry.feature..];
        let text = &text[..text.iter().position(|byte| *byte == 0).unwrap_or(text.len())];
        fields(&String::from_utf8_lossy(text))
    }
}

fn fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    for letter in line.chars() {
        match letter {
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            _ => fields.last_mut().expect("there is always one field").push(letter),
        }
    }
    fields
}

impl Mecab {
    pub fn open(folder: &Path) -> io::Result<Self> {
        let unknown = Dictionary::open(&folder.join("unk.dic"))?;
        let letters = map(&folder.join("char.bin"))?;
        let names = (0..u32_at(&letters, 0) as usize).map(|index| {
            let name = &letters[4 + index * CATEGORY_NAME..4 + (index + 1) * CATEGORY_NAME];
            &name[..name.iter().position(|byte| *byte == 0).unwrap_or(CATEGORY_NAME)]
        });
        let unknown_entries = names.map(|name| {
            let whole = unknown.prefixes(name).into_iter().find(|(length, _)| *length == name.len());
            whole.map_or_else(Vec::new, |(_, value)| unknown.entries(value).collect())
        });
        let unknown_entries = unknown_entries.collect();
        let (words, costs) = (Dictionary::open(&folder.join("sys.dic"))?, map(&folder.join("matrix.bin"))?);
        Ok(Self { words, unknown, costs, letters, unknown_entries })
    }

    fn category(&self, letter: char) -> Category {
        // MeCab reads letters as UCS-2 and files everything beyond it under the first one.
        let code = u16::try_from(u32::from(letter)).unwrap_or(0);
        let names = u32_at(&self.letters, 0) as usize * CATEGORY_NAME;
        let bits = u32_at(&self.letters, 4 + names + usize::from(code) * 4);
        Category {
            kinds: bits & 0x3_ffff,
            index: (bits >> 18 & 0xff) as usize,
            length: (bits >> 26 & 0xf) as usize,
            group: bits >> 30 & 1 == 1,
            invoke: bits >> 31 == 1,
        }
    }

    fn connection(&self, before: u16, after: u16) -> i64 {
        let width = usize::from(u16_at(&self.costs, 0));
        i64::from(u16_at(&self.costs, 4 + (usize::from(before) + width * usize::from(after)) * 2) as i16)
    }

    fn candidates(&self, text: &str) -> Vec<Candidate> {
        let letters: Vec<(usize, Category)> =
            text.char_indices().map(|(at, letter)| (at, self.category(letter))).collect();
        let after = |index: usize| letters.get(index).map_or(text.len(), |(at, _)| *at);
        let first = letters[0].1;
        let mut found = Vec::new();
        for (end, value) in self.words.prefixes(text.as_bytes()) {
            let known = |entry| Candidate { end, entry, category: first.index, known: true };
            found.extend(self.words.entries(value).map(known));
        }
        if !found.is_empty() && !first.invoke {
            return found;
        }
        let mut ends = Vec::new();
        let run = letters.windows(2).take_while(|pair| pair[0].1.kinds & pair[1].1.kinds != 0).count();
        if first.group && run <= LONGEST_GROUP {
            ends.push(after(run + 1));
        }
        for length in 1..=first.length.min(letters.len()) {
            if first.group && length == run + 1 {
                break;
            }
            ends.push(after(length));
            if letters.get(length).is_none_or(|(_, next)| first.kinds & next.kinds == 0) {
                break;
            }
        }
        if found.is_empty() && ends.is_empty() {
            ends.push(after(1));
        }
        for end in ends {
            let guess = |entry: &Entry| Candidate { end, entry: *entry, category: first.index, known: false };
            found.extend(self.unknown_entries.get(first.index).into_iter().flatten().map(guess));
        }
        found
    }

    fn cheapest(&self, nodes: &[Node], before: &[usize], entry: Entry) -> Option<(i64, usize)> {
        let costs = before.iter().rev().map(|index| {
            let node = &nodes[*index];
            (node.total + self.connection(node.entry.right, entry.left) + i64::from(entry.cost), *index)
        });
        costs.min_by_key(|(total, _)| *total)
    }

    pub fn words(&self, text: &str) -> Vec<Word> {
        let edge = Entry { left: 0, right: 0, cost: 0, feature: 0 };
        let start = Node { start: 0, end: 0, entry: edge, category: 0, known: true, total: 0, previous: 0 };
        let mut nodes = vec![start];
        let mut ending: Vec<Vec<usize>> = vec![Vec::new(); text.len() + 1];
        ending[0].push(0);
        for at in 0..text.len() {
            if ending[at].is_empty() {
                continue;
            }
            for Candidate { end, entry, category, known } in self.candidates(&text[at..]).into_iter().rev() {
                let Some((total, previous)) = self.cheapest(&nodes, &ending[at], entry) else { continue };
                ending[at + end].push(nodes.len());
                nodes.push(Node { start: at, end: at + end, entry, category, known, total, previous });
            }
        }
        let mut path = Vec::new();
        let mut last = self.cheapest(&nodes, &ending[text.len()], edge).map_or(0, |(_, last)| last);
        while last != 0 {
            path.push(last);
            last = nodes[last].previous;
        }
        path.into_iter().rev().map(|index| self.word(text, &nodes[index])).collect()
    }

    fn word(&self, text: &str, node: &Node) -> Word {
        let dictionary = if node.known { &self.words } else { &self.unknown };
        Word {
            surface: text[node.start..node.end].to_string(),
            category: node.category,
            known: node.known,
            features: dictionary.features(node.entry),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_keep_their_commas() {
        assert_eq!(fields("a,\"b,c\",,d"), ["a", "b,c", "", "d"]);
    }
}
