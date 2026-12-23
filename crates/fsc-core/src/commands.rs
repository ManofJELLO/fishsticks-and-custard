//! Short things said to the assistant itself rather than to the agent:
//! "stop", "louder", "say that again". Each is a fixed phrase, and only the
//! whole of what was said counts ("how do I stop a timer?" goes to the
//! agent), with fillers and "please" either side left out. English's work
//! in every language, as many people say "stop" whatever they speak.

use crate::lang;

/// A spoken command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpokenCommand {
    /// Stop the reply (and the agent's turn).
    Stop,
    /// Hold the reply where it is, until `Resume`.
    Pause,
    Resume,
    /// Say the last reply again.
    Repeat,
    Louder,
    Quieter,
    Faster,
    Slower,
    NewConversation,
    /// End the voice conversation.
    HangUp,
    /// Mute the wake word.
    Mute,
}

/// In `Phrases` order.
const ALL: [SpokenCommand; 11] = [
    SpokenCommand::Stop,
    SpokenCommand::Pause,
    SpokenCommand::Resume,
    SpokenCommand::Repeat,
    SpokenCommand::Louder,
    SpokenCommand::Quieter,
    SpokenCommand::Faster,
    SpokenCommand::Slower,
    SpokenCommand::NewConversation,
    SpokenCommand::HangUp,
    SpokenCommand::Mute,
];

/// A language's phrases for each command (in `ALL`'s order), and the polite
/// words that can go either side of one ("please", "thanks").
struct Phrases {
    code: &'static str,
    commands: [&'static [&'static str]; 11],
    polite: &'static [&'static str],
}

#[rustfmt::skip]
const TABLE: &[Phrases] = &[
    Phrases { code: "en", polite: &["please", "thanks", "thank you"], commands: [
        &["stop", "stop it", "stop talking", "cancel", "enough", "that's enough", "quiet", "be quiet", "shut up", "never mind", "nevermind"],
        &["pause", "wait", "wait a moment", "wait a second", "wait a minute", "hold on", "hang on", "one moment", "one second", "just a moment", "just a second", "hold it"],
        &["go on", "continue", "carry on", "keep going", "resume", "go ahead", "you can continue"],
        &["repeat", "repeat that", "say that again", "say it again", "again", "come again", "pardon", "sorry what", "what did you say"],
        &["louder", "speak up", "volume up", "a bit louder", "turn it up"],
        &["quieter", "softer", "volume down", "not so loud", "a bit quieter", "turn it down"],
        &["faster", "speak faster", "talk faster", "speed up", "a bit faster"],
        &["slower", "speak slower", "talk slower", "slow down", "a bit slower"],
        &["new conversation", "new chat", "new topic", "fresh start", "start a new conversation"],
        &["hang up", "goodbye", "bye", "bye bye", "that's all", "end the conversation", "end conversation", "we're done"],
        &["mute", "mute yourself", "mute the wake word", "go to sleep"],
    ]},
    Phrases { code: "de", polite: &["bitte", "danke", "mal", "jetzt", "doch"], commands: [
        &["stopp", "halt", "aufhören", "hör auf", "sei still", "ruhe", "genug", "abbrechen", "vergiss es", "schluss"],
        &["pause", "warte", "warte mal", "moment", "einen moment", "warte kurz", "kurz warten", "sekunde", "eine sekunde"],
        &["weiter", "mach weiter", "weitermachen", "fortfahren", "sprich weiter"],
        &["wiederhole", "wiederholen", "nochmal", "noch mal", "noch einmal", "wie bitte", "was hast du gesagt", "sag das nochmal"],
        &["lauter", "sprich lauter", "etwas lauter"],
        &["leiser", "sprich leiser", "etwas leiser"],
        &["schneller", "sprich schneller", "etwas schneller"],
        &["langsamer", "sprich langsamer", "etwas langsamer"],
        &["neues gespräch", "neuer chat", "neues thema"],
        &["auflegen", "tschüss", "tschüs", "auf wiedersehen", "das wars", "das war's", "gespräch beenden"],
        &["stumm", "stummschalten", "geh schlafen"],
    ]},
    Phrases { code: "fr", polite: &["s'il te plaît", "s'il vous plaît", "stp", "merci", "maintenant"], commands: [
        &["arrête", "arrête-toi", "arrêtez", "stoppe", "tais-toi", "silence", "ça suffit", "assez", "annule", "laisse tomber"],
        &["attends", "attendez", "une seconde", "un instant", "un moment", "attends un peu"],
        &["continue", "continuez", "vas-y", "reprends", "poursuis"],
        &["répète", "répétez", "encore", "encore une fois", "pardon", "tu peux répéter", "redis"],
        &["plus fort", "parle plus fort", "monte le son"],
        &["moins fort", "plus doucement", "parle moins fort", "baisse le son"],
        &["plus vite", "parle plus vite", "accélère"],
        &["moins vite", "plus lentement", "parle plus lentement", "ralentis"],
        &["nouvelle conversation", "nouveau sujet", "nouvelle discussion"],
        &["raccroche", "au revoir", "c'est tout", "fin de la conversation"],
        &["muet", "sourdine", "mets-toi en sourdine", "coupe le micro"],
    ]},
    Phrases { code: "es", polite: &["por favor", "gracias", "ahora"], commands: [
        &["para", "detente", "alto", "basta", "cállate", "silencio", "cancela", "ya está", "déjalo", "olvídalo"],
        &["pausa", "espera", "un momento", "un segundo", "espera un momento", "momento"],
        &["sigue", "continúa", "adelante", "sigue hablando"],
        &["repite", "repítelo", "otra vez", "de nuevo", "perdón", "qué dijiste", "repite eso"],
        &["más alto", "más fuerte", "habla más alto", "sube el volumen"],
        &["más bajo", "más suave", "habla más bajo", "baja el volumen"],
        &["más rápido", "habla más rápido"],
        &["más despacio", "más lento", "habla más despacio"],
        &["nueva conversación", "nuevo tema", "nuevo chat"],
        &["cuelga", "adiós", "eso es todo", "terminar la conversación", "hasta luego"],
        &["silencia", "silénciate", "duérmete"],
    ]},
    Phrases { code: "it", polite: &["per favore", "grazie", "ora", "adesso"], commands: [
        &["basta", "fermati", "ferma", "smettila", "silenzio", "zitto", "stai zitto", "annulla", "lascia stare", "lascia perdere"],
        &["pausa", "aspetta", "un momento", "un attimo", "un secondo", "aspetta un attimo"],
        &["continua", "vai avanti", "prosegui", "avanti"],
        &["ripeti", "ripetilo", "di nuovo", "ancora", "ancora una volta", "cosa hai detto"],
        &["più forte", "alza il volume", "parla più forte"],
        &["più piano", "più basso", "abbassa il volume", "parla più piano"],
        &["più veloce", "parla più veloce", "più in fretta"],
        &["più lento", "più lentamente", "parla più lentamente", "rallenta"],
        &["nuova conversazione", "nuovo argomento", "nuova chat"],
        &["riaggancia", "arrivederci", "ciao ciao", "è tutto", "fine conversazione"],
        &["muto", "silenzia", "disattiva il microfono", "vai a dormire"],
    ]},
    Phrases { code: "pt", polite: &["por favor", "obrigado", "obrigada", "agora"], commands: [
        &["para", "pare", "chega", "cala a boca", "silêncio", "cancela", "cancelar", "esquece", "deixa pra lá"],
        &["pausa", "espera", "espere", "um momento", "um segundo", "só um momento", "peraí"],
        &["continua", "continue", "pode continuar", "segue", "vai em frente", "prossiga"],
        &["repete", "repita", "de novo", "outra vez", "o que você disse", "repete isso"],
        &["mais alto", "fala mais alto", "aumenta o volume"],
        &["mais baixo", "fala mais baixo", "diminui o volume", "abaixa o volume"],
        &["mais rápido", "fala mais rápido"],
        &["mais devagar", "mais lento", "fala mais devagar"],
        &["nova conversa", "novo assunto", "novo chat"],
        &["desliga", "tchau", "adeus", "é só isso", "só isso", "encerrar a conversa"],
        &["mudo", "silencia", "fica mudo", "vai dormir"],
    ]},
    Phrases { code: "nl", polite: &["alsjeblieft", "alstublieft", "dank je", "bedankt", "nu"], commands: [
        &["stoppen", "hou op", "ophouden", "genoeg", "stil", "wees stil", "annuleer", "laat maar", "laat maar zitten"],
        &["pauze", "wacht", "wacht even", "momentje", "een moment", "even wachten", "seconde"],
        &["ga door", "ga verder", "verder", "doorgaan", "ga maar door"],
        &["herhaal", "herhaal dat", "nog een keer", "nog eens", "opnieuw", "wat zei je", "sorry wat"],
        &["harder", "luider", "spreek harder", "volume omhoog"],
        &["zachter", "stiller", "spreek zachter", "volume omlaag"],
        &["sneller", "spreek sneller", "praat sneller"],
        &["langzamer", "spreek langzamer", "praat langzamer"],
        &["nieuw gesprek", "nieuw onderwerp"],
        &["ophangen", "hang op", "doei", "tot ziens", "dat was het", "dat is alles", "gesprek beëindigen"],
        &["dempen", "ga slapen"],
    ]},
    Phrases { code: "pl", polite: &["proszę", "dzięki", "dziękuję", "teraz"], commands: [
        &["przestań", "zatrzymaj się", "stój", "dość", "wystarczy", "cisza", "bądź cicho", "anuluj", "nieważne"],
        &["pauza", "czekaj", "poczekaj", "zaczekaj", "chwila", "chwileczkę", "moment", "sekundę"],
        &["dalej", "kontynuuj", "mów dalej", "wznów"],
        &["powtórz", "powtórz to", "jeszcze raz", "co mówiłeś", "słucham", "przepraszam co"],
        &["głośniej", "mów głośniej", "podgłośnij"],
        &["ciszej", "mów ciszej", "przycisz"],
        &["szybciej", "mów szybciej"],
        &["wolniej", "mów wolniej", "zwolnij"],
        &["nowa rozmowa", "nowy temat"],
        &["rozłącz się", "do widzenia", "pa", "to wszystko", "koniec", "zakończ rozmowę"],
        &["wycisz", "wycisz się", "idź spać"],
    ]},
    Phrases { code: "sv", polite: &["tack", "snälla", "nu"], commands: [
        &["stopp", "sluta", "tyst", "var tyst", "håll tyst", "det räcker", "räcker", "avbryt", "strunta i det", "glöm det"],
        &["paus", "vänta", "vänta lite", "ett ögonblick", "en sekund"],
        &["fortsätt", "fortsätt prata", "gå vidare", "kör vidare"],
        &["upprepa", "igen", "en gång till", "säg det igen", "vad sa du", "förlåt"],
        &["högre", "prata högre", "höj volymen"],
        &["tystare", "lägre", "prata tystare", "sänk volymen"],
        &["snabbare", "prata snabbare", "fortare"],
        &["långsammare", "prata långsammare", "saktare"],
        &["ny konversation", "nytt samtal", "nytt ämne"],
        &["lägg på", "hejdå", "hej då", "adjö", "det var allt", "avsluta samtalet"],
        &["stäng av ljudet", "ljud av", "tysta"],
    ]},
    Phrases { code: "da", polite: &["tak", "venligst", "nu"], commands: [
        &["stands", "hold op", "hold mund", "ti stille", "nok", "det er nok", "annuller", "glem det", "lad være"],
        &["vent", "vent lidt", "et øjeblik", "et sekund", "øjeblik"],
        &["fortsæt", "bliv ved", "videre", "fortsæt bare"],
        &["gentag", "igen", "en gang til", "sig det igen", "hvad sagde du", "undskyld hvad"],
        &["højere", "tal højere", "skru op"],
        &["lavere", "tal lavere", "skru ned"],
        &["hurtigere", "tal hurtigere"],
        &["langsommere", "tal langsommere", "sæt farten ned"],
        &["ny samtale", "nyt emne"],
        &["læg på", "farvel", "hej hej", "det var det", "det var alt", "afslut samtalen"],
        &["slå lyden fra", "lydløs"],
    ]},
    Phrases { code: "no", polite: &["takk", "vær så snill", "nå"], commands: [
        &["stopp", "slutt", "hold opp", "vær stille", "hold kjeft", "nok", "det holder", "avbryt", "glem det"],
        &["vent", "vent litt", "et øyeblikk", "ett sekund", "et sekund"],
        &["fortsett", "fortsett bare", "gå videre", "videre"],
        &["gjenta", "igjen", "en gang til", "si det igjen", "hva sa du", "unnskyld hva"],
        &["høyere", "snakk høyere", "skru opp"],
        &["lavere", "snakk lavere", "skru ned"],
        &["raskere", "fortere", "snakk fortere"],
        &["saktere", "langsommere", "snakk saktere"],
        &["ny samtale", "nytt emne"],
        &["legg på", "ha det", "ha det bra", "hadet", "det var alt", "avslutt samtalen"],
        &["demp", "slå av lyden", "lydløs"],
    ]},
    Phrases { code: "fi", polite: &["kiitos", "ole hyvä", "nyt"], commands: [
        &["lopeta", "seis", "pysähdy", "hiljaa", "ole hiljaa", "riittää", "peruuta", "anna olla", "unohda"],
        &["tauko", "odota", "hetki", "odota hetki", "hetkinen", "sekunti"],
        &["jatka", "jatka vain", "jatketaan", "mene eteenpäin"],
        &["toista", "uudestaan", "vielä kerran", "sano uudestaan", "mitä sanoit", "anteeksi mitä"],
        &["kovemmin", "kovempaa", "puhu kovemmin", "lisää ääntä"],
        &["hiljempaa", "puhu hiljempaa", "vähemmän ääntä"],
        &["nopeammin", "puhu nopeammin"],
        &["hitaammin", "puhu hitaammin"],
        &["uusi keskustelu", "uusi aihe"],
        &["lopeta puhelu", "näkemiin", "heippa", "siinä kaikki", "lopeta keskustelu"],
        &["mykistä", "mykistä itsesi"],
    ]},
    Phrases { code: "cs", polite: &["prosím", "díky", "děkuji", "teď"], commands: [
        &["přestaň", "zastav", "dost", "stačí", "ticho", "buď zticha", "zruš", "nech to být", "zapomeň na to"],
        &["pauza", "počkej", "moment", "chvilku", "vteřinku", "počkej chvilku"],
        &["pokračuj", "dál", "mluv dál"],
        &["zopakuj", "opakuj", "znovu", "ještě jednou", "co jsi říkal"],
        &["hlasitěji", "nahlas", "mluv hlasitěji", "zesil"],
        &["tišeji", "potichu", "mluv tišeji", "ztlum"],
        &["rychleji", "mluv rychleji"],
        &["pomaleji", "mluv pomaleji", "zpomal"],
        &["nová konverzace", "nové téma"],
        &["zavěs", "na shledanou", "to je vše", "to je všechno", "konec", "ukonči konverzaci"],
        &["vypni zvuk", "vypni mikrofon", "jdi spát"],
    ]},
    Phrases { code: "ru", polite: &["пожалуйста", "спасибо", "сейчас"], commands: [
        &["стоп", "стой", "хватит", "перестань", "замолчи", "тихо", "отмена", "отмени", "забудь", "довольно", "прекрати"],
        &["пауза", "подожди", "погоди", "секунду", "минутку", "одну секунду", "момент", "секундочку"],
        &["продолжай", "дальше", "давай дальше", "продолжи", "продолжайте"],
        &["повтори", "повтори это", "ещё раз", "снова", "что ты сказал", "что что", "прости что"],
        &["громче", "говори громче", "погромче"],
        &["тише", "говори тише", "потише"],
        &["быстрее", "говори быстрее", "побыстрее"],
        &["медленнее", "говори медленнее", "помедленнее"],
        &["новый разговор", "новая тема"],
        &["положи трубку", "пока", "до свидания", "это всё", "закончим разговор", "заверши разговор"],
        &["выключи звук", "без звука", "отключи микрофон", "иди спать"],
    ]},
    Phrases { code: "uk", polite: &["будь ласка", "дякую", "зараз"], commands: [
        &["стоп", "стій", "досить", "перестань", "замовкни", "тихо", "скасуй", "скасувати", "забудь", "припини", "годі"],
        &["пауза", "зачекай", "почекай", "секунду", "хвилинку", "момент", "одну секунду"],
        &["продовжуй", "далі", "давай далі", "продовжи"],
        &["повтори", "ще раз", "знову", "що ти сказав", "перепрошую що"],
        &["голосніше", "говори голосніше", "гучніше"],
        &["тихіше", "говори тихіше"],
        &["швидше", "говори швидше"],
        &["повільніше", "говори повільніше"],
        &["нова розмова", "нова тема"],
        &["поклади слухавку", "бувай", "до побачення", "па-па", "це все", "заверши розмову"],
        &["вимкни звук", "без звуку", "іди спати"],
    ]},
    Phrases { code: "tr", polite: &["lütfen", "teşekkürler", "sağol", "şimdi"], commands: [
        &["dur", "durdur", "yeter", "sus", "sessiz ol", "iptal", "iptal et", "boşver", "kes", "kes artık"],
        &["bekle", "bir saniye", "bir dakika", "dur bir saniye", "bir dakika bekle", "duraklat"],
        &["devam et", "devam", "sürdür", "devam edebilirsin"],
        &["tekrar et", "tekrarla", "bir daha", "tekrar", "ne dedin", "efendim", "pardon"],
        &["daha yüksek", "sesini yükselt", "daha yüksek sesle", "sesi aç"],
        &["daha alçak", "daha sessiz", "sesini alçalt", "sesi kıs"],
        &["daha hızlı", "hızlı konuş"],
        &["daha yavaş", "yavaş konuş", "yavaşla"],
        &["yeni konuşma", "yeni konu"],
        &["kapat", "görüşürüz", "hoşça kal", "güle güle", "bu kadar", "konuşmayı bitir"],
        &["sessize al", "sesi kapat", "uyu"],
    ]},
    Phrases { code: "hu", polite: &["kérlek", "légyszi", "köszönöm", "most"], commands: [
        &["állj", "elég", "hagyd abba", "fejezd be", "csend", "maradj csendben", "mégse", "felejtsd el"],
        &["szünet", "várj", "várj egy kicsit", "egy pillanat", "egy perc", "pillanat"],
        &["folytasd", "tovább", "csak folytasd"],
        &["ismételd meg", "ismét", "még egyszer", "újra", "mit mondtál", "tessék", "bocsánat"],
        &["hangosabban", "beszélj hangosabban", "hangosítsd fel"],
        &["halkabban", "beszélj halkabban", "halkítsd le"],
        &["gyorsabban", "beszélj gyorsabban"],
        &["lassabban", "beszélj lassabban"],
        &["új beszélgetés", "új téma"],
        &["tedd le", "viszlát", "viszontlátásra", "ennyi", "ennyi volt", "ez minden", "fejezd be a beszélgetést"],
        &["némítás", "némítsd el magad"],
    ]},
    Phrases { code: "ro", polite: &["te rog", "vă rog", "mersi", "mulțumesc", "acum"], commands: [
        &["oprește", "oprește-te", "gata", "ajunge", "taci", "liniște", "anulează", "lasă", "las-o baltă"],
        &["pauză", "așteaptă", "stai", "o clipă", "o secundă", "un moment", "stai puțin"],
        &["continuă", "mai departe", "mergi mai departe", "poți continua"],
        &["repetă", "încă o dată", "din nou", "ce ai spus", "poftim", "scuze ce"],
        &["mai tare", "vorbește mai tare", "dă mai tare"],
        &["mai încet", "vorbește mai încet", "dă mai încet"],
        &["mai repede", "vorbește mai repede"],
        &["mai rar", "mai lent", "vorbește mai rar"],
        &["conversație nouă", "o conversație nouă", "subiect nou"],
        &["închide", "la revedere", "pa", "asta e tot", "încheie conversația"],
        &["pune pe mut", "mut", "oprește sunetul"],
    ]},
    Phrases { code: "zh", polite: &["请", "吧", "啊", "呀", "嗯", "哦", "呃", "谢谢", "麻烦你"], commands: [
        &["停", "停止", "停下", "停下来", "别说了", "不要说了", "闭嘴", "安静", "够了", "取消", "算了"],
        &["暂停", "等等", "等一下", "等一等", "稍等", "稍等一下", "等会儿"],
        &["继续", "继续说", "接着说", "说下去", "往下说"],
        &["重复", "再说一遍", "再说一次", "重复一遍", "你说什么", "再来一遍"],
        &["大声点", "大声一点", "声音大一点", "调大音量", "大点声"],
        &["小声点", "小声一点", "声音小一点", "调小音量", "小点声"],
        &["快点", "快一点", "说快点", "说快一点"],
        &["慢点", "慢一点", "说慢点", "说慢一点"],
        &["新对话", "新的对话", "换个话题", "开始新对话"],
        &["挂断", "挂了", "再见", "拜拜", "就这样", "结束对话"],
        &["静音", "关掉声音", "去睡觉"],
    ]},
    Phrases { code: "ko", polite: &["제발", "좀", "지금"], commands: [
        &["멈춰", "그만", "그만해", "정지", "조용히 해", "조용히", "닥쳐", "취소", "됐어", "이제 그만"],
        &["잠깐", "잠깐만", "잠시만", "잠시만요", "일시정지", "일시 정지", "기다려"],
        &["계속", "계속해", "계속해 줘", "계속해요", "계속 말해"],
        &["다시", "다시 말해 줘", "다시 말해줘", "한 번 더", "반복", "뭐라고", "뭐라고요"],
        &["더 크게", "크게", "크게 말해 줘", "볼륨 올려"],
        &["더 작게", "작게", "작게 말해 줘", "볼륨 내려"],
        &["더 빨리", "빨리 말해 줘", "빠르게"],
        &["더 천천히", "천천히", "천천히 말해 줘", "느리게"],
        &["새 대화", "새로운 대화", "새 주제"],
        &["끊어", "전화 끊어", "안녕히 계세요", "잘 있어", "끝", "그게 다야", "대화 종료", "대화 끝"],
        &["음소거", "소리 꺼"],
    ]},
    Phrases { code: "hi", polite: &["कृपया", "प्लीज़", "धन्यवाद", "अब"], commands: [
        &["बंद करो", "बस", "बस करो", "चुप", "चुप रहो", "रद्द करो", "जाने दो", "स्टॉप", "रुक जाओ"],
        &["रुको", "एक मिनट", "एक सेकंड", "ज़रा रुको", "थोड़ा रुको", "पॉज़"],
        &["जारी रखो", "आगे बोलो", "बोलते रहो", "चलो आगे", "आगे"],
        &["फिर से", "दोहराओ", "फिर से बोलो", "एक बार और", "क्या कहा"],
        &["ज़ोर से", "और ज़ोर से", "आवाज़ बढ़ाओ", "ज़ोर से बोलो"],
        &["आवाज़ कम करो", "धीमी आवाज़ में", "आहिस्ता"],
        &["तेज़", "तेज़ बोलो", "जल्दी बोलो", "और तेज़"],
        &["धीरे", "धीरे बोलो", "धीरे धीरे", "और धीरे"],
        &["नई बातचीत", "नया विषय"],
        &["फ़ोन रखो", "अलविदा", "बाय", "बस इतना ही", "इतना ही", "बातचीत ख़त्म करो"],
        &["म्यूट", "म्यूट करो", "आवाज़ बंद करो", "सो जाओ"],
    ]},
    Phrases { code: "vi", polite: &["làm ơn", "nhé", "nha", "cảm ơn", "đi"], commands: [
        &["dừng lại", "dừng", "thôi", "im đi", "im lặng", "đủ rồi", "hủy", "huỷ", "hủy bỏ", "bỏ đi", "ngừng"],
        &["tạm dừng", "chờ đã", "đợi đã", "đợi chút", "chờ chút", "đợi một chút", "khoan đã"],
        &["tiếp tục", "nói tiếp", "cứ tiếp tục", "tiếp đi"],
        &["nhắc lại", "lặp lại", "nói lại", "một lần nữa", "bạn nói gì"],
        &["to hơn", "nói to hơn", "lớn hơn", "tăng âm lượng"],
        &["nhỏ hơn", "nói nhỏ hơn", "giảm âm lượng", "nhỏ lại"],
        &["nhanh hơn", "nói nhanh hơn"],
        &["chậm hơn", "nói chậm hơn", "chậm lại"],
        &["cuộc trò chuyện mới", "chủ đề mới", "trò chuyện mới"],
        &["cúp máy", "tạm biệt", "vậy thôi", "thế thôi", "kết thúc", "kết thúc cuộc trò chuyện"],
        &["tắt tiếng", "đi ngủ"],
    ]},
    Phrases { code: "id", polite: &["tolong", "dong", "ya", "deh", "terima kasih", "sekarang"], commands: [
        &["berhenti", "sudah", "cukup", "diam", "batal", "batalkan", "lupakan", "sudahlah"],
        &["tunggu", "tunggu sebentar", "sebentar", "jeda", "tunggu dulu"],
        &["lanjut", "lanjutkan", "teruskan", "terus"],
        &["ulangi", "ulang", "sekali lagi", "coba ulangi", "apa katamu", "apa tadi"],
        &["lebih keras", "lebih kencang", "keraskan", "keraskan suara"],
        &["lebih pelan", "pelankan", "pelankan suara", "kecilkan suara"],
        &["lebih cepat", "bicara lebih cepat"],
        &["lebih lambat", "pelan pelan", "bicara lebih lambat"],
        &["percakapan baru", "topik baru", "obrolan baru"],
        &["tutup", "sampai jumpa", "dadah", "selamat tinggal", "itu saja", "akhiri percakapan"],
        &["bisukan", "mode senyap"],
    ]},
];

/// A language written without spaces between words.
pub(crate) fn spaceless(language: &str) -> bool {
    matches!(language, "zh" | "ja" | "th")
}

/// Lower case, punctuation out, one space between words (none without
/// spaces), and the spellings whisper varies on made one.
pub(crate) fn normalise(text: &str, spaceless: bool) -> String {
    let t: String = lang::lower(text)
        .chars()
        .filter_map(|c| match c {
            '’' | '‘' | '`' | '\'' => Some('\''),
            'ё' => Some('е'),
            'ş' => Some('ș'),
            'ţ' => Some('ț'),
            '\u{093C}' => None, // Hindi's nukta, there or not
            c if c.is_whitespace() || c.is_ascii_punctuation() || "¿¡«»„“”…–—।॥，。！？、：；·".contains(c) => Some(' '),
            c => Some(c),
        })
        .collect();
    let words: Vec<&str> = t.split_whitespace().map(|w| w.trim_matches('\'')).filter(|w| !w.is_empty()).collect();
    words.join(if spaceless { "" } else { " " })
}

/// The command `n` (normalised) is, in `code`'s phrases.
fn phrase(n: &str, code: &str, spaceless: bool) -> Option<SpokenCommand> {
    let p = TABLE.iter().find(|p| p.code == code)?;
    p.commands.iter().zip(ALL).find_map(|(phrases, c)| phrases.iter().any(|w| normalise(w, spaceless) == n).then_some(c))
}

/// How to say `command` in `language` (its first phrase), to show as a hint.
pub fn say(command: SpokenCommand, language: &str) -> &'static str {
    let at = ALL.iter().position(|c| *c == command).unwrap_or(0);
    let words = |code: &str| TABLE.iter().find(|p| p.code == code).and_then(|p| p.commands[at].first().copied());
    words(language).or_else(|| words("en")).unwrap_or("")
}

/// What's said over and over in `n` ("stop stop stop"), said once.
fn once(n: &str, sp: bool) -> Option<String> {
    let parts: Vec<String> = if sp { n.chars().map(String::from).collect() } else { n.split(' ').map(String::from).collect() };
    let len = (1..=parts.len() / 2).find(|len| parts.len().is_multiple_of(*len) && parts.chunks(*len).all(|c| c == &parts[..*len]))?;
    Some(parts[..len].join(if sp { "" } else { " " }))
}

/// The command `text` is, all of it, in `language` (or English), with
/// fillers and polite words either side left out. Said twice it's the same.
pub fn heard(text: &str, language: &str) -> Option<SpokenCommand> {
    let sp = spaceless(language);
    let polite = |code: &str| TABLE.iter().find(|p| p.code == code).map_or(&[][..], |p| p.polite);
    // Without spaces, a filler can be the start of a word: only polite ones.
    let wake = |code: &str| if sp { &[][..] } else { lang::find(code).map_or(&[][..], |l| l.wake_fillers) };
    let mut fillers: Vec<String> = [language, "en"]
        .iter()
        .flat_map(|code| polite(code).iter().chain(wake(code)))
        .map(|w| normalise(w, sp))
        .filter(|w| !w.is_empty())
        .collect();
    fillers.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    let mut n = normalise(text, sp);
    loop {
        if n.is_empty() {
            return None;
        }
        if let Some(c) = phrase(&n, language, sp).or_else(|| phrase(&n, "en", sp)) {
            return Some(c);
        }
        if let Some(c) = once(&n, sp).and_then(|n| phrase(&n, language, sp).or_else(|| phrase(&n, "en", sp))) {
            return Some(c);
        }
        // One filler off either end, and try again.
        let before = n.clone();
        for f in &fillers {
            let (head, tail) = if sp { (f.clone(), f.clone()) } else { (format!("{f} "), format!(" {f}")) };
            if let Some(rest) = n.strip_prefix(&head).or_else(|| n.strip_suffix(&tail)) {
                n = rest.to_string();
                break;
            }
        }
        if n == before {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_phrases_only() {
        assert_eq!(heard("Stop.", "en"), Some(SpokenCommand::Stop));
        assert_eq!(heard("Okay, stop please.", "en"), Some(SpokenCommand::Stop));
        assert_eq!(heard("Hold on.", "en"), Some(SpokenCommand::Pause));
        assert_eq!(heard("Stop. Stop!", "en"), Some(SpokenCommand::Stop));
        assert_eq!(heard("Okay, never mind, never mind.", "en"), Some(SpokenCommand::Stop));
        assert_eq!(heard("停停停", "zh"), Some(SpokenCommand::Stop));
        assert_eq!(heard("Stop the stop.", "en"), None);
        assert_eq!(heard("Say that again?", "en"), Some(SpokenCommand::Repeat));
        assert_eq!(heard("Louder, please!", "en"), Some(SpokenCommand::Louder));
        assert_eq!(heard("New conversation.", "en"), Some(SpokenCommand::NewConversation));
        assert_eq!(heard("Start over.", "en"), None); // the task, maybe
        assert_eq!(heard("Thanks, goodbye.", "en"), Some(SpokenCommand::HangUp));
        assert_eq!(heard("How do I stop a timer?", "en"), None);
        assert_eq!(heard("Stop the music.", "en"), None);
        assert_eq!(heard("Please.", "en"), None);
        assert_eq!(heard("", "en"), None);
        // Other languages, and English in them.
        assert_eq!(heard("Lauter, bitte.", "de"), Some(SpokenCommand::Louder));
        assert_eq!(heard("Stop!", "de"), Some(SpokenCommand::Stop));
        assert_eq!(heard("Arrête-toi.", "fr"), Some(SpokenCommand::Stop));
        assert_eq!(heard("Plus fort, s’il te plaît.", "fr"), Some(SpokenCommand::Louder));
        assert_eq!(heard("Ещё раз.", "ru"), Some(SpokenCommand::Repeat));
        assert_eq!(heard("Еще раз", "ru"), Some(SpokenCommand::Repeat));
        assert_eq!(heard("Opreşte-te!", "ro"), Some(SpokenCommand::Stop));
        assert_eq!(heard("İptal.", "tr"), Some(SpokenCommand::Stop));
        assert_eq!(heard("ज़ोर से बोलो।", "hi"), Some(SpokenCommand::Louder));
        assert_eq!(heard("जोर से बोलो", "hi"), Some(SpokenCommand::Louder));
        // Without spaces.
        assert_eq!(heard("请大声一点。", "zh"), Some(SpokenCommand::Louder));
        assert_eq!(heard("停！", "zh"), Some(SpokenCommand::Stop));
        assert_eq!(heard("你说什么？", "zh"), Some(SpokenCommand::Repeat));
        assert_eq!(heard("停车场在哪里？", "zh"), None);
    }

    /// Every language has its phrases, and none means two things (with
    /// English's too, as they're heard in every language).
    #[test]
    fn phrases_are_unambiguous() {
        for l in &lang::LANGUAGES {
            assert!(TABLE.iter().any(|p| p.code == l.code), "no commands for {}", l.code);
        }
        for p in TABLE {
            let sp = spaceless(p.code);
            let mut seen = std::collections::HashMap::new();
            for code in [p.code, "en"] {
                let t = TABLE.iter().find(|t| t.code == code).unwrap();
                for (phrases, c) in t.commands.iter().zip(ALL) {
                    for w in *phrases {
                        let n = normalise(w, sp);
                        assert!(!n.is_empty(), "{}: empty {w:?}", p.code);
                        if let Some(other) = seen.insert(n.clone(), c) {
                            assert_eq!(other, c, "{}: {w:?} is {other:?} and {c:?}", p.code);
                        }
                    }
                }
            }
        }
    }
}
