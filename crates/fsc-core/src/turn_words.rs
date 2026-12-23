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
/// question.) They're taken out of what's said (`without_thinking`), so none
/// may be a word in another language, but for "um": see `um_is_a_word`.
const THINKING: &[&str] = &[
    "um", "umm", "uh", "uhm", "hmm", "hm", "äh", "ähm", "öhm", "euh", "heu", "ehm", "eee", "yyy", "ăă", "îm", "ıı", "э", "эм", "ээ",
    "ờ", "ừm", "उम", "अं", "음",
];

/// Thinking sounds that are words elsewhere: German "er" (he), Danish and
/// Norwegian "er" (is), Russian "ем" (I eat); and how whisper spells some
/// in English ("Hum.", "Ah." after a question).
const THINKING_IN: &[(&str, &[&str])] = &[("en", &["er", "erm", "hum", "ah"]), ("uk", &["ем"])];

/// "Um" is an everyday word in German ("um acht Uhr") and Portuguese ("um
/// minuto"), and may be in a language that isn't one of ours, or isn't known
/// ("auto"). Drawn out ("umm"), it's still a sound.
fn um_is_a_word(language: &str) -> bool {
    matches!(language, "de" | "pt") || lang::find(language).is_none()
}

/// A sound made while thinking, in `language` (whisper's code), drawn out
/// or not: "um", "Ummm", "hmmm", "uhh". `word` as written: "ER" is a
/// hospital's, and a tune is to "hum", where whisper writes the sound "Hum.".
pub fn is_thinking(word: &str, language: &str) -> bool {
    let initials = word.chars().count() > 1 && word.chars().all(char::is_uppercase);
    let word_too = matches!(word, "hum" | "err" | "Err") || (word.eq_ignore_ascii_case("um") && um_is_a_word(language));
    if initials || word_too {
        return false;
    }
    let word = lang::lower(word);
    let mut short = String::new();
    for c in word.chars() {
        if !short.ends_with(c) {
            short.push(c);
        }
    }
    let thinking = THINKING_IN.iter().find(|(code, _)| *code == language).map_or(&[][..], |(_, w)| *w);
    [word.as_str(), short.as_str()].iter().any(|w| THINKING.contains(w) || thinking.contains(w))
}

/// `text` without its thinking sounds, to show and send: "Um, what's the
/// weather like, um, in Paris?" is "What's the weather like, in Paris?".
/// Whisper writes them (its prompt asks it to), as they tell when someone
/// isn't finished (`ending`), but nobody wants them typed or sent. Nothing
/// is left of a transcript that's only "Um."
pub fn without_thinking(text: &str, language: &str) -> String {
    if language == "zh" {
        return text.to_string();
    }
    let mut out: Vec<String> = Vec::new();
    // A thinking sound began a sentence: the word after it does now.
    let mut capital = false;
    // The last one was a thinking sound: the comma before it ends nothing.
    let mut ended_thinking = false;
    for token in text.split_whitespace() {
        let word = token.trim_matches(|c: char| !lang::is_word_char(c));
        // "Hum a tune": the sound has a mark after it.
        let verb = word == "Hum" && token.ends_with(word);
        ended_thinking = !word.is_empty() && !verb && is_thinking(word, language);
        if !ended_thinking {
            let token = if std::mem::take(&mut capital) {
                let mut c = token.chars();
                c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
            } else {
                token.to_string()
            };
            out.push(token);
            continue;
        }
        let starts = out.last().is_none_or(|w| w.ends_with(['.', '?', '!']));
        capital |= starts && word.chars().next().is_some_and(char::is_uppercase);
        // The mark that ended it ends the word before: "like, um?" is
        // "like?". Not a trailing-off "um..." in the middle.
        let mark = token.chars().last().filter(|c| matches!(c, '.' | '?' | '!')).filter(|_| !token.ends_with(".."));
        if let (Some(mark), Some(prev)) = (mark, out.last_mut())
            && !prev.ends_with(['.', '?', '!'])
        {
            *prev = format!("{}{mark}", prev.trim_end_matches([',', ';', ':', '…']));
        }
    }
    // Vietnamese "ừm" is a sound, and on its own a yes.
    if out.is_empty() && lang::find(language).is_some_and(|l| l.answers.consent.contains(&bare(text).as_str())) {
        return text.to_string();
    }
    let mut text = out.join(" ");
    while ended_thinking && text.ends_with([',', ';', ':']) {
        text.pop();
    }
    text
}

/// `text` in lower case, without the marks around it.
fn bare(text: &str) -> String {
    lang::lower(text.trim_matches(|c: char| !lang::is_word_char(c)))
}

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
    let last = t.rsplit(|c: char| !lang::is_word_char(c)).find(|w| !w.is_empty()).unwrap_or("");
    if is_thinking(last, language) || (language == "zh" && t.trim_end_matches(|c: char| !lang::is_word_char(c)).ends_with(['嗯', '呃'])) {
        return Ending::Unfinished;
    }
    if t.ends_with(['?', '!', '？', '！']) {
        return Ending::Finished;
    }
    if t.ends_with(['…', ',', '，', '、', '-', '–', '—', ';', ':']) || t.ends_with("..") {
        return Ending::Unfinished;
    }
    let t = lang::lower(t.trim_end_matches(|c: char| !lang::is_word_char(c)));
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
    fn thinking_sounds_left_out() {
        let w = |t: &str| without_thinking(t, "en");
        assert_eq!(w("Um, what's the weather like, um, in Paris tomorrow?"), "What's the weather like, in Paris tomorrow?");
        assert_eq!(w("what's the weather going to be like, um?"), "what's the weather going to be like?");
        assert_eq!(w("Play some music by the Beatles, Hum."), "Play some music by the Beatles.");
        assert_eq!(w("What's the weather going to be like? Ah."), "What's the weather going to be like?");
        assert_eq!(w("Set a timer for, uhh... ten minutes."), "Set a timer for, ten minutes.");
        assert_eq!(w("Tell me a joke, ummm"), "Tell me a joke");
        assert_eq!(w("Um."), "");
        assert_eq!(w("Uh, hmm, er,"), "");
        // What's said isn't changed where there's none (a letter dictated).
        assert_eq!(w("Dear John,"), "Dear John,");
        // Words, not sounds.
        assert_eq!(w("Who is the umpire? Ahmed."), "Who is the umpire? Ahmed.");
        assert_eq!(without_thinking("Wo wohnt er?", "de"), "Wo wohnt er?");
        assert_eq!(without_thinking("Äh, wie spät ist es?", "de"), "Wie spät ist es?");
        // A sound in one language, a word in another (0.25.1 took these out).
        for (language, said) in [
            ("de", "Weck mich um sieben."),
            ("de", "Dreh dich um."),
            ("pt", "Coloque um temporizador de dez minutos."),
            ("auto", "Stell einen Wecker um acht Uhr."),
            ("en", "Where's the nearest ER?"),
            ("en", "Hum a tune for me."),
            ("en", "Can you hum?"),
            ("en", "To err is human."),
        ] {
            assert_eq!(without_thinking(said, language), said);
        }
        assert_eq!(without_thinking("Umm, weck mich um acht.", "de"), "Weck mich um acht.");
        assert_eq!(without_thinking("Ừm.", "vi"), "Ừm.");
        assert_eq!(without_thinking("Ừm, mấy giờ rồi?", "vi"), "Mấy giờ rồi?");
        assert!(is_thinking("Hmmm", "en") && is_thinking("uhh", "en") && !is_thinking("er", "de"));
    }

    #[test]
    fn endings() {
        assert_eq!(ending("Set a timer for", "en"), Ending::Unfinished);
        assert_eq!(ending("Set a timer for.", "en"), Ending::Unfinished);
        assert_eq!(ending("Set a timer for...", "en"), Ending::Unfinished);
        assert_eq!(ending("What's the weather like in, um", "en"), Ending::Unfinished);
        assert_eq!(ending("what's the weather going to be like, um?", "en"), Ending::Unfinished);
        assert_eq!(ending("It's cold, eh?", "en"), Ending::Finished);
        assert_eq!(ending("remind me to call my mother, Hum.", "en"), Ending::Unfinished);
        assert_eq!(ending("Can you turn on the kitchen lights? Ah.", "en"), Ending::Unfinished);
        assert_eq!(ending("tell me a joke about cats, ummm", "en"), Ending::Unfinished);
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
        assert_eq!(ending("Dreh dich um.", "de"), Ending::Unknown);
        assert_eq!(ending("Take me to the ER.", "en"), Ending::Unknown);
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
