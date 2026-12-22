//! Whether what was said so far, as transcribed, reads finished: the words'
//! half of telling when the user is done (the end-of-turn model hears the
//! voice's half). "Set a timer for" isn't finished however it's said; "Where
//! are you from?" is, though it ends the same way.

use crate::lang;

/// How a transcript ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// A question or exclamation mark: whisper heard it as finished.
    Finished,
    /// On a word that needs more after it ("the", "and", "um"), or trailing
    /// off ("…", ","): more is coming.
    Unfinished,
    /// Nothing either way (most sentences: a full stop).
    Unknown,
}

/// Sounds made while thinking, in any language: more is coming, even when
/// whisper puts a question mark after one. ("Eh?" isn't here: it can end a
/// question.) None may be a word that ends a sentence in another language.
const THINKING: &[&str] = &[
    "um", "umm", "uh", "uhm", "hmm", "hm", "äh", "ähm", "öhm", "euh", "heu", "ehm", "eee", "yyy", "ăă", "îm", "ıı", "э", "эм", "ээ",
    "ờ", "ừm", "उम", "अं", "음",
];

/// Thinking sounds that are words elsewhere: German "er" (he), Danish and
/// Norwegian "er" (is), Russian "ем" (I eat).
const THINKING_IN: &[(&str, &[&str])] = &[("en", &["er", "erm"]), ("uk", &["ем"])];

/// Per language, words a sentence doesn't end on: conjunctions, the
/// prepositions and articles that never end one. Not those that are also
/// pronouns or particles, which often do: German "das" ("Lösch das."),
/// "mit" ("Kommst du mit?"), French "le" ("Fais-le."), Swedish "av" ("Stäng
/// av."), "mine" ("To jest moje."). Short and sure rather than long: one
/// wrong here makes FSC wait longer for someone who was done. Languages not
/// here go by the model alone.
const DANGLING: &[(&str, &[&str])] = &[
    ("en", &["the", "a", "an", "and", "or", "but", "because", "of", "for", "with", "from", "about", "into", "than", "if", "my", "your", "our", "their"]),
    ("de", &["des", "und", "oder", "aber", "weil", "dass", "wenn", "von", "für", "zum", "zur"]),
    ("fr", &["l", "et", "ou", "mais", "parce", "que", "qu", "de", "d", "pour", "dans", "mon", "ma", "mes", "ton", "ta", "tes"]),
    ("es", &["el", "la", "los", "las", "y", "o", "pero", "porque", "que", "de", "del", "con", "para", "mi", "mis", "tu", "tus"]),
    ("it", &["il", "gli", "un", "e", "o", "ma", "perché", "che", "se", "di", "del", "della", "con", "per"]),
    ("pt", &["os", "e", "ou", "mas", "porque", "que", "se", "de", "do", "da", "com", "para", "meu", "minha", "hum", "éh", "ãh"]),
    ("nl", &["de", "en", "of", "maar", "omdat", "als", "met", "mijn", "jouw"]),
    ("sv", &["och", "eller", "men", "för att", "att", "min", "mitt", "öh"]),
    ("da", &["og", "eller", "men", "fordi", "at", "hvis", "min", "mit", "øh", "øhm"]),
    ("no", &["og", "eller", "men", "fordi", "at", "hvis", "min", "mitt", "øh"]),
    ("pl", &["i", "a", "albo", "lub", "ale", "bo", "że", "jeśli", "z", "ze", "dla"]),
    ("cs", &["a", "nebo", "ale", "protože", "že", "jestli", "s", "z", "pro"]),
    ("ru", &["и", "или", "но", "потому", "что", "чтобы", "если", "с", "со", "для", "ну"]),
    ("uk", &["і", "й", "та", "або", "але", "бо", "що", "щоб", "якщо", "з", "із", "для", "ну"]),
    ("ro", &["și", "sau", "dar", "pentru", "că", "dacă", "cu", "de", "din", "păi"]),
    ("hu", &["a", "az", "egy", "és", "vagy", "de", "mert", "hogy", "ha", "ö"]),
    ("fi", &["ja", "tai", "mutta", "koska", "että", "jos", "öö", "tota", "niinku"]),
    ("tr", &["ve", "veya", "ama", "çünkü", "ile", "eğer", "ee", "şey"]),
    ("id", &["dan", "atau", "tapi", "karena", "bahwa", "kalau", "jika", "dengan", "untuk", "dari", "yang", "anu"]),
    ("vi", &["và", "hoặc", "nhưng", "vì", "nếu", "với", "của"]),
    ("hi", &["और", "या", "लेकिन", "क्योंकि", "कि", "अगर", "के", "की", "का", "मेरा", "मेरी"]),
    ("ko", &["그리고", "그런데", "근데", "그래서", "하지만", "왜냐하면", "어", "저"]),
];

/// Chinese has no spaces: what a sentence doesn't end with.
const ZH_DANGLING: &[&str] =
    &["和", "跟", "但是", "可是", "因为", "所以", "然后", "还有", "而且", "或者", "如果", "那个", "就是", "嗯", "呃"];

/// How `text` (a transcript, in `language`, whisper's code) ends.
pub fn ending(text: &str, language: &str) -> Ending {
    let t = text.trim();
    let last = t.rsplit(|c: char| !lang::is_word_char(c)).find(|w| !w.is_empty()).unwrap_or("").to_lowercase();
    let thinking = THINKING_IN.iter().find(|(code, _)| *code == language).map_or(&[][..], |(_, w)| *w);
    if THINKING.contains(&last.as_str()) || thinking.contains(&last.as_str()) || (language == "zh" && t.trim_end_matches(|c: char| !lang::is_word_char(c)).ends_with(['嗯', '呃'])) {
        return Ending::Unfinished;
    }
    if t.ends_with(['?', '!', '？', '！']) {
        return Ending::Finished;
    }
    if t.ends_with(['…', ',', '，', '、', '-', '–', '—', ';', ':']) || t.ends_with("..") {
        return Ending::Unfinished;
    }
    let t = t.trim_end_matches(|c: char| !lang::is_word_char(c)).to_lowercase();
    if t.is_empty() {
        return Ending::Unknown;
    }
    if language == "zh" {
        let t = lang::simplified(&t);
        return if ZH_DANGLING.iter().any(|w| t.ends_with(w)) { Ending::Unfinished } else { Ending::Unknown };
    }
    let words = DANGLING.iter().find(|(code, _)| *code == language).map_or(&[][..], |(_, w)| *w);
    // The words at the end, one or two ("för att").
    let mut tail = t.rsplit(|c: char| !lang::is_word_char(c) && c != '\'').filter(|w| !w.is_empty());
    let last = tail.next().unwrap_or("");
    let two = tail.next().map(|w| format!("{w} {last}"));
    let dangling = words.iter().any(|w| *w == last || two.as_deref() == Some(*w));
    if dangling { Ending::Unfinished } else { Ending::Unknown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings() {
        assert_eq!(ending("Set a timer for", "en"), Ending::Unfinished);
        assert_eq!(ending("Set a timer for.", "en"), Ending::Unfinished);
        assert_eq!(ending("Set a timer for...", "en"), Ending::Unfinished);
        assert_eq!(ending("What's the weather like in, um", "en"), Ending::Unfinished);
        assert_eq!(ending("what's the weather going to be like, um?", "en"), Ending::Unfinished);
        assert_eq!(ending("It's cold, eh?", "en"), Ending::Finished);
        assert_eq!(ending("Wie spät ist es, ähm?", "de"), Ending::Unfinished);
        assert_eq!(ending("Add milk, eggs and", "en"), Ending::Unfinished);
        assert_eq!(ending("Tell me about the,", "en"), Ending::Unfinished);
        assert_eq!(ending("Where are you from?", "en"), Ending::Finished);
        assert_eq!(ending("What's it for?", "en"), Ending::Finished);
        assert_eq!(ending("Set a timer for ten minutes.", "en"), Ending::Unknown);
        assert_eq!(ending("Turn the lights on.", "en"), Ending::Unknown);
        assert_eq!(ending("", "en"), Ending::Unknown);
        assert_eq!(ending("Mach das Licht an und", "de"), Ending::Unfinished);
        assert_eq!(ending("Mach das Licht an.", "de"), Ending::Unknown);
        assert_eq!(ending("Jag vill, för att", "sv"), Ending::Unfinished);
        assert_eq!(ending("Я хочу узнать, ну", "ru"), Ending::Unfinished);
        assert_eq!(ending("今天天气怎么样，还有", "zh"), Ending::Unfinished);
        assert_eq!(ending("今天天气怎么样。", "zh"), Ending::Unknown);
        // Words that end a sentence elsewhere aren't thinking or dangling there.
        assert_eq!(ending("Wo wohnt er?", "de"), Ending::Finished);
        assert_eq!(ending("Ved du hvad klokken er?", "da"), Ending::Finished);
        assert_eq!(ending("I want to, er?", "en"), Ending::Unfinished);
        assert_eq!(ending("Я ем.", "ru"), Ending::Unknown);
        assert_eq!(ending("Lösch das.", "de"), Ending::Unknown);
        assert_eq!(ending("Kommst du mit", "de"), Ending::Unknown);
        assert_eq!(ending("Dis-le.", "fr"), Ending::Unknown);
        assert_eq!(ending("Stäng av.", "sv"), Ending::Unknown);
        assert_eq!(ending("Ik weet het.", "nl"), Ending::Unknown);
        assert_eq!(ending("To jest moje.", "pl"), Ending::Unknown);
        assert_eq!(ending("Quiero este.", "es"), Ending::Unknown);
        assert_eq!(ending("Mais si.", "fr"), Ending::Unknown);
        // A language without a list: only the marks count.
        assert_eq!(ending("Mitä kello on", "xx"), Ending::Unknown);
    }

    #[test]
    fn every_list_is_a_language() {
        for (code, words) in DANGLING {
            assert!(lang::find(code).is_some(), "{code}");
            for w in *words {
                assert_eq!(*w, w.to_lowercase(), "{code}: {w}");
                assert!(!THINKING.contains(w), "{code}: {w} is in THINKING");
            }
        }
        for (code, _) in THINKING_IN {
            assert!(lang::find(code).is_some(), "{code}");
        }
    }
}
