//! Talking over a reply: the mic kept open while FSC speaks, what's heard
//! over it, and whether that was a nod, a stop word, or the user going on.

#[allow(clippy::wildcard_imports)]
use super::*;

/// The mic kept open after an utterance until the spoken reply has
/// finished. On Bluetooth headsets, closing the mic flips the headset back
/// to its playback-only profile, which removes the audio device the reply
/// is about to play on. Holding the mic also makes a follow-up question
/// start instantly. Meanwhile it listens for the wake phrase (barge-in).
pub(crate) struct Held {
    pub(crate) mic: Mic,
    pub(crate) since: Instant,
    pub(crate) det: WakeDetector,
    /// What the mic heard since our own speech went quiet (most recent
    /// `AFTER_SPEECH_MAX`). A follow-up starts with it: people answer the
    /// moment the reply ends, before the UI has asked to listen.
    pub(crate) after_speech: VecDeque<f32>,
    /// And before that, as our speech ended.
    pub(crate) tail: Tail,
    /// Our speech has played while this mic was held. Until it has, nothing
    /// is kept: what's said while the agent works isn't an answer to it.
    pub(crate) spoke: bool,
}

impl Held {
    pub(crate) fn new(mic: Mic) -> Self {
        Self { mic, since: Instant::now(), det: WakeDetector::default(), after_speech: VecDeque::new(), tail: Tail::default(), spoke: false }
    }

    /// The mic, and what a follow-up starts with: what it heard since our
    /// speech went quiet, from before that if the user was speaking by then.
    pub(crate) fn into_early(self) -> (Mic, Early) {
        let (voice, over) = self.tail.voice();
        let mut audio = voice.to_vec();
        audio.extend(self.after_speech);
        (self.mic, Early { audio, over, unsure: self.tail.theirs })
    }
}

/// What a follow-up starts with.
#[derive(Default)]
pub(crate) struct Early {
    pub(crate) audio: Vec<f32>,
    /// This much of it was over our speech: some of our words are in there.
    pub(crate) over: usize,
    /// It may have been a nod to our speech, or our own voice.
    pub(crate) unsure: bool,
}

/// What the mic heard as our speech ended: maybe the last of our own voice
/// coming back (`ECHO_GUARD`), maybe the user, who has begun to answer. It's
/// the user if a voice goes straight on once ours must be over.
#[derive(Default)]
pub(crate) struct Tail {
    /// From when the last of our speech was due at the speaker; from its
    /// start, if it was no longer than `TAIL_MOST`. Our own voice is taken
    /// out as far as that goes.
    pub(crate) audio: Vec<f32>,
    /// How much like speech each `CHUNK` of it was, and those that came next.
    pub(crate) probs: Vec<f32>,
    pub(crate) next: Vec<f32>,
    /// How many of those chunks were before it was due to end; and whether
    /// it's still going on.
    pub(crate) ours: usize,
    pub(crate) playing: bool,
    /// Longer than that: a voice in there was looked for (`Barge`).
    pub(crate) long: bool,
    /// A voice over our speech that `Barge` had paused it for, not found out
    /// yet: all of `audio` is that.
    pub(crate) theirs: bool,
}

/// Pauses in a voice up to this many chunks (0.1 s) don't end it.
const TAIL_PAUSE: usize = 3;

/// Of a phrase of ours no longer than this ("Let me check"), all is kept:
/// it's over before it's known how loud our own voice comes back, so a voice
/// that starts over it can't be told from ours until it's the only one left.
const TAIL_MOST: usize = FLOOR_CHUNKS * CHUNK;

impl Tail {
    /// The next `chunk` heard, `p` like speech. `playing`: our speech is due
    /// at the speaker still; `audible`: or it may be heard still.
    pub(crate) fn hear(&mut self, playing: bool, audible: bool, p: f32, chunk: &[f32]) {
        if playing && !self.playing {
            *self = Self::default();
        }
        self.playing = playing;
        if !audible {
            self.next.push(p);
            return;
        }
        self.long |= playing && self.audio.len() >= TAIL_MOST;
        if playing && self.long {
            (self.audio, self.probs, self.ours) = (Vec::new(), Vec::new(), 0);
            return;
        }
        self.audio.extend_from_slice(chunk);
        self.probs.push(p);
        if playing {
            self.ours = self.probs.len();
        }
    }

    /// The user's voice in it, from where it began, and how much of that was
    /// over our speech; empty if there's none.
    pub(crate) fn voice(&self) -> (&[f32], usize) {
        if self.theirs {
            return (&self.audio, 0);
        }
        let end = self.probs.len();
        // How much came after differs by a few chunks, with how soon it's
        // asked for: the end of the guard, by when ours has all but died
        // away, counts along.
        let voiced = |of: &[f32]| of.iter().filter(|p| **p >= VAD_ON).count();
        let next = voiced(&self.next[..self.next.len().min(5)]);
        if next < 2 || next + voiced(&self.probs[end.saturating_sub(4)..]) < 5 {
            return (&[], 0);
        }
        let (mut from, mut pause) = (end, 0);
        for (i, p) in self.probs.iter().enumerate().rev() {
            if *p >= VAD_OFF {
                (from, pause) = (i, 0);
            } else {
                pause += 1;
                if pause > TAIL_PAUSE {
                    break;
                }
            }
        }
        if from == end {
            return (&[], 0);
        }
        // A little more: a word's first sound isn't always clear speech.
        let from = from.saturating_sub(1);
        (&self.audio[from * CHUNK..], self.ours.saturating_sub(from) * CHUNK)
    }
}

/// `text`, begun over the last of our speech (`said`, the latest sentence
/// last), was no more than a nod to it, or that coming back. A nod to a
/// question answers it.
pub(crate) fn only_over(text: &str, said: &[String], language: &str) -> bool {
    let asked = said.last().is_some_and(|s| s.trim_end().ends_with(['?', '？']));
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    (!asked && just_a_nod(text, language)) || sounds_like_ours(text, &said)
}

/// With fewer words than this left of what was said over our speech, it may
/// be that ours were all that was heard for a while.
pub(crate) const FEW_WORDS: usize = 4;

/// `text`, heard of the user speaking while we said `ours`, without the
/// words of that it starts with: nothing, if there's nothing else (that was
/// only our own voice).
pub(crate) fn without_ours<'a>(text: &'a str, ours: &str, language: &str) -> &'a str {
    let letters = spaceless(language);
    let word = |c: char| c.is_alphanumeric() || c == '\'';
    let mut ours = if letters {
        ours.chars().filter(|c| word(*c)).map(|c| c.to_string()).collect()
    } else {
        words_of(ours)
    }
    .into_iter();
    let mut rest = text;
    loop {
        let from = rest.trim_start_matches(|c| !word(c));
        let len = if letters { from.chars().next().map_or(0, char::len_utf8) } else { from.find(|c| !word(c)).unwrap_or(from.len()) };
        if len == 0 {
            return from;
        }
        let heard = fsc_core::lang::lower(&from[..len]);
        // In that order, though not every one need have been heard.
        if !ours.any(|o| o == heard) {
            return if rest.len() == text.len() { text } else { from };
        }
        rest = &from[len..];
    }
}

/// Idle mic, listening for the wake phrase.
pub(crate) struct Watching {
    pub(crate) mic: Mic,
    pub(crate) det: WakeDetector,
}

impl Watching {
    pub(crate) fn new(mic: Mic) -> Self {
        Self { mic, det: WakeDetector::default() }
    }
}

/// Talking over our speech, in a conversation. A voice that starts over it
/// pauses it (at once: nothing is missed, and with our voice quiet the user
/// is heard clearly). What it was then decides: the user going on talking
/// interrupts; our own voice coming back, someone else's, or a short nod
/// ("mm-hm", "yeah") lets it carry on from where it paused. A short "stop"
/// or "no" interrupts too.
#[derive(Default)]
pub(crate) struct Barge {
    /// The latest audio while our speech plays, so the voice's first
    /// syllable is kept.
    pub(crate) pre: VecDeque<f32>,
    pub(crate) onset: Onset,
    pub(crate) over: Option<Over>,
    /// How loud what the mic hears is while our speech plays (mean power,
    /// echo taken out): what's left of our own voice, mostly. A voice has
    /// to be well above it to count. And how many chunks that's from.
    pub(crate) floor: f32,
    pub(crate) heard: usize,
    /// After a voice that let it carry on: no new one pauses it until then,
    /// nor (someone else, a TV) one no louder than that one (dB) until the
    /// second time, so it doesn't stutter on every word they say.
    pub(crate) hush: Option<Instant>,
    pub(crate) not_above: Option<(f32, Instant)>,
}

/// A voice over our speech, being found out.
pub(crate) struct Over {
    pub(crate) since: Instant,
    /// What was heard, from just before it started (echo taken out); the
    /// first `pre` samples of it were before its onset (and have more of our
    /// own voice in them).
    pub(crate) audio: Vec<f32>,
    pub(crate) pre: usize,
    /// Samples of speech since it started, and since the last of it.
    pub(crate) talked: usize,
    pub(crate) gap: usize,
    /// How loud the speech was.
    pub(crate) level: Level,
    /// The sentence that was playing.
    pub(crate) cut: Option<String>,
    /// What was said and whose voice it was, being found out, since when;
    /// and whether it was short (over before `BARGE_GOING_ON`) when that began.
    pub(crate) check: Option<(Later<Overheard>, Wanted, Instant)>,
    pub(crate) short: bool,
}

/// Why a voice over our speech let it carry on: for how long no other
/// voice pauses it, and whether one no louder is let by for longer.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Passed {
    /// A nod, a short word, or it couldn't tell.
    Brief,
    /// Someone else, our own voice, or no words.
    NotTheUser,
}

/// What was said over our speech, and how like the user's voice it was.
pub(crate) type Overheard = (String, Option<f32>);

/// This much speech over ours, and it's someone talking, not a nod (1.2 s;
/// a long "mm-hm" can take 0.8). Our speech is paused meanwhile, so the wait
/// isn't heard.
pub(crate) const BARGE_GOING_ON: usize = MIC_RATE as usize * 12 / 10;

/// A shorter voice is someone talking if it says at least this many words
/// besides nods ("what about Friday?").
pub(crate) const BARGE_SHORT_WORDS: usize = 3;

/// A voice that stops for this long before that was a short one (0.5 s).
pub(crate) const BARGE_ENDED: usize = MIC_RATE as usize / 2;

/// Not found out by then: carry on speaking.
pub(crate) const BARGE_MAX: Duration = Duration::from_secs(4);

/// What was said not known this long after asking (a slow computer): if they
/// went on talking it's taken for the user, or else it carries on.
pub(crate) const BARGE_CHECK_MAX: Duration = Duration::from_secs(8);

/// After a voice that let it carry on, no other pauses it for this long; or
/// after someone else's, one no louder (`BARGE_LOUDER` dB) for `BARGE_NOT_ABOVE`.
pub(crate) const BARGE_HUSH: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(3));

pub(crate) const BARGE_NOT_ABOVE: Duration = Duration::from_secs(15);

pub(crate) const BARGE_LOUDER: f32 = 3.0;

/// The floor (`Barge::floor`) is the mean of about this many chunks (2 s).
pub(crate) const FLOOR_CHUNKS: usize = 62;

/// A voice must start this far (dB) above the floor to pause our speech.
pub(crate) const BARGE_ABOVE_FLOOR: f32 = 10.0;

/// Sentences kept for telling our own voice from the user's (`Speaking::said`).
pub(crate) const SAID_KEPT: usize = 6;

/// Of the words heard over our speech, this share being words it was just
/// saying, and it's taken for our own voice coming back.
pub(crate) const BARGE_ECHO: f32 = 0.7;

/// Words that only say "go on", in any language FSC knows, besides its
/// `consent` and `filler` words. "Mm-hm" comes out of whisper all sorts of
/// ways ("MMHM", "M.M.H.M."), so single letters count too.
pub(crate) const NOD_WORDS: &[&str] = &[
    "mm", "mmm", "mhm", "mmhm", "hm", "hmm", "uh", "huh", "uhhuh", "aha", "ah", "oh", "yeah", "yep", "yes", "ok", "okay",
    "right", "sure", "i", "see", "got", "it", "cool", "nice", "great",
];

/// `text` only says "go on" (a nod: "mm-hm", "yeah, right").
pub(crate) fn just_a_nod(text: &str, language: &str) -> bool {
    let answers = fsc_core::lang::find(language).map(|l| &l.answers);
    if spaceless(language) {
        // "对对对", "好的好的", "不错": nothing left once those are taken out.
        let nods = answers.iter().flat_map(|a| a.consent.iter().chain(a.filler).chain(a.agree)).chain(NOD_WORDS);
        return text.chars().any(char::is_alphanumeric) && !strip(text, nods).chars().any(char::is_alphanumeric);
    }
    let words = words_of(&text.replace('-', ""));
    let theirs = |w: &str| answers.is_some_and(|a| a.consent.iter().chain(a.filler).any(|x| x.eq_ignore_ascii_case(w)));
    !words.is_empty() && words.iter().all(|w| w.chars().count() == 1 || NOD_WORDS.contains(&w.as_str()) || theirs(w))
}

/// Words said to stop it, in any language FSC knows, besides its `deny` words.
pub(crate) const STOP_WORDS: &[&str] = &[
    "stop", "wait", "hold on", "hang on", "pause", "quiet", "enough", "shut up", "cancel", "别说了", "等等", "等一下", "停下",
    "安静",
];

/// A language written without spaces between words.
pub(crate) fn spaceless(language: &str) -> bool {
    matches!(language, "zh" | "ja" | "th")
}

/// `text` with every one of `words` taken out (longest first), lower case.
pub(crate) fn strip<'a>(text: &str, words: impl Iterator<Item = &'a &'a str>) -> String {
    let mut words: Vec<String> = words.map(|w| w.to_lowercase()).filter(|w| !w.is_empty()).collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    words.iter().fold(fsc_core::lang::lower(text), |t, w| t.replace(w.as_str(), " "))
}

/// How many words `text` has; without spaces, how many letters.
pub(crate) fn word_count(text: &str, language: &str) -> usize {
    if spaceless(language) { text.chars().filter(|c| c.is_alphanumeric()).count() } else { words_of(text).len() }
}

/// The words in `text`, lower case, punctuation left out.
pub(crate) fn words_of(text: &str) -> Vec<String> {
    fsc_core::lang::lower(text)
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// `text` says to stop: one of the language's no-words or `STOP_WORDS`.
pub(crate) fn says_stop(text: &str, language: &str) -> bool {
    if spaceless(language) {
        // A no-word can be part of any other ("不错", "对不对"): only the
        // longer stop phrases count anywhere, and they alone otherwise.
        let text = fsc_core::lang::lower(text);
        return STOP_WORDS.iter().any(|w| w.chars().count() > 1 && !w.is_ascii() && text.contains(w)) || only_stop(&text, language);
    }
    let deny = fsc_core::lang::find(language).map_or(&[][..], |l| l.answers.deny);
    let joined = format!(" {} ", words_of(text).join(" "));
    STOP_WORDS.iter().chain(deny).any(|w| joined.contains(&format!(" {} ", w.to_lowercase())))
}

/// All `text` says is to stop ("stop, stop, stop", "no, wait"): there's no
/// question in it to send.
pub(crate) fn only_stop(text: &str, language: &str) -> bool {
    let answers = fsc_core::lang::find(language).map(|l| &l.answers);
    let stops = || STOP_WORDS.iter().chain(answers.iter().flat_map(|a| a.deny.iter()));
    let fillers = || NOD_WORDS.iter().chain(answers.iter().flat_map(|a| a.filler.iter()));
    let stopped = strip(text, stops());
    // Something to stop with was there, and nothing but fillers besides.
    let left = if spaceless(language) {
        strip(&stopped, fillers()).chars().any(char::is_alphanumeric)
    } else {
        let joined = format!(" {} ", words_of(text).join(" "));
        let found = stops().any(|w| joined.contains(&format!(" {} ", w.to_lowercase())));
        let fill: Vec<String> = fillers().map(|w| w.to_lowercase()).collect();
        !found || words_of(&stopped).iter().any(|w| !fill.contains(w))
    };
    !left && stopped.trim() != fsc_core::lang::lower(text.trim())
}

/// Most of `heard` is words from `spoken`: our own voice coming back.
pub(crate) fn sounds_like_ours(heard: &str, spoken: &[&str]) -> bool {
    let heard = words_of(heard);
    let ours: std::collections::HashSet<String> = spoken.iter().flat_map(|s| words_of(s)).collect();
    if heard.len() < 3 || ours.is_empty() {
        return false;
    }
    let same = heard.iter().filter(|w| ours.contains(*w)).count();
    same as f32 >= BARGE_ECHO * heard.len() as f32
}

impl<F: Fn(AudioEvent)> Engine<F> {
    pub(crate) fn step_hold(&mut self) {
        let wake = self.wake_active();
        let audible = self.speech_audible(ECHO_GUARD);
        // Due at the speaker still: later than that, it's only an echo.
        let playing = self.speech_audible(Duration::ZERO);
        let active = self.speaking.as_ref().is_some_and(|s| s.active);
        let Some(h) = self.held.as_mut() else { return };
        let fresh = h.mic.drain();
        if h.mic.failed() {
            // A follow-up opens a fresh mic; otherwise wake watching does.
            went_wrong(Problem::MicStopped);
            eprintln!("fsc: held mic stopped; dropping it");
            self.held = None;
            return;
        }
        if audible {
            h.spoke = true;
            h.after_speech.clear();
        } else if h.spoke {
            if h.after_speech.is_empty() && !h.tail.audio.is_empty() {
                // Heard before this, and less than the next chunk of `tail`.
                h.after_speech.extend(&h.det.pending);
            }
            h.after_speech.extend(&fresh);
            let excess = h.after_speech.len().saturating_sub(AFTER_SPEECH_MAX);
            if excess > 0 {
                h.after_speech.drain(..excess);
                h.tail = Tail::default(); // nothing follows on from it now
            }
        }
        // Talking over a reply: the UI stops it and takes the mic.
        let mut det = std::mem::take(&mut h.det);
        det.tap = (self.barge_wanted() || (self.conversation && active)).then(Vec::new);
        // Muted, it still listens for the user talking over a reply.
        let hit = if wake || det.tap.is_some() { self.hear_wake(&mut det, &fresh, wake) } else { None };
        let tapped = det.tap.take().unwrap_or_default();
        let (said, len) = det.said;
        if let Some(h) = self.held.as_mut() {
            h.det = det;
            for (p, chunk) in &tapped {
                h.tail.hear(playing, audible, *p, chunk);
            }
        }
        if let Some(hit) = hit
            && self.wake_heard(hit)
        {
            // Nor does it say how loud the user is, if that was.
            if !self.speech_audible(Duration::from_secs_f32(len as f32 / MIC_RATE as f32 + 1.0)) {
                self.user.is(said, !self.conversation);
            }
            if let Some(h) = self.held.as_mut() {
                h.since = Instant::now();
            }
            return;
        }
        if self.step_barge(tapped) {
            return; // interrupted: the mic is listening now
        }
        let Some(h) = self.held.as_mut() else { return };
        if self.conversation {
            return; // the line stays open until the conversation ends
        }
        if self.speaking.as_ref().is_some_and(|s| s.active || s.more()) {
            h.since = Instant::now();
        }
        if h.since.elapsed() > HOLD_MAX_WAIT {
            eprintln!("fsc: released held mic (nothing happened for {}s)", HOLD_MAX_WAIT.as_secs());
            if let Some(h) = self.held.take() {
                self.park_mic(h.mic);
            }
            self.idle_player();
        }
    }

    /// Whether talking over our speech is to be listened for now: in a
    /// conversation, while a reply plays (and not while the wake phrase is
    /// being made sure of, which has paused it), or while that's being done.
    pub(crate) fn barge_wanted(&self) -> bool {
        // Held for the user, it listens for them to say to go on.
        let playing = self.speaking.as_ref().is_some_and(|s| s.active)
            && (self.paused.is_none() || self.held_since.is_some())
            && !self.spotted;
        // With interrupting off, it still listens for "go on" when held.
        let listen = self.cfg.interrupt || (self.cfg.commands && self.held_since.is_some());
        self.conversation && listen && (playing || self.barge.over.is_some())
    }

    /// What the mic heard over our speech (`tapped`: the chunks with their
    /// VAD probability). True once the user has interrupted: the mic is
    /// then listening to them, and `held` is gone.
    pub(crate) fn step_barge(&mut self, tapped: Vec<(f32, Vec<f32>)>) -> bool {
        // The wake phrase took over, or the speech was stopped.
        if self.barge.over.is_some() && (self.spotted || !self.speaking.as_ref().is_some_and(|s| s.active)) {
            self.barge.over = None;
        }
        if !self.barge_wanted() {
            self.barge.pre.clear();
            self.barge.onset.reset();
            (self.barge.floor, self.barge.heard) = (0.0, 0);
            return false;
        }
        for (p, chunk) in tapped {
            let b = &mut self.barge;
            match b.over.as_mut() {
                Some(o) => {
                    o.audio.extend_from_slice(&chunk);
                    if p >= VAD_ON {
                        (o.talked, o.gap) = (o.talked + CHUNK, 0);
                        o.level.add(near::power(&chunk));
                    } else {
                        o.gap += CHUNK;
                    }
                }
                None => {
                    b.pre.extend(&chunk);
                    let excess = b.pre.len().saturating_sub(PREROLL);
                    b.pre.drain(..excess);
                    let power = near::power(&chunk);
                    let onset = b.onset.step(p);
                    let floor = b.floor;
                    // The floor follows what's heard over the last 2 s or so.
                    b.heard += 1;
                    b.floor += (power - b.floor) / b.heard.min(FLOOR_CHUNKS) as f32;
                    if !onset {
                        continue;
                    }
                    b.onset.reset();
                    // How loud its start was (too little for a `Level`).
                    let start: Vec<f32> = b.pre.iter().rev().take(CHUNK * ONSET_CHUNKS as usize).copied().collect();
                    let loud = near::db(near::power(&start));
                    let above = loud - near::db(floor);
                    if std::env::var_os("FSC_TRACE_BARGE").is_some() {
                        eprintln!("TRACE barge onset {above:.1} dB above the floor ({} chunks, {loud:.0} dB, {:.1} below the user)", b.heard, self.user.above_db(loud).unwrap_or(f32::NAN));
                    }
                    if b.heard < FLOOR_CHUNKS / 4 || above < BARGE_ABOVE_FLOOR {
                        continue;
                    }
                    let now = Instant::now();
                    // Just let one by, or this one is no louder than someone
                    // else who was.
                    if b.hush.is_some_and(|t| now < t) || b.not_above.is_some_and(|(db, t)| now < t && loud < db + BARGE_LOUDER) {
                        continue;
                    }
                    // Much quieter than the user: someone else (a TV), or
                    // what's left of our own voice.
                    if self.cfg.ignore_quieter_by > 0.0
                        && let Some(quieter) = self.user.above_db(loud)
                        && quieter > self.cfg.ignore_quieter_by
                    {
                        continue;
                    }
                    let mut level = Level::default();
                    level.add_all(&start);
                    let Some(s) = self.speaking.as_ref() else { continue };
                    let cut = s.playing_at(now).map(str::to_string);
                    s.player.pause(true);
                    self.paused = Some(now);
                    self.paused_from.get_or_insert(now);
                    let b = &mut self.barge;
                    b.over = Some(Over {
                        since: now,
                        pre: b.pre.len().saturating_sub(CHUNK * ONSET_CHUNKS as usize),
                        audio: b.pre.drain(..).collect(),
                        talked: CHUNK * ONSET_CHUNKS as usize,
                        gap: 0,
                        level,
                        cut,
                        check: None,
                        short: false,
                    });
                }
            }
        }
        let Some(o) = self.barge.over.as_mut() else { return false };
        match &o.check {
            None if o.since.elapsed() > BARGE_MAX => {
                eprintln!("fsc: talked over the reply, but couldn't tell in time what it was; carrying on");
                return self.barge_resume(Passed::Brief);
            }
            // Slow to hear: someone who went on talking is taken at their word.
            Some((_, _, asked)) if asked.elapsed() > BARGE_CHECK_MAX => {
                let secs = o.talked as f32 / MIC_RATE as f32;
                if o.short {
                    eprintln!("fsc: talked over the reply ({secs:.1}s), but couldn't tell in time what it was; carrying on");
                    return self.barge_resume(Passed::Brief);
                }
                eprintln!("fsc: the user talked over the reply ({secs:.1}s of speech; not heard in time): stopped it to listen");
                return self.barge_in(true, false);
            }
            _ => {}
        }
        if o.check.is_none() && (o.talked >= BARGE_GOING_ON || o.gap >= BARGE_ENDED) {
            let Some(stt) = self.stt.clone() else { return self.barge_resume(Passed::Brief) };
            o.short = o.talked < BARGE_GOING_ON;
            let wanted = Wanted::default();
            let stop = wanted.stop();
            let (audio, pre) = (o.audio.clone(), o.pre);
            let known = self.known.clone().filter(|_| self.cfg.only_my_voice != OnlyMyVoice::Off);
            // Leaning it toward commands and nods hears a lone word better,
            // but makes noise a "yeah": not while that would answer a question.
            let how = if self.asking { Listen::Said } else { Listen::Over };
            let run = move || {
                let text = stt.hear(how, &audio, &stop).unwrap_or_default();
                // Whose voice: from its onset, without what was before.
                let voice = known.and_then(|k| k.like(&audio[pre.min(audio.len())..]));
                (text, voice)
            };
            let Ok(rx) = Later::spawn("fsc-barge", run) else { return self.barge_resume(Passed::Brief) };
            o.check = Some((rx, wanted, Instant::now()));
        }
        let Some((rx, _, _)) = o.check.as_mut() else { return false };
        let (text, voice) = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => return self.barge_resume(Passed::Brief),
        };
        let secs = o.talked as f32 / MIC_RATE as f32;
        let spoken: Vec<&str> = match self.speaking.as_ref() {
            // What it was saying then, and just before.
            Some(s) => s.said.iter().filter(|(from, _)| *from <= o.since + ECHO_GUARD).rev().take(2).map(|(_, t)| t.as_str()).collect(),
            None => Vec::new(),
        };
        let language = self.stt.as_ref().map(|s| s.language()).unwrap_or_default();
        let not_them = |why: String| Err((why, Passed::NotTheUser));
        let brief = |why: String| Err((why, Passed::Brief));
        let command = commands::heard(&text, &language).filter(|_| self.cfg.commands);
        // Every way the commands have of saying it ("Ruhe!", "okay, stop please").
        let stop = says_stop(&text, &language) || command == Some(SpokenCommand::Stop);
        let verdict = if voice.is_some_and(|v| v < speaker::SAME) {
            not_them(format!("a voice that isn't the user's ({:.2} like theirs)", voice.unwrap_or_default()))
        } else if words_of(&text).is_empty() && !text.chars().any(char::is_alphanumeric) {
            not_them("no words in it".to_string())
        } else if sounds_like_ours(&text, &spoken) {
            not_them("our own voice coming back".to_string())
        } else if !self.asking && command.is_none() && sounds_like_ours(&text, &[stt::OVER_PROMPT]) {
            // Whisper can make noise into its prompt (a command made of its
            // words, "say that again", is one).
            not_them(format!("the prompt echoed back, {:?}", first_words(&text, 4)))
        } else if self.asking {
            Ok(()) // a "yes" or "no" to the question being asked
        } else if let Some(c) = command.filter(|c| *c != SpokenCommand::Stop) {
            eprintln!("fsc: heard {c:?} over the reply");
            return self.barge_command(c);
        } else if !self.cfg.interrupt {
            // Only listening for "go on", as it was held.
            brief(format!("not a command, {:?}", first_words(&text, 4)))
        } else if !stop && just_a_nod(&text, &language) && o.talked < 2 * BARGE_GOING_ON {
            brief(format!("a nod, {:?}", first_words(&text, 4)))
        } else if o.short && !stop && word_count(&text, &language) < BARGE_SHORT_WORDS {
            // A nod: what it was is in the log, as for a dropped wake phrase.
            brief(format!("a short {:?}", first_words(&text, 4)))
        } else {
            Ok(())
        };
        // Just "stop": that isn't a question, so it's left out (but it is
        // the answer to one).
        let keep = self.asking || !(only_stop(&text, &language) || command == Some(SpokenCommand::Stop));
        // (Said with `commands` off too: nothing else would stop it.)
        let stop = !self.asking && commands::heard(&text, &language) == Some(SpokenCommand::Stop);
        match verdict {
            Ok(()) => {
                eprintln!("fsc: the user talked over the reply ({secs:.1}s of speech): stopped it to listen");
                self.barge_in(keep, stop)
            }
            Err((why, passed)) => {
                eprintln!("fsc: talked over the reply ({secs:.1}s), but it was {why}: carrying on");
                if passed == Passed::NotTheUser {
                    let db = self.barge.over.as_ref().and_then(|o| o.level.db());
                    self.barge.not_above = db.map(|db| (db, Instant::now() + BARGE_NOT_ABOVE));
                }
                self.barge_resume(passed)
            }
        }
    }

    /// A command said over our speech.
    pub(crate) fn barge_command(&mut self, c: SpokenCommand) -> bool {
        match c {
            // Carry on, sounding different (the UI says how).
            SpokenCommand::Louder | SpokenCommand::Quieter | SpokenCommand::Faster | SpokenCommand::Slower => {
                (self.emit)(AudioEvent::Command(c));
                self.barge_resume(Passed::Brief)
            }
            SpokenCommand::Pause => {
                self.barge.over = None;
                self.hold();
                (self.emit)(AudioEvent::Command(c));
                false
            }
            // "Go on" with nothing held is a nod.
            SpokenCommand::Resume => {
                if self.held_since.take().is_some() {
                    (self.emit)(AudioEvent::Command(c));
                }
                self.barge_resume(Passed::Brief)
            }
            // Left paused: the UI stops it (or, if not, it carries on).
            _ => {
                self.barge.over = None;
                self.held_since = None;
                (self.emit)(AudioEvent::Command(c));
                false
            }
        }
    }

    /// Hold our speech where it is for the user ("wait").
    pub(crate) fn hold(&mut self) {
        // Not started yet, it's held before it does.
        if !self.unsaid.is_empty() {
            self.held_since = Some(Instant::now()); // see `take_voice`
        }
        let Some(s) = self.speaking.as_ref().filter(|s| s.active || s.more()) else { return };
        let now = Instant::now();
        s.player.pause(true);
        self.paused.get_or_insert(now);
        self.paused_from.get_or_insert(now);
        self.held_since = Some(now);
    }

    /// It wasn't the user interrupting: our speech carries on, and for a
    /// moment no other voice pauses it.
    pub(crate) fn barge_resume(&mut self, passed: Passed) -> bool {
        self.barge.over = None;
        let hush = if passed == Passed::Brief { BARGE_HUSH.0 } else { BARGE_HUSH.1 };
        self.barge.hush = Some(Instant::now() + hush);
        self.resume();
        false
    }

    /// The user interrupted: stop speaking, and listen to them, starting
    /// with what they've said so far (with `keep`). `stop`: that was "stop".
    pub(crate) fn barge_in(&mut self, keep: bool, stop: bool) -> bool {
        let Some(o) = self.barge.over.take() else { return false };
        (self.emit)(AudioEvent::Interrupted { cut: o.cut, stop });
        self.stop_speaking();
        let Some(h) = self.held.take() else { return true };
        if self.listening.is_some() {
            self.held = Some(h);
            return true;
        }
        self.user.follow(o.level);
        let early = if keep { o.audio } else { Vec::new() };
        self.begin_listening(h.mic, true, early, true, false);
        true
    }
}
