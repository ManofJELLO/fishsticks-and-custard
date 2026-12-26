//! English numbers in words, for Supertonic. It reads "250" and "15:30" well,
//! but two of its ten voices said "$1,250.99" as "1,050.99", and "0.33.0" came
//! out as nonsense (2026-12-26). So amounts, decimals, versions and numbers
//! with commas are written out for it. Piper's voices don't need this:
//! espeak-ng does it for them.

/// `text` with those numbers in words, and the rest as it was.
pub fn in_words(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        // "$1.2 million" is said "one point two million dollars".
        let next = words.get(i + 1).copied().unwrap_or("");
        let size = next.trim_end_matches(|c: char| !c.is_alphanumeric());
        let size = Some(size).filter(|s| ["hundred", "thousand", "million", "billion", "trillion"].contains(s));
        match word(words[i], size) {
            Some((said, true)) => {
                out.push(format!("{said}{}", &next[size.map_or(0, str::len)..]));
                i += 1;
            }
            Some((said, false)) => out.push(said),
            None => out.push(words[i].to_string()),
        }
        i += 1;
    }
    out.join(" ")
}

/// One word of the text, if it's a number to write out, and whether that took
/// in the `size` after it.
fn word(word: &str, size: Option<&str>) -> Option<(String, bool)> {
    let start = word.find(|c: char| c.is_ascii_digit() || "$£€-−".contains(c))?;
    let (before, rest) = word.split_at(start);
    if !before.chars().all(|c| "(\"'“‘[".contains(c)) {
        return None;
    }
    let less = rest.strip_prefix(['-', '−']);
    let rest = less.unwrap_or(rest);
    let money = ["$", "£", "€"].into_iter().find(|c| rest.starts_with(c));
    let rest = &rest[money.map_or(0, str::len)..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || ",.".contains(c))).unwrap_or(rest.len());
    // "3.5." and "1,000," end a sentence or a clause.
    let number = rest[..end].trim_end_matches([',', '.']);
    let after = &rest[number.len()..];
    let parts: Vec<&str> = number.split('.').collect();
    let whole = whole(parts[0])?;
    if parts[1..].iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    if money.is_none() && parts.len() == 1 && !number.contains(',') {
        return None;
    }
    // What's joined on: "%", or a unit as in "6.5GB". Not "3.5-4.0" or "1.5x2".
    let joined = after.trim_end_matches(|c: char| !(c.is_alphanumeric() || c == '%'));
    let end = &after[joined.len()..];
    let unit = match joined {
        "" => String::new(),
        "%" => " percent".into(),
        u if u.chars().all(char::is_alphabetic) => format!(" {u}"),
        _ => return None,
    };
    let digits = |p: &str| p.bytes().map(|b| ONES[(b - b'0') as usize]).collect::<Vec<_>>().join(" ");
    let mut took = false;
    let said = match (money, &parts[1..]) {
        (Some(m), decimals) if decimals.len() <= 1 => {
            let (one, many, small) = match m {
                "$" => ("dollar", "dollars", "cent"),
                "£" => ("pound", "pounds", "penny"),
                _ => ("euro", "euros", "cent"),
            };
            match decimals {
                [cents] if cents.len() == 2 && size.is_none() && unit.is_empty() => {
                    let (n, main) = (cents.parse().ok()?, format!("{} {}", spell(whole), if whole == 1 { one } else { many }));
                    let small = match (n, small) {
                        (1, s) => s.to_string(),
                        (_, "penny") => "pence".into(),
                        (_, s) => format!("{s}s"),
                    };
                    match (whole, n) {
                        (_, 0) => main,
                        (0, _) => format!("{} {small}", spell(n)),
                        _ => format!("{main} and {} {small}", spell(n)),
                    }
                }
                _ => {
                    took = size.is_some();
                    let point = decimals.first().map_or(String::new(), |d| format!(" point {}", digits(d)));
                    let size = size.map_or(String::new(), |s| format!(" {s}"));
                    // "$5k", "$3m".
                    let (unit, rest) = match joined {
                        "k" | "K" => (" thousand", ""),
                        "m" | "M" => (" million", ""),
                        "b" | "bn" | "B" => (" billion", ""),
                        _ => ("", unit.as_str()),
                    };
                    let name = if whole == 1 && point.is_empty() && size.is_empty() && unit.is_empty() { one } else { many };
                    format!("{}{point}{size}{unit} {name}{rest}", spell(whole))
                }
            }
        }
        (None, [decimals]) => format!("{} point {}{unit}", spell(whole), digits(decimals)),
        (None, []) => format!("{}{unit}", spell(whole)),
        // A version: "zero point thirty-three point zero".
        (None, more) => {
            let more: Option<Vec<String>> = more.iter().map(|p| Some(spell(self::whole(p)?))).collect();
            format!("{} point {}{unit}", spell(whole), more?.join(" point "))
        }
        _ => return None,
    };
    let minus = if less.is_some() { "minus " } else { "" };
    // The end comes after the size, which has its own.
    Some((format!("{before}{minus}{said}{end}"), took))
}

/// "1,250" or "1250", if that's what it is and it can be spelled.
fn whole(s: &str) -> Option<u64> {
    let mut groups = s.split(',');
    let first = groups.next()?;
    let commas = s.contains(',');
    if first.is_empty() || (commas && first.len() > 3) || groups.any(|g| g.len() != 3) || s.len() > 15 {
        return None;
    }
    s.replace(',', "").parse().ok().filter(|n| *n < 1_000_000_000_000)
}

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen",
    "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

fn spell(n: u64) -> String {
    let with = |n: u64, size: u64, name: &str, and: &str| {
        let head = format!("{} {name}", spell(n / size));
        match n % size {
            0 => head,
            rest if rest < 100 => format!("{head}{and} {}", spell(rest)),
            rest => format!("{head} {}", spell(rest)),
        }
    };
    match n {
        0..20 => ONES[n as usize].into(),
        20..100 if n.is_multiple_of(10) => TENS[n as usize / 10].into(),
        20..100 => format!("{}-{}", TENS[n as usize / 10], ONES[n as usize % 10]),
        100..1000 => with(n, 100, "hundred", " and"),
        1000..1_000_000 => with(n, 1000, "thousand", " and"),
        1_000_000..1_000_000_000 => with(n, 1_000_000, "million", " and"),
        _ => with(n, 1_000_000_000, "billion", " and"),
    }
}

#[cfg(test)]
mod tests {
    use super::in_words;

    #[test]
    fn numbers_it_misreads_are_written_out() {
        for (text, want) in [
            ("It costs $1,250.99 a year.", "It costs one thousand two hundred and fifty dollars and ninety-nine cents a year."),
            ("About £80, or €1.", "About eighty pounds, or one euro."),
            ("£0.05 or £2.01", "five pence or two pounds and one penny"),
            ("$12.00!", "twelve dollars!"),
            ("a $1.2 million, $5k and ($300 billion) deal", "a one point two million dollars, five thousand dollars and (three hundred billion dollars) deal"),
            ("Version 0.33.0 is out", "Version zero point thirty-three point zero is out"),
            ("It has 6.5 GB, 6.5GB, and 3.05%.", "It has six point five GB, six point five GB, and three point zero five percent."),
            ("1,000,001 people, -2.5 degrees", "one million and one people, minus two point five degrees"),
            ("Pi is 3.14.", "Pi is three point one four."),
        ] {
            assert_eq!(in_words(text), want);
        }
    }

    #[test]
    fn the_rest_stays() {
        for text in [
            "At 15:30 on 14 March 2026, 45 minutes, 20% less",
            "main.rs, v1.2, 3.5-4.0, 1,2,3 and 12,34",
            "a - b, $PATH, $, -, -v and 10th",
            "99999999999999999999.5",
            "",
        ] {
            assert_eq!(in_words(text), text);
        }
    }
}
