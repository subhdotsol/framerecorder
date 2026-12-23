//! What private data looks like in a line of text. The text was read from a picture, so some
//! letters may be wrong, and there may be spaces that are not there.

use std::ops::Range;

use super::{Kind, Wanted};

/// Everything in `text` that was asked for, as ranges of bytes.
pub fn matches(text: &str, wanted: &Wanted) -> Vec<(Kind, Range<usize>)> {
    let mut found = Vec::new();
    let mut add = |kind, ranges: Vec<Range<usize>>| {
        found.extend(ranges.into_iter().map(|range| (kind, range)));
    };
    if wanted.emails {
        add(Kind::Email, emails(text));
    }
    if wanted.phones {
        add(Kind::Phone, phones(text));
    }
    if wanted.cards {
        add(Kind::Card, cards(text));
    }
    if wanted.keys {
        add(Kind::Key, keys(text));
    }
    add(Kind::Word, words(text, &wanted.words));
    found
}

/// Endings that are so common that a space before them must be a mistake.
const ENDINGS: [&str; 14] = [
    "com", "org", "net", "io", "de", "edu", "gov", "co", "uk", "eu", "fr", "app", "dev", "ai",
];

fn emails(text: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    for (at, sign) in text.char_indices() {
        // The second one is a common mistake.
        if sign != '@' && sign != '©' {
            continue;
        }
        let before = &text[..at];
        let before = before.strip_suffix(' ').unwrap_or(before);
        let is_name = |letter: char| letter.is_alphanumeric() || "._%+-".contains(letter);
        let name = before.trim_end_matches(is_name).len();
        let name = before.len() - before[name..].trim_start_matches(['.', '-']).len();
        let after = at + sign.len_utf8();
        let after = after + usize::from(text[after..].starts_with(' '));
        if name == before.len() || found.last().is_some_and(|last| last.end > name) {
            continue;
        }
        if let Some(length) = domain(&text[after..]) {
            found.push(name..after + length);
        }
    }
    found
}

/// The length of the domain that `text` starts with.
fn domain(text: &str) -> Option<usize> {
    let label = |from: usize| {
        let rest = &text[from..];
        let is_label = |letter: char| letter.is_alphanumeric() || letter == '-';
        from + rest.find(|letter| !is_label(letter)).unwrap_or(rest.len())
    };
    let mut start = 0;
    let mut end = label(0);
    if end == 0 {
        return None;
    }
    let mut count = 1;
    loop {
        let rest = &text[end..];
        let gap = rest.len() - rest.trim_start_matches(['.', ' ']).len();
        let next = end + gap;
        let next_end = label(next);
        let is_part = match &rest[..gap] {
            "." => next_end > next,
            " " | ". " | " ." => ENDINGS.contains(&&text[next..next_end]),
            _ => false,
        };
        if !is_part {
            break;
        }
        (start, end) = (next, next_end);
        count += 1;
    }
    let rest = &text[end..];
    // Too long for the place where it is shown.
    let is_short = rest.starts_with('…') || rest.starts_with("..");
    let last = &text[start..end];
    let is_ending = last.chars().count() > 1 && last.starts_with(char::is_alphabetic);
    (is_short || count > 1 && is_ending).then_some(end)
}

/// Digits without anything between them.
struct Group {
    range: Range<usize>,
    digits: Vec<u8>,
}

impl Group {
    fn value(&self) -> u64 {
        self.digits
            .iter()
            .fold(0, |sum, digit| sum * 10 + u64::from(*digit))
    }
}

/// Groups of digits that may be parts of one number, with the letters between them.
fn numbers(text: &str) -> Vec<Vec<Group>> {
    let letters: Vec<(usize, char)> = text.char_indices().collect();
    let is_digit = |at: usize| {
        letters
            .get(at)
            .is_some_and(|(_, letter)| letter.is_ascii_digit())
    };
    let digit = |at: usize| {
        let (_, letter) = letters[at];
        let looks_like = match letter {
            'O' | 'o' => 0,
            'l' | 'I' | '|' => 1,
            _ => return letter.to_digit(10).map(|digit| digit as u8),
        };
        (at > 0 && is_digit(at - 1) || is_digit(at + 1)).then_some(looks_like)
    };
    let mut runs: Vec<Vec<Group>> = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        let from = at;
        let mut digits = Vec::new();
        while let Some(digit) = (at < letters.len()).then(|| digit(at)).flatten() {
            digits.push(digit);
            at += 1;
        }
        if digits.is_empty() {
            at += 1;
            continue;
        }
        let end = letters.get(at).map_or(text.len(), |(place, _)| *place);
        let group = Group {
            range: letters[from].0..end,
            digits,
        };
        let is_near = |last: &Group| {
            let gap = &text[last.range.end..group.range.start];
            gap.chars().count() <= 3 && gap.chars().all(is_gap)
        };
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(is_near) => run.push(group),
            _ => runs.push(vec![group]),
        }
    }
    runs
}

fn is_gap(letter: char) -> bool {
    " \u{a0}-–‑./()".contains(letter)
}

const CURRENCIES: &str = "$€£¥₹";

/// Whether a number can start here, and is not the end of something else.
fn opens(text: &str, start: usize) -> bool {
    let before = text[..start].trim_end_matches(['(', '+']);
    if before.trim_end().ends_with(|c| CURRENCIES.contains(c)) {
        return false;
    }
    let mut letters = before.chars().rev();
    match letters.next() {
        None => true,
        Some(':' | ',') => !letters.next().is_some_and(|c| c.is_ascii_digit()),
        Some(letter) => !letter.is_alphanumeric() && !"-–‑./_#@&%~\\".contains(letter),
    }
}

/// Whether a number can end here, and is not the start of something else.
fn closes(text: &str, end: usize) -> bool {
    let after = &text[end..];
    let is_price = |c| CURRENCIES.contains(c) || c == '%';
    if after.trim_start().starts_with(is_price) {
        return false;
    }
    let mut letters = after.chars();
    match letters.next() {
        None => true,
        Some(':' | ',' | '.' | '-' | '–' | '/') => {
            !letters.next().is_some_and(char::is_alphanumeric)
        }
        Some(letter) => !letter.is_alphanumeric() && !"_@~\\".contains(letter),
    }
}

/// The longest pieces of runs of digits that `is_wanted`.
fn pieces(text: &str, is_wanted: impl Fn(&[Group]) -> bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for run in numbers(text) {
        let mut first = 0;
        while first < run.len() {
            let start = run[first].range.start;
            let last = opens(text, start).then(|| {
                (first..run.len()).rev().find(|last| {
                    closes(text, run[*last].range.end) && is_wanted(&run[first..=*last])
                })
            });
            let Some(last) = last.flatten() else {
                first += 1;
                continue;
            };
            let start = text[..start].trim_end_matches(['(', '+']).len();
            found.push(start..run[last].range.end);
            first = last + 1;
        }
    }
    found
}

fn phones(text: &str) -> Vec<Range<usize>> {
    pieces(text, |groups| is_phone(text, groups))
}

/// Words that say that the number after them is one of a phone.
const LABELS: [&str; 12] = [
    "phone",
    "tel",
    "telephone",
    "telefon",
    "mobile",
    "mobil",
    "cell",
    "call",
    "fax",
    "whatsapp",
    "sms",
    "handy",
];

fn is_phone(text: &str, groups: &[Group]) -> bool {
    let digits: Vec<u8> = groups
        .iter()
        .flat_map(|group| &group.digits)
        .copied()
        .collect();
    let gaps: Vec<&str> = groups
        .windows(2)
        .map(|pair| text[pair[0].range.end..pair[1].range.start].trim())
        .collect();
    let is_different = digits
        .iter()
        .fold(0u16, |all, digit| all | 1 << digit)
        .count_ones()
        > 2;
    if !(8..=15).contains(&digits.len()) || !is_different || has_date(groups, &gaps) {
        return false;
    }
    let before = &text[..groups[0].range.start];
    let lengths: Vec<usize> = groups.iter().map(|group| group.digits.len()).collect();
    let first = digits[0];
    if before.trim_end_matches('(').ends_with('+') {
        return first != 0;
    }
    let mut labels = before.split(|c: char| !c.is_alphabetic());
    let is_label = |word: &str| LABELS.contains(&&*word.to_lowercase());
    let has_label = labels.rfind(|word| !word.is_empty()).is_some_and(is_label);
    let is_plausible = !digits.starts_with(&[0, 0, 0]);
    if lengths.len() == 1 {
        let is_national = first == 0 && (10..=12).contains(&digits.len());
        let is_foreign = digits.starts_with(&[0, 0]) && digits.len() >= 12;
        return has_label || is_plausible && (is_national || is_foreign);
    }
    if gaps.iter().all(|gap| *gap == ".") {
        let is_address = lengths.len() == 4 && groups.iter().all(|group| group.value() < 256);
        let is_usual = lengths == [3, 3, 4] || lengths.len() > 2 && first == 0 && lengths[0] > 1;
        if is_address || !is_usual {
            return false;
        }
    }
    let slash = gaps.iter().rposition(|gap| gap.contains('/'));
    if slash.is_some_and(|gap| gap > 0 || first != 0) {
        return false;
    }
    if has_label {
        return true;
    }
    let after = text[groups[groups.len() - 1].range.end..].trim_start();
    let is_national = {
        let are_pairs = lengths.iter().all(|length| *length == 2);
        let is_digit = |letter: char| letter.is_ascii_digit();
        // More of them are a row of a table.
        let is_all = !after.starts_with(is_digit) && !before.trim_end().ends_with(is_digit);
        let most = if digits[1] == 0 { 15 } else { 13 };
        first == 0
            && is_plausible
            && (9..=most).contains(&digits.len())
            && lengths.iter().all(|length| *length > 1)
            && (!are_pairs || lengths.len() == 5 && is_all)
    };
    let has_area = before.ends_with('(') && gaps[0].starts_with(')');
    is_national
        || has_area && (2..=5).contains(&lengths[0]) && digits.len() <= 13
        || lengths == [3, 3, 4] && first > 1
        || lengths == [1, 3, 3, 4] && first == 1
        || lengths == [3, 4, 4] && first == 1 && digits[1] > 2 && gaps[0] != "."
        || (lengths == [5, 5] || lengths == [3, 3, 3]) && first > 5
}

/// Whether there is a date in it, or a range of years.
fn has_date(groups: &[Group], gaps: &[&str]) -> bool {
    let is_year = |group: &Group| group.digits.len() == 4 && (1900..2100).contains(&group.value());
    let is_up_to = |group: &Group, most| group.digits.len() < 3 && group.value() <= most;
    let is_date = |(place, three): (usize, &[Group])| {
        let [a, b, c] = three else { return false };
        let is_day = is_up_to(b, 31) && (is_up_to(a, 31) || is_up_to(c, 31));
        !gaps[place].is_empty()
            && gaps[place] == gaps[place + 1]
            && is_day
            && (is_year(a) || is_year(c))
    };
    groups.windows(3).enumerate().any(is_date)
        || matches!(groups, [from, to] if is_year(from) && is_year(to))
}

fn cards(text: &str) -> Vec<Range<usize>> {
    pieces(text, |groups| {
        let digits: Vec<u8> = groups
            .iter()
            .flat_map(|group| &group.digits)
            .copied()
            .collect();
        let lengths: Vec<usize> = groups.iter().map(|group| group.digits.len()).collect();
        let (last, others) = lengths.split_last().unwrap();
        let is_grouped = others.iter().all(|length| length % 4 == 0) && *last > 1
            || lengths == [4, 6, 5]
            || lengths == [4, 6, 4];
        let is_apart = groups.windows(2).all(|pair| {
            let gap = &text[pair[0].range.end..pair[1].range.start];
            gap.chars().all(|letter| " \u{a0}-–‑".contains(letter))
        });
        // Other numbers of this length, like the time in milliseconds, do not start like this.
        let is_issued = (2..=6).contains(&digits[0]);
        (13..=19).contains(&digits.len()) && is_grouped && is_apart && is_issued && luhn(&digits)
    })
}

/// The check that every card number passes, and one in ten other numbers.
fn luhn(digits: &[u8]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(place, digit)| match (place % 2, u32::from(*digit)) {
            (0, digit) => digit,
            (_, digit) if digit > 4 => digit * 2 - 9,
            (_, digit) => digit * 2,
        })
        .sum();
    sum.is_multiple_of(10)
}

/// How keys of well-known services start. `_` stands for `-` as well.
const PREFIXES: [&str; 21] = [
    "sk_",
    "pk_",
    "rk_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat_",
    "xoxa_",
    "xoxb_",
    "xoxp_",
    "xoxr_",
    "xoxs_",
    "AKIA",
    "ASIA",
    "AIza",
    "eyJ",
    "hf_",
    "npm_",
];

fn keys(text: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    if begins_key(text) {
        let start = text.len() - text.trim_start().len();
        found.push(start..text.trim_end().len());
        return found;
    }
    let mut start = 0;
    for word in text.split(is_no_key) {
        let from = start;
        start += word.len();
        start += text[start..].chars().next().map_or(0, char::len_utf8);
        let range = from..from + word.len();
        // A space inside of a key.
        let last = found.last_mut();
        if let Some(last) =
            last.filter(|last| from == last.end + 1 && text[last.end..].starts_with(' '))
            && word.len() > 5
            && changes(word).1 > 1
        {
            last.end = range.end;
            continue;
        }
        let is_address = word.contains("//") || text[..from].ends_with("://") || has_host(word);
        if is_address {
            // Only what is long and random in it.
            let mut start = from;
            for part in word.split(['/', '.', '=', '-']) {
                if is_random(part) {
                    found.push(start..start + part.len());
                }
                start += part.len() + 1;
            }
            continue;
        }
        // Like `name=key`. There are also equal signs at the end of keys.
        let name = word.find('=').filter(|at| *at + 2 < word.len());
        let name = name.map_or(0, |at| at + 1);
        let key = &word[name..];
        if is_known(key) || is_random(key) {
            found.push(from + name..range.end);
        }
    }
    found
}

fn is_no_key(letter: char) -> bool {
    !letter.is_ascii_alphanumeric() && !"_-+/=.".contains(letter)
}

/// Whether this is the first line of a key that has several lines. The five dashes are often read
/// as fewer.
pub fn begins_key(text: &str) -> bool {
    text.contains("-BEGIN ")
}

pub fn ends_key(text: &str) -> bool {
    text.contains("-END ")
}

/// Like `example.org/some/place`.
fn has_host(word: &str) -> bool {
    word.split_once('/')
        .and_then(|(host, _)| host.rsplit_once('.'))
        .is_some_and(|(name, ending)| {
            !name.is_empty()
                && ending.len() > 1
                && ending.chars().all(|letter| letter.is_ascii_lowercase())
        })
}

fn is_known(word: &str) -> bool {
    let is_start = |prefix: &&str| {
        prefix.len() < word.len()
            && prefix
                .bytes()
                .zip(word.bytes())
                .all(|(a, b)| a == b || a == b'_' && b == b'-')
    };
    let Some(prefix) = PREFIXES.iter().find(|prefix| is_start(prefix)) else {
        return false;
    };
    let rest = &word[prefix.len()..];
    let longest = rest.split(['_', '-', '.']).map(str::len).max();
    let has_digit = rest.bytes().any(|letter| letter.is_ascii_digit());
    rest.len() >= 12 && longest >= Some(8) && has_digit
}

/// How often digits and letters, or small and large letters, follow each other, and all letters
/// and digits.
fn changes(word: &str) -> (usize, usize) {
    let (mut digits, mut all) = (0, 0);
    for pair in word.as_bytes().windows(2) {
        let [a, b] = [pair[0], pair[1]];
        if a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric() {
            let is_digit = a.is_ascii_digit() != b.is_ascii_digit();
            // Not the other way round, because names start with a large letter.
            let is_large = a.is_ascii_lowercase() && b.is_ascii_uppercase();
            digits += usize::from(is_digit);
            all += usize::from(is_digit || is_large);
        }
    }
    (digits, all)
}

/// Letters and digits that nobody would write by hand.
fn is_random(word: &str) -> bool {
    let length = word.bytes().filter(u8::is_ascii_alphanumeric).count();
    let (digits, all) = changes(word);
    length >= 24 && digits > 1 && all * 5 >= length
}

fn words(text: &str, wanted: &[String]) -> Vec<Range<usize>> {
    let letters: Vec<(usize, char)> = text
        .char_indices()
        .flat_map(|(at, letter)| letter.to_lowercase().map(move |letter| (at, letter)))
        .collect();
    let mut found: Vec<Range<usize>> = Vec::new();
    for word in wanted {
        let word: Vec<char> = word.trim().to_lowercase().chars().collect();
        // In short words, a wrong letter could make another word.
        let is_long = word.len() > 3;
        let is_same = |a: char, b: char| a == b || is_long && like(a) == like(b);
        let length = |from: usize| {
            let mut at = from;
            for letter in &word {
                if letter.is_whitespace() {
                    at += usize::from(letters.get(at).is_some_and(|(_, c)| c.is_whitespace()));
                    continue;
                }
                if !is_same(letters.get(at)?.1, *letter) {
                    return None;
                }
                at += 1;
            }
            (at > from).then_some(at)
        };
        for from in 0..letters.len() {
            let Some(to) = length(from) else { continue };
            let end = letters.get(to).map_or(text.len(), |(at, _)| *at);
            // The rest of the word would give it away.
            let start = text[..letters[from].0]
                .rfind(char::is_whitespace)
                .map_or(0, |at| {
                    at + text[at..].chars().next().map_or(0, char::len_utf8)
                });
            let end = end
                + text[end..]
                    .find(char::is_whitespace)
                    .unwrap_or(text.len() - end);
            if found
                .last()
                .is_none_or(|last| last.end < end || last.start > start)
            {
                found.push(start..end);
            }
        }
    }
    found
}

/// The same for letters that are often mistaken for each other.
fn like(letter: char) -> char {
    match letter {
        '1' | 'i' | '|' => 'l',
        '0' => 'o',
        '’' => '\'',
        '–' | '‑' => '-',
        letter => letter,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts<'a>(text: &'a str, found: &[Range<usize>]) -> Vec<&'a str> {
        found.iter().map(|range| &text[range.clone()]).collect()
    }

    #[test]
    fn finds_email_addresses() {
        for (text, expected) in [
            ("Contact: jane.doe@example.com", "jane.doe@example.com"),
            (
                "<bob_smith+news@mail.example.co.uk>, hello",
                "bob_smith+news@mail.example.co.uk",
            ),
            ("Write to a@b.io.", "a@b.io"),
            ("jane.doe@example .com is mine", "jane.doe@example .com"),
            ("jane.doe@example com", "jane.doe@example com"),
            ("jane @example.com", "jane @example.com"),
            ("jane@ example.com", "jane@ example.com"),
            ("jane©example.com", "jane©example.com"),
            ("mailto:jörg@müller.de?subject", "jörg@müller.de"),
            ("very.long.name@examp…", "very.long.name@examp"),
            ("very.long.name@exam...", "very.long.name@exam"),
            ("bob@example.com. Then go home", "bob@example.com"),
        ] {
            assert_eq!(texts(text, &emails(text)), [expected], "{text}");
        }
        let two = "a.b@example.org;c.d@example.org";
        assert_eq!(emails(two).len(), 2);
    }

    #[test]
    fn ignores_other_text_with_an_at_sign() {
        for text in [
            "@jane said hello",
            "npm install lodash@4.17.21",
            "react@18.0.0-beta.1",
            "@scope/name@latest",
            "3 apples @ 2 each",
            "see you @ home",
            "user@localhost",
            "© 2024 Example",
            "example.com",
        ] {
            assert_eq!(texts(text, &emails(text)), [""; 0], "{text}");
        }
    }

    #[test]
    fn finds_phone_numbers() {
        for (text, expected) in [
            ("Call +1 (415) 555-0132 now", "+1 (415) 555-0132"),
            ("(415) 555-0132", "(415) 555-0132"),
            ("415-555-0132", "415-555-0132"),
            ("415.555.0132", "415.555.0132"),
            ("415 555 0132", "415 555 0132"),
            ("1-800-555-0199", "1-800-555-0199"),
            ("+49 170 1234567", "+49 170 1234567"),
            ("+491701234567", "+491701234567"),
            ("Phone: 030 1234 5678", "030 1234 5678"),
            ("030/12345678", "030/12345678"),
            ("0170 1234567.", "0170 1234567"),
            ("01701234567", "01701234567"),
            ("0049 170 1234567", "0049 170 1234567"),
            ("01 23 45 67 89", "01 23 45 67 89"),
            ("01.23.45.67.89", "01.23.45.67.89"),
            ("+44 20 7946 0958", "+44 20 7946 0958"),
            ("020 7946 0958", "020 7946 0958"),
            ("03-1234-5678", "03-1234-5678"),
            ("138 1234 5678", "138 1234 5678"),
            ("+91 98765 43210", "+91 98765 43210"),
            ("98765 43210", "98765 43210"),
            ("612 345 678", "612 345 678"),
            ("(11) 91234-5678", "(11) 91234-5678"),
            ("tel: 12345678", "12345678"),
            ("Mobile 4155550132", "4155550132"),
            ("+1 (4l5) 555-O132", "+1 (4l5) 555-O132"),
            ("Jane, +1 415 555 0132, 12 May", "+1 415 555 0132"),
        ] {
            assert_eq!(texts(text, &phones(text)), [expected], "{text}");
        }
    }

    #[test]
    fn ignores_other_numbers() {
        for text in [
            "2024-05-17",
            "17.05.2024 at 12:30:45",
            "2024-05-17 12:30:45",
            "05/17/2024 - 06/18/2024",
            "2023-2024",
            "Call 2024-05-17",
            "09:00-17:00",
            "$1,299.00 or 1.299,00 EUR",
            "$ 415 555 0132",
            "415 555 0132 €",
            "1 499.99",
            "4,294,967,295 rows",
            "4 294 967 295 rows",
            "1.234.567.890",
            "Version 14.2.1 (23C71)",
            "10.15.7.2024",
            "192.168.0.12",
            "192.168.100.255:8080",
            "10024 of 1234567",
            "12345678 seconds",
            "1734012345678 ms",
            "1920 1200",
            "3840 x 2160",
            "0000 0001 0002",
            "0000000001",
            "10 20 30 40 50",
            "01 02 03 04 05 06 07",
            "550e8400-e29b-41d4-a716-446655440000",
            "978-3-16-148410-0",
            "#4155550132",
            "file-0170-1234567.txt",
            "555-0132",
            "99.999999999%",
        ] {
            assert_eq!(texts(text, &phones(text)), [""; 0], "{text}");
        }
    }

    #[test]
    fn finds_card_numbers() {
        for (text, expected) in [
            ("Card 4242 4242 4242 4242 12/27", "4242 4242 4242 4242"),
            ("4242424242424242", "4242424242424242"),
            ("5555-5555-5555-4444", "5555-5555-5555-4444"),
            ("3782 822463 10005", "3782 822463 10005"),
            ("3782 822463 10005, 123", "3782 822463 10005"),
            ("4242 4242 42424242", "4242 4242 42424242"),
            ("42424242 4242 4242 CVC 123", "42424242 4242 4242"),
            ("6011 1111 1111 1l17", "6011 1111 1111 1l17"),
            ("4222222222222", "4222222222222"),
        ] {
            assert_eq!(texts(text, &cards(text)), [expected], "{text}");
        }
    }

    #[test]
    fn ignores_numbers_that_are_no_cards() {
        for text in [
            "4242 4242 4242 4243",
            "1734012345678",
            "1111 2222 3333 4444",
            "4242 4242 4242",
            "0000 0000 0000 0000",
            "4242.4242.4242.4242",
            "x4242424242424242",
            "4 242 424 242 424 242",
        ] {
            assert_eq!(texts(text, &cards(text)), [""; 0], "{text}");
        }
    }

    #[test]
    fn finds_keys() {
        for (text, expected) in [
            (
                "token = sk-proj-a8Fk29dLmQ0xZt7RbYw3Hn5V",
                "sk-proj-a8Fk29dLmQ0xZt7RbYw3Hn5V",
            ),
            (
                "STRIPE=pk_test_TYooMQauvdEDq54NiTphI7jx",
                "pk_test_TYooMQauvdEDq54NiTphI7jx",
            ),
            (
                "\"ghp_16C7e42F292c6912E7710c838347Ae178B4a\"",
                "ghp_16C7e42F292c6912E7710c838347Ae178B4a",
            ),
            ("AKIAIOSFODNN7EXAMPLE", "AKIAIOSFODNN7EXAMPLE"),
            (
                "AIzaSyD-9tSrke72PouQMnMX-a7eZSW0jkFMBWY",
                "AIzaSyD-9tSrke72PouQMnMX-a7eZSW0jkFMBWY",
            ),
            (
                "xoxb-123456789012-abcdefGHIJ",
                "xoxb-123456789012-abcdefGHIJ",
            ),
            (
                "Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.dozjgNryP4J3jVmNHl0w",
                "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.dozjgNryP4J3jVmNHl0w",
            ),
            (
                "secret wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            ),
            (
                "9f86d081884c7d659a2feaa0c55ad015",
                "9f86d081884c7d659a2feaa0c55ad015",
            ),
            (
                "sk-proj-a8Fk29dL mQ0xZt7RbYw3Hn5V is it",
                "sk-proj-a8Fk29dL mQ0xZt7RbYw3Hn5V",
            ),
            (
                "https://example.org/?key=a8Fk29dLmQ0xZt7RbYw3Hn5V",
                "a8Fk29dLmQ0xZt7RbYw3Hn5V",
            ),
            ("-----BEGIN PRIVATE KEY-----", "-----BEGIN PRIVATE KEY-----"),
            ("-BEGIN PRIVATE KEY-", "-BEGIN PRIVATE KEY-"),
        ] {
            assert_eq!(texts(text, &keys(text)), [expected], "{text}");
        }
    }

    #[test]
    fn ignores_words_paths_and_addresses() {
        for text in [
            "Donaudampfschifffahrtsgesellschaft",
            "src/components/navigation/SidebarHeader2.tsx",
            "/Users/jane/Documents/2024/05/17/report-final-v2.pdf",
            "https://example.org/articles/2023/11/04/how-to-grow-tomatoes",
            "example.org/550e8400-e29b-41d4-a716-446655440000",
            "Screenshot-2024-05-17-at-12.30.45.png",
            "IMG_20240517_123045_HDR_COPY.jpg",
            "x86_64-apple-darwin23.1.0-release",
            "MacBookProWithRetinaDisplay2023",
            "sk-learn-pipeline-and-more",
            "1234567890123456789012345678",
            "a8Fk29dLmQ0x",
            "--------------------------------",
        ] {
            assert_eq!(texts(text, &keys(text)), [""; 0], "{text}");
        }
    }

    #[test]
    fn finds_words_whatever_the_case() {
        let find = |text: &'static str, word: &str| texts(text, &words(text, &[word.to_string()]));
        assert_eq!(find("The ACME report", "acme"), ["ACME"]);
        assert_eq!(find("johnsmith, too", "smith"), ["johnsmith,"]);
        assert_eq!(find("Project BlueBird is late", "blue bird"), ["BlueBird"]);
        assert_eq!(find("Ziirich ZÜRICH", "zürich"), ["ZÜRICH"]);
        assert_eq!(find("Mi1ler and Miller", "miller"), ["Mi1ler", "Miller"]);
        assert_eq!(find("a bit of oil", "oi1"), [""; 0]);
        assert_eq!(find("nothing here", " "), [""; 0]);
    }
}
