//! Things said while the agent works on something else. Most are the next
//! question, and wait their turn. Some are about what it's doing: "also
//! check Sunday", "actually, in Celsius". Those begin with a word or two
//! that says so, in the user's language.

use crate::commands::{normalise, spaceless};
use crate::lang;

/// By language, how something added to (or put right in) the last request
/// begins. A plain "and" isn't here: people start new questions with it.
#[rustfmt::skip]
const ADDING: &[(&str, &[&str])] = &[
    ("en", &["also", "and also", "oh and", "plus", "in addition", "one more thing", "actually", "i mean", "i meant", "make that"]),
    ("de", &["außerdem", "und auch", "auch noch", "ach und", "zusätzlich", "noch was", "noch etwas", "eigentlich", "ich meine", "ich meinte", "besser gesagt"]),
    ("fr", &["aussi", "et aussi", "en plus", "ah et", "encore une chose", "en fait", "finalement", "je veux dire", "je voulais dire", "ou plutôt"]),
    ("es", &["también", "y también", "además", "ah y", "una cosa más", "en realidad", "de hecho", "quiero decir", "quise decir", "mejor dicho"]),
    ("it", &["anche", "e anche", "inoltre", "ah e", "un'altra cosa", "in realtà", "anzi", "cioè", "volevo dire"]),
    ("pt", &["também", "e também", "além disso", "ah e", "mais uma coisa", "na verdade", "aliás", "quer dizer", "quis dizer"]),
    ("nl", &["ook", "en ook", "bovendien", "oh en", "nog iets", "eigenlijk", "ik bedoel", "ik bedoelde"]),
    ("pl", &["także", "też", "i jeszcze", "a i", "dodatkowo", "jeszcze jedno", "właściwie", "to znaczy", "miałem na myśli", "miałam na myśli"]),
    ("sv", &["också", "och även", "dessutom", "ja och", "en sak till", "egentligen", "faktiskt", "jag menar", "jag menade"]),
    ("da", &["også", "og også", "desuden", "nå og", "en ting til", "egentlig", "faktisk", "jeg mener", "jeg mente"]),
    ("no", &["også", "og også", "dessuten", "å og", "en ting til", "egentlig", "faktisk", "jeg mener", "jeg mente"]),
    ("fi", &["myös", "ja myös", "lisäksi", "ai niin ja", "vielä yksi asia", "oikeastaan", "itse asiassa", "tarkoitan", "tarkoitin"]),
    ("cs", &["taky", "také", "a taky", "a ještě", "navíc", "ještě něco", "vlastně", "chtěl jsem říct", "chtěla jsem říct", "měl jsem na mysli", "měla jsem na mysli"]),
    ("ru", &["также", "а также", "ещё", "и ещё", "кроме того", "вообще-то", "на самом деле", "точнее", "я имею в виду", "я имел в виду", "я имела в виду"]),
    ("uk", &["також", "а також", "ще", "і ще", "крім того", "взагалі-то", "насправді", "точніше", "я маю на увазі", "я мав на увазі", "я мала на увазі"]),
    ("tr", &["ayrıca", "bir de", "bir şey daha", "aslında", "yani", "demek istediğim"]),
    ("hu", &["továbbá", "és még", "meg még", "ezenkívül", "még valami", "valójában", "igazából", "úgy értem", "úgy értettem"]),
    ("ro", &["de asemenea", "și încă ceva", "în plus", "a și", "de fapt", "adică", "vreau să spun", "am vrut să spun"]),
    ("zh", &["还有", "另外", "对了还有", "再加上", "其实", "我是说", "我的意思是"]),
    ("ko", &["또", "또한", "아 그리고", "하나 더", "사실", "내 말은"]),
    ("hi", &["और हाँ", "और भी", "साथ ही", "इसके अलावा", "एक और बात", "असल में", "दरअसल", "मेरा मतलब"]),
    ("vi", &["ngoài ra", "thêm nữa", "còn nữa", "à và", "thật ra", "thực ra", "ý tôi là", "ý mình là"]),
    ("id", &["juga", "dan juga", "selain itu", "oh dan", "satu lagi", "sebenarnya", "maksud saya", "maksudku"]),
];

/// Whether `text`, said in `language` while the agent works, is more about
/// that ("also…", "actually…") rather than the next question. The word on
/// its own says nothing to add.
pub fn adds(text: &str, language: &str) -> bool {
    let sp = spaceless(language);
    let Some((_, phrases)) = ADDING.iter().find(|(code, _)| *code == language) else { return false };
    let begins = |n: &str, w: &str| {
        let w = normalise(w, sp);
        n.strip_prefix(&w).is_some_and(|rest| if sp { !rest.is_empty() } else { rest.starts_with(' ') })
    };
    let fillers = lang::find(language).map_or(&[][..], |l| l.wake_fillers);
    let mut n = normalise(text, sp);
    loop {
        if phrases.iter().any(|w| begins(&n, w)) {
            return true;
        }
        // "Oh, also…", "Hey, actually…".
        let Some(f) = fillers.iter().find(|f| !sp && begins(&n, f)) else { return false };
        n = n[normalise(f, sp).len()..].trim_start().to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_about_it_or_the_next_question() {
        for t in ["Also check Sunday.", "Actually, in Celsius.", "Oh, and also the wind.", "Hey, actually make it Paris.", "I meant tomorrow."] {
            assert!(adds(t, "en"), "{t}");
        }
        for t in ["What time is it?", "And what's the capital of Peru?", "Also.", "Actually...", "Alsop is a surname.", "Is it also raining?", ""] {
            assert!(!adds(t, "en"), "{t}");
        }
        // English's "also" is German for "so".
        assert!(!adds("Also, wie spät ist es?", "de"));
        assert!(adds("Außerdem noch für Sonntag.", "de"));
        assert!(adds("还有明天的天气", "zh") && !adds("还有", "zh"));
        // A plain "and" begins the next question.
        assert!(!adds("और पेरू की राजधानी क्या है?", "hi") && adds("और हाँ, रविवार भी देखो", "hi"));
        assert!(!adds("그리고 페루의 수도는 어디야?", "ko") && adds("아 그리고 일요일도 확인해줘", "ko"));
        assert!(adds("Ещё проверь воскресенье", "ru"));
    }

    #[test]
    fn every_language_has_some() {
        for l in &lang::LANGUAGES {
            let (_, phrases) = ADDING.iter().find(|(code, _)| *code == l.code).unwrap_or_else(|| panic!("{}", l.code));
            for p in *phrases {
                // None is taken for a command first.
                assert_eq!(crate::commands::heard(p, l.code), None, "{}: {p}", l.code);
                assert!(adds(&format!("{p} x"), l.code), "{}: {p}", l.code);
            }
        }
    }
}
