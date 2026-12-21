//! Tells the person talking to fsc from voices farther off (a TV, someone
//! else in the room) by how loud they are. In a conversation the mic listens
//! for a follow-up by itself, and what it hears goes to the agent.
//!
//! The user's level is learned from what they say on purpose: the wake phrase
//! and the first question. Much quieter speech then neither starts a
//! follow-up nor keeps a recording going. Any doubt is in the user's favour:
//! a TV sent to the agent is a nuisance, but not hearing the user is worse.
//!
//! Levels are the mean power, in dB, of the chunks the VAD calls speech, so
//! pauses don't count.

use std::collections::VecDeque;

/// Whether someone is the user is judged by their last 2 s of speech, or what
/// there is of it. A loud moment starts a recording at once, but a TV that
/// goes on and on has few of those that last.
const START_WINDOW: usize = 62;
/// 1 s without speech, and what comes next may be someone else.
const START_GAP: usize = 31;
/// Whether it's still them, by the last 0.4 s: long enough to have a vowel
/// in it, which carries the level (an "s" or a "t" is far quieter).
const GOING_ON_WINDOW: usize = 12;
/// 0.3 s without speech, and it's judged afresh.
const GOING_ON_GAP: usize = 10;
/// Once someone is talking, this much (dB) beyond the margin still counts as
/// them going on: cutting the user off is worse than a TV's few words more.
const TRAILING: f32 = 3.0;
/// How far one follow-up moves the level learned, so someone who leans back
/// or speaks softer is followed, and one stray voice doesn't do much.
const FOLLOW: f32 = 0.25;

/// The mean power of a chunk of audio.
pub fn power(chunk: &[f32]) -> f32 {
    chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len().max(1) as f32
}

pub fn db(power: f32) -> f32 {
    10.0 * power.max(1e-12).log10()
}

/// How loud some speech was, chunk by chunk.
#[derive(Debug, Default, Clone, Copy)]
pub struct Level {
    sum: f32,
    chunks: u32,
}

impl Level {
    pub fn add(&mut self, power: f32) {
        self.sum += power;
        self.chunks += 1;
    }

    /// The chunks in `audio` (the last may be part of one).
    pub fn add_all(&mut self, audio: &[f32]) {
        audio.chunks(crate::CHUNK).for_each(|c| self.add(power(c)));
    }

    /// In dB; none if there was too little to tell (under 0.2 s).
    pub fn db(&self) -> Option<f32> {
        (self.chunks >= 6).then(|| db(self.sum / self.chunks as f32))
    }
}

/// How loud the user is, as far as this conversation has shown.
#[derive(Debug, Default, Clone, Copy)]
pub struct Voice(Option<f32>);

impl Voice {
    /// The user spoke on purpose (the wake phrase, the talk key). `first`:
    /// for the first time in this conversation. After that the quieter time
    /// counts: people call out a wake phrase, then ask in a normal voice.
    pub fn is(&mut self, said: Level, first: bool) {
        let Some(now) = said.db() else { return };
        self.0 = Some(self.0.filter(|_| !first).map_or(now, |v| v.min(now)));
    }

    /// A follow-up was taken to be the user.
    pub fn follow(&mut self, said: Level) {
        let Some(now) = said.db() else { return };
        self.0 = Some(self.0.map_or(now, |v| v + FOLLOW * (now - v)));
    }

    pub fn forget(&mut self) {
        self.0 = None;
    }

    /// How much quieter than the user `said` was, in dB.
    pub fn above(&self, said: Level) -> Option<f32> {
        Some(self.0? - said.db()?)
    }

    /// How much quieter than the user something `db` loud is.
    pub fn above_db(&self, db: f32) -> Option<f32> {
        Some(self.0? - db)
    }
}

/// Goes through one recording, and says which of its speech is the user's.
#[derive(Debug, Default)]
pub struct Gate {
    /// Speech this much quieter than the user (dB) isn't theirs; 0: all is.
    margin: f32,
    /// The user's level, when speech has to be theirs to start this.
    voice: Option<f32>,
    /// The power of the latest speech (`START_WINDOW` at most), and how many
    /// chunks of it came since the last `GOING_ON_GAP`.
    recent: VecDeque<f32>,
    unbroken: usize,
    gap: usize,
    /// What's been taken to be the user so far.
    said: Level,
    /// Speech that came before the user's and was too quiet: how many chunks,
    /// and how far below them the loudest of it was (dB).
    ignored: (u32, f32),
}

impl Gate {
    /// `voice`: only someone about that loud can start it. A default one:
    /// anyone can (the user has just asked to be heard).
    pub fn new(margin: f32, voice: Voice) -> Self {
        Self { margin, voice: voice.0, ..Self::default() }
    }

    /// Anyone can start it from now on.
    pub fn open(&mut self) {
        self.voice = None;
    }

    /// Only someone about as loud as the user could start it.
    pub fn guarded(&self) -> bool {
        self.voice.is_some()
    }

    /// The next chunk: its power, and whether the VAD hears speech in it.
    /// True if that's the user's.
    pub fn hears(&mut self, power: f32, speech: bool, started: bool) -> bool {
        if !speech {
            self.gap += 1;
            if self.gap >= GOING_ON_GAP {
                self.unbroken = 0;
            }
            if self.gap >= START_GAP {
                self.recent.clear();
            }
            return false;
        }
        self.gap = 0;
        self.recent.push_back(power);
        if self.recent.len() > START_WINDOW {
            self.recent.pop_front();
        }
        self.unbroken += 1;
        let theirs = self.margin <= 0.0 || {
            let last = |n: usize| {
                let n = n.min(self.recent.len());
                db(self.recent.iter().rev().take(n).sum::<f32>() / n as f32)
            };
            let below = match (started, self.voice, self.said.db()) {
                (false, Some(voice), _) => voice - last(START_WINDOW) - self.margin,
                // Compared with how they're talking this time: someone who
                // speaks softly now goes on softly.
                (true, _, Some(said)) => said - last(GOING_ON_WINDOW.min(self.unbroken)) - self.margin - TRAILING,
                _ => 0.0,
            };
            if below > 0.0 && !started {
                let (n, least) = self.ignored;
                let this = below + self.margin;
                self.ignored = (n + 1, if n == 0 { this } else { least.min(this) });
            }
            below <= 0.0
        };
        if theirs && started {
            self.said.add(power);
        }
        theirs
    }

    pub fn said(&self) -> Level {
        self.said
    }

    /// With enough said to be sure, what was taken for the user's was too
    /// quiet for that: a loud moment of someone else's started it. How much
    /// quieter (dB).
    pub fn distant(&self) -> Option<f32> {
        let below = self.voice? - self.said.db()?;
        (self.margin > 0.0 && self.said.chunks as usize >= START_WINDOW && below > self.margin).then_some(below)
    }

    /// How many chunks of speech were too quiet to be the user, and how much
    /// quieter (dB) the loudest of them was.
    pub fn ignored(&self) -> (u32, f32) {
        self.ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARGIN: f32 = 9.0;

    fn at(db: f32) -> f32 {
        10f32.powf(db / 10.0)
    }

    fn level(db: f32) -> Level {
        let mut l = Level::default();
        (0..40).for_each(|_| l.add(at(db)));
        l
    }

    fn user(db: f32) -> Voice {
        let mut v = Voice::default();
        v.is(level(db), true);
        v
    }

    /// Feed `n` chunks of speech at `db`; how many were the user's.
    fn say(g: &mut Gate, n: usize, db: f32, started: bool) -> usize {
        (0..n).filter(|_| g.hears(at(db), true, started)).count()
    }

    fn pause(g: &mut Gate, n: usize, started: bool) {
        (0..n).for_each(|_| assert!(!g.hears(at(-70.0), false, started)));
    }

    #[test]
    fn a_distant_voice_starts_nothing_and_the_user_does() {
        let mut g = Gate::new(MARGIN, user(-30.0));
        assert_eq!(say(&mut g, 900, -42.0, false), 0);
        let (chunks, below) = g.ignored();
        assert!(chunks == 900 && (below - 12.0).abs() < 0.1);
        // The user, over it: within half a second.
        assert!(say(&mut g, 16, -30.0, false) > 0);
        // Softer than before, but near enough.
        assert_eq!(say(&mut Gate::new(MARGIN, user(-30.0)), 3, -37.0, false), 3);
    }

    #[test]
    fn anyone_is_heard_when_it_isnt_known_or_is_off_or_asked_for() {
        assert_eq!(say(&mut Gate::new(MARGIN, Voice::default()), 5, -60.0, false), 5);
        assert_eq!(say(&mut Gate::new(0.0, user(-30.0)), 5, -60.0, false), 5);
        assert_eq!(say(&mut Gate::new(0.0, user(-30.0)), 5, -60.0, true), 5);
        let mut g = Gate::new(MARGIN, user(-30.0));
        assert_eq!(say(&mut g, 5, -60.0, false), 0);
        assert!(g.guarded());
        g.open();
        assert!(!g.guarded());
        assert_eq!(say(&mut g, 5, -60.0, false), 5);
    }

    #[test]
    fn a_distant_voice_doesnt_keep_it_going() {
        let mut g = Gate::new(MARGIN, user(-30.0));
        say(&mut g, 60, -30.0, true);
        // Trailing off is still the user.
        assert_eq!(say(&mut g, 20, -40.0, true), 20);
        pause(&mut g, 12, true);
        assert_eq!(say(&mut g, 100, -45.0, true), 0);
        // With no pause between them it's told within the window.
        say(&mut g, 60, -30.0, true);
        assert!(say(&mut g, 100, -45.0, true) <= GOING_ON_WINDOW);
        // Only what's the user's says how loud they are.
        assert!((g.said().db().unwrap() + 30.0).abs() < 1.5);
        // Someone speaking softly all along isn't cut off for it.
        let mut g = Gate::new(MARGIN, user(-30.0));
        say(&mut g, 30, -38.0, true);
        assert_eq!(say(&mut g, 60, -48.0, true), 60);
    }

    #[test]
    fn what_a_loud_moment_started_is_told_by_the_rest() {
        let after = |rest: f32, margin: f32, voice: Voice| {
            let mut g = Gate::new(margin, voice);
            assert!(say(&mut g, 4, -36.0, false) > 0);
            say(&mut g, 4, -36.0, true);
            assert!(g.distant().is_none());
            say(&mut g, 90, rest, true);
            g.distant()
        };
        assert!(after(-42.0, MARGIN, user(-30.0)).is_some_and(|below| below > MARGIN));
        // The user, only softly; not known; off.
        assert!(after(-37.0, MARGIN, user(-30.0)).is_none());
        assert!(after(-42.0, MARGIN, Voice::default()).is_none());
        assert!(after(-42.0, 0.0, user(-30.0)).is_none());
    }

    #[test]
    fn the_level_follows_the_user() {
        let db = |v: &Voice| v.0.unwrap();
        let mut v = user(-20.0);
        // Called out, then asked in a normal voice; not the other way round.
        v.is(level(-28.0), false);
        assert!((db(&v) + 28.0).abs() < 0.1);
        v.is(level(-20.0), false);
        assert!((db(&v) + 28.0).abs() < 0.1);
        v.follow(level(-36.0));
        assert!((db(&v) + 30.0).abs() < 0.1);
        // Too short to tell.
        v.follow(Level::default());
        v.is(Level::default(), true);
        assert!((db(&v) + 30.0).abs() < 0.1);
        assert!((v.above(level(-35.0)).unwrap() - 5.0).abs() < 0.1);
        // A new conversation, from farther off.
        v.is(level(-45.0), true);
        assert!((db(&v) + 45.0).abs() < 0.1);
        v.forget();
        assert!(v.above(level(-35.0)).is_none());
    }
}
