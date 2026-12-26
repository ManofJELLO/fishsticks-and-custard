//! The wake phrase: mic audio cut into speech segments, each transcribed
//! (early, then whole) and checked for the phrase.

#[allow(clippy::wildcard_imports)]
use super::*;

/// After the wake phrase, the end-of-turn model's "sounds finished" starts
/// transcribing only after this much real quiet: a breath or a murmur just
/// under speech drops what's being transcribed, and mustn't restart it at
/// every chunk.
pub(crate) const EARLY_QUIET: usize = MIC_RATE as usize / 8;

/// Cuts mic audio into speech segments with the VAD; each segment is
/// transcribed and checked for the wake phrase. Transcription runs on its
/// own thread, so the audio thread keeps feeding the speaker meanwhile
/// (on speakers, the mic hears our own reply as speech).
#[derive(Default)]
pub(crate) struct WakeDetector {
    /// Recent audio before speech starts, so the first syllable isn't lost.
    pub(crate) preroll: VecDeque<f32>,
    pub(crate) pending: Vec<f32>,
    /// The current speech segment, if one is in progress.
    pub(crate) seg: Option<Vec<f32>>,
    /// How much of `seg`'s start came before the speech did (the audio kept
    /// from before it began), for the log's timings. `None`: the segment
    /// carries on from other talk, so when this speech began isn't known.
    pub(crate) lead_in: Option<usize>,
    pub(crate) onset: Onset,
    pub(crate) pause: Pause,
    /// Once the phrase is heard, whose speech keeps the segment going.
    pub(crate) gate: Gate,
    pub(crate) margin: f32,
    /// The user's voice, when only it may wake FSC.
    pub(crate) known: Option<Arc<speaker::Known>>,
    /// A wake phrase in another voice was ignored, and said so in the log.
    pub(crate) other_voice: bool,
    /// How loud the speech in the segment that had the phrase was, and the
    /// segment's samples.
    pub(crate) said: (Level, usize),
    /// Early checks of the segment in progress.
    pub(crate) check: Check,
    /// Words allowed before the phrase in this segment: more when it carries
    /// on from a rejected one, which ends with whatever was being said.
    pub(crate) lead: wake::Lead,
    /// Counts segments, so a late early-check result for an abandoned one is ignored.
    pub(crate) generation: u64,
    /// Transcriptions in flight, oldest first.
    pub(crate) jobs: VecDeque<Job>,
    /// The segment's last transcription, begun in the pause that may end it.
    /// It joins `jobs` if it does, and is dropped if the user carries on.
    pub(crate) ahead: Option<Job>,
    /// An early check heard the phrase at the start of this segment.
    pub(crate) heard: bool,
    /// The audio that early check heard it in (the segment's first this
    /// many samples), and what it allowed before the phrase.
    pub(crate) heard_head: (usize, wake::Lead),
    /// Said once to the engine (`take_news`), for the UI: an early check
    /// just heard the phrase; the segment it was heard in ended (and is
    /// being heard in full); its full transcript didn't have the phrase
    /// after all.
    pub(crate) spotted: bool,
    pub(crate) finishing: bool,
    pub(crate) dropped: bool,
    /// For the log when a spot is dropped: what the early check heard, and
    /// what the whole segment turned out to be.
    pub(crate) spot_heard: String,
    pub(crate) drop_heard: String,
    /// While set, every chunk fed is copied here with its VAD probability
    /// (for `Barge`, which shares the VAD).
    pub(crate) tap: Option<Vec<(f32, Vec<f32>)>>,
    /// The end-of-turn model, if it's to say when what follows the phrase
    /// ends; and its decision for the segment in progress.
    pub(crate) turn: Option<turn::Shared>,
    pub(crate) ender: turn::Ender,
    /// Once the phrase is heard, the segment's live text (`[voice]
    /// live_text`): the model, the run, and its newest text for the engine.
    pub(crate) live_model: Option<Arc<std::sync::Mutex<live::Live>>>,
    pub(crate) live: Option<LiveRun>,
    pub(crate) live_said: Option<String>,
}

#[derive(Default, PartialEq)]
pub(crate) enum Check {
    /// Transcribe what there is once the segment is this long.
    Due(usize),
    /// An early transcription is running.
    Waiting,
    /// The phrase was heard (or there's nothing to check): wait for the end.
    #[default]
    Done,
}

pub(crate) struct Job {
    pub(crate) generation: u64,
    /// The finished segment, rather than an early look at one in progress.
    pub(crate) done: bool,
    pub(crate) lead: wake::Lead,
    /// An early check of this segment had already heard the phrase.
    pub(crate) heard: bool,
    /// Samples transcribed.
    pub(crate) len: usize,
    pub(crate) level: Level,
    /// When it had that audio.
    pub(crate) since: Instant,
    /// When the segment ended, for a finished one.
    pub(crate) ended: Option<Instant>,
    pub(crate) rx: Later<Heard>,
    /// What came back on `rx`, if it was looked at before `poll`.
    pub(crate) got: Option<Heard>,
    pub(crate) _wanted: Wanted,
}

impl Job {
    /// What was heard, if it's in: by the main model, if it heard it again.
    pub(crate) fn text(&mut self) -> Option<&str> {
        if self.got.is_none() {
            self.got = self.rx.try_recv().ok();
        }
        self.got.as_ref().map(|h| h.main.as_deref().unwrap_or(&h.text))
    }
}

/// A transcription's result.
#[derive(Default)]
pub(crate) struct Heard {
    /// What was heard in the wake phrase's language.
    pub(crate) text: String,
    /// For a finished segment with a command after the phrase, that heard
    /// again by the main model in the language spoken (when the phrase has
    /// a model or a language of its own).
    pub(crate) main: Option<String>,
    /// The phrase's language differs from the one spoken.
    pub(crate) differs: bool,
    /// When the phrase was heard and only the user may wake FSC: how like
    /// theirs the voice was (`Print::like`).
    pub(crate) voice: Option<f32>,
    /// Heard again without the prompt, the phrase is still there: so it was
    /// said, and not the prompt echoed back. For a finished segment: an
    /// early check heard the phrase and this transcript lost it. For an
    /// early check of speech carrying on from other speech: it heard the
    /// phrase there.
    pub(crate) confirmed: bool,
}

/// What `WakeDetector::take_news` reports.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct WakeNews {
    pub(crate) spotted: bool,
    pub(crate) finishing: bool,
    pub(crate) dropped: bool,
}

impl WakeDetector {
    /// `margin`: see `Gate`. `known`: the user's voice, when only it may wake FSC.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn feed(
        &mut self,
        fresh: &[f32],
        vad: &mut Vad,
        stt: &Arc<Stt>,
        end_silence: usize,
        max_len: usize,
        phrase: &str,
        margin: f32,
        known: Option<Arc<speaker::Known>>,
    ) {
        self.margin = margin;
        self.known = known;
        self.pending.extend_from_slice(fresh);
        while self.pending.len() >= CHUNK {
            let chunk: Vec<f32> = self.pending.drain(..CHUNK).collect();
            let p = vad.prob(&chunk).unwrap_or(0.0);
            if let Some(tap) = self.tap.as_mut() {
                tap.push((p, chunk.clone()));
            }
            match self.seg.as_mut() {
                None => {
                    self.preroll.extend(&chunk);
                    let excess = self.preroll.len().saturating_sub(PREROLL);
                    self.preroll.drain(..excess);
                    if self.onset.step(p) {
                        let seg: Vec<f32> = self.preroll.drain(..).collect();
                        let lead_in = seg.len().saturating_sub(ONSET_CHUNKS as usize * CHUNK);
                        self.start(seg, EARLY_CHECK, wake::Lead::Fillers);
                        self.lead_in = Some(lead_in);
                    }
                }
                Some(seg) => {
                    seg.extend_from_slice(&chunk);
                    // Until the phrase is heard, any speech may lead up to it.
                    let theirs = self.gate.hears(near::power(&chunk), p >= VAD_ON, true) || !self.heard;
                    if p >= VAD_ON && theirs {
                        self.pause = Pause::default();
                    } else {
                        self.pause.add(p, theirs);
                    }
                    if self.pause.quiet == 0 {
                        self.ahead = None;
                    }
                    // Once the phrase is heard, how they sound and the words
                    // say when what follows it ends.
                    let step = if self.heard {
                        let language = stt.language();
                        let words = self.ahead.as_mut().and_then(Job::text).map(|t| turn_words::ending(t, &language));
                        let said = &*seg;
                        self.ender.step(self.pause.silence, end_silence, || said[said.len().saturating_sub(turn::HEARS)..].to_vec(), words)
                    } else {
                        turn::Step { done: self.pause.silence >= end_silence, transcribe: false }
                    };
                    if self.heard
                        && self.live.is_none()
                        && let Some(m) = self.live_model.clone()
                    {
                        self.live = LiveRun::start(m, 0);
                    }
                    if let Some(text) = self.live.as_mut().and_then(|r| r.step(seg)) {
                        self.live_said = Some(text);
                    }
                    if step.done || seg.len() >= max_len {
                        if self.heard && step.done {
                            took(Step::PauseEnds, Duration::from_secs_f32(self.pause.silence as f32 / MIC_RATE as f32));
                        }
                        self.live = None;
                        let seg = self.seg.take().unwrap_or_default();
                        self.onset.reset();
                        self.check = Check::Done;
                        self.finishing |= self.heard;
                        match self.ahead.take() {
                            Some(job) => self.jobs.push_back(Job { len: seg.len(), level: self.gate.said(), ended: Some(Instant::now()), ..job }),
                            None => {
                                let job = self.transcribe(stt, seg, true, phrase);
                                self.jobs.extend(job.map(|job| Job { ended: Some(Instant::now()), ..job }));
                            }
                        }
                    } else if self.heard
                        && self.ahead.is_none()
                        && (self.pause.quiet >= stt.ahead_after() || (step.transcribe && self.pause.quiet >= EARLY_QUIET))
                    {
                        let seg = seg.clone();
                        self.ahead = self.transcribe(stt, seg, true, phrase);
                    } else if let Check::Due(at) = self.check
                        && seg.len() >= at
                        && self.jobs.is_empty()
                    {
                        // Only when nothing else is being transcribed: on a slow
                        // (CPU) whisper, early checks wait rather than pile up.
                        let seg = seg.clone();
                        self.check = Check::Waiting;
                        let job = self.transcribe(stt, seg, false, phrase);
                        self.jobs.extend(job);
                    }
                }
            }
        }
    }

    /// How long the speech in the segment in progress has gone on, in
    /// seconds of audio (for the log's timings): if it began after quiet.
    pub(crate) fn speech_so_far(&self) -> Option<f32> {
        Some(self.seg.as_ref()?.len().saturating_sub(self.lead_in?) as f32 / MIC_RATE as f32)
    }

    /// What's happened since last asked (see `spotted`).
    pub(crate) fn take_news(&mut self) -> WakeNews {
        WakeNews {
            spotted: std::mem::take(&mut self.spotted),
            finishing: std::mem::take(&mut self.finishing),
            dropped: std::mem::take(&mut self.dropped),
        }
    }

    /// The segment in progress, once an early check has heard the phrase
    /// in it: for the visualiser.
    pub(crate) fn heard_audio(&self) -> Option<&[f32]> {
        self.seg.as_deref().filter(|_| self.heard)
    }

    pub(crate) fn start(&mut self, seg: Vec<f32>, check_at: usize, lead: wake::Lead) {
        self.seg = Some(seg);
        self.lead_in = None;
        self.pause = Pause::default();
        self.ender = turn::Ender::new(self.turn.clone());
        self.live = None;
        self.live_said = None;
        self.gate = Gate::new(self.margin, near::Voice::default());
        self.check = Check::Due(check_at);
        self.lead = lead;
        self.heard = false;
        self.ahead = None;
        self.generation += 1;
    }

    pub(crate) fn transcribe(&self, stt: &Arc<Stt>, audio: Vec<f32>, done: bool, phrase: &str) -> Option<Job> {
        let wanted = Wanted::default();
        let stop = wanted.stop();
        let stt = stt.clone();
        let (lead, heard_early, phrase) = (self.lead, self.heard, phrase.to_string());
        let known = self.known.clone();
        let (head, head_lead) = self.heard_head;
        let len = audio.len();
        let since = Instant::now();
        let spawned = Later::spawn("fsc-wake-stt", move || {
                stt.wait_for_speech();
                let failed = std::cell::Cell::new(false);
                let hear = |what, audio: &[f32]| {
                    stt.hear(what, audio, &stop).unwrap_or_else(|_| {
                        // (Or it wasn't wanted any more.)
                        if !stop.load(std::sync::atomic::Ordering::Relaxed) {
                            went_wrong(Problem::Hearing);
                        }
                        failed.set(true);
                        String::new()
                    })
                };
                // Other talk going on (a TV, a call) is hardly ever the
                // phrase, and takes all of a slow PC: a quick look first.
                let going_on = matches!(lead, wake::Lead::Any(_)) && !heard_early;
                let glance = going_on.then(|| stt.glance(&audio, &stop)).flatten().and_then(Result::ok);
                let text = match glance {
                    Some(text) if !wake::nearly(&text, &phrase) => text,
                    _ => hear(Listen::Wake, &audio),
                };
                if !done && !failed.get() {
                    took(Step::WakeCheck, since.elapsed());
                }
                let language = stt.language();
                let found = wake::match_wake_after(&text, &phrase, lead, &language);
                let said_more = found.as_ref().is_some_and(|r| !r.trim().is_empty());
                let differs = stt.wake_differs();
                // The early look heard the phrase but the whole segment's
                // transcript lost it. Either the early look took the prompt
                // (which has the phrase in it) for speech, or whisper, primed
                // with the phrase, left it out of the longer transcript (seen
                // 2026-12-11: "Fishsticks And Custard." early, then only the
                // question). Hear that early audio again with no prompt, so
                // no echo of it, by the main model (the small wake model
                // can't spell the phrase unprompted: "Fistics and custom").
                let heard_unprompted = |audio: &[f32], lead| {
                    let text = hear(Listen::Unprompted, audio);
                    let hit = wake::match_wake_after(&text, &phrase, lead, &language);
                    if std::env::var_os("FSC_TRACE_WAKE").is_some() {
                        eprintln!("TRACE unprompted lead={lead:?} {text:?} -> {hit:?}");
                    }
                    hit.is_some()
                };
                let confirmed = if done {
                    heard_early && found.is_none() && !differs && heard_unprompted(&audio[..recheck_len(head, audio.len())], head_lead)
                } else {
                    // An early look into speech that carries on from other
                    // speech (a TV, a call) heard the phrase among other
                    // words. The prompt echoes back most there: "Hi, I'm
                    // Fishsticks And Custard." over a video (2026-12-11).
                    // The popup opens only if it's heard again with no prompt;
                    // otherwise the finished segment decides, without it.
                    found.is_some() && matches!(lead, wake::Lead::Any(_)) && (differs || heard_unprompted(&audio, lead))
                };
                // Woken with a command: hear it again with the main model
                // when the phrase has a smaller one of its own, or in its
                // own language when that's another than the phrase's (here,
                // off the audio thread).
                let command = done
                    && ((differs && (heard_early || said_more)) || (stt.separate_wake() && (said_more || confirmed)));
                let main = command.then(|| hear(Listen::Said, &audio));
                // Whose voice that was, if it may wake FSC: only then worth asking.
                let maybe = found.is_some() || confirmed || (done && heard_early && main.is_some());
                let voice = known.filter(|_| maybe).and_then(|k| k.like(&audio));
                // The phrase and what's asked with it.
                if done && maybe && !failed.get() {
                    took(hear_step(len), since.elapsed());
                }
                Heard { text, main, differs, confirmed, voice }
            });
        match spawned {
            Ok(rx) => Some(Job {
                generation: self.generation,
                done,
                lead: self.lead,
                heard: self.heard,
                len,
                level: self.gate.said(),
                since,
                ended: None,
                rx,
                got: None,
                _wanted: wanted,
            }),
            Err(e) => {
                eprintln!("fsc: could not start wake transcription: {e}");
                None
            }
        }
    }

    /// Collect finished transcriptions. Returns (what was heard, what followed
    /// the phrase) once a finished segment starts with the wake phrase.
    pub(crate) fn poll(&mut self, phrase: &str, language: &str) -> Option<(String, String)> {
        while let Some(job) = self.jobs.front_mut() {
            let got = job.got.take().map(Ok).unwrap_or_else(|| job.rx.try_recv());
            let Heard { text: heard, main, differs, confirmed, voice } = match got {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => Heard::default(),
            };
            let Some(job) = self.jobs.pop_front() else { break };
            let hit = wake::match_wake_after(&heard, phrase, job.lead, language);
            if std::env::var_os("FSC_TRACE_WAKE").is_some() {
                eprintln!("TRACE done={} gen={}/{} lead={:?} {heard:?} -> {hit:?}", job.done, job.generation, self.generation, job.lead);
            }
            // Said, but not by the user, when only they may wake FSC.
            let other = voice.filter(|&v| v < speaker::SAME);
            if job.done {
                self.said = (job.level, job.len);
                let would = hit.is_some() || (job.heard && (confirmed || (differs && main.is_some())));
                if let Some(v) = other.filter(|_| would) {
                    eprintln!("fsc: heard the wake phrase in a voice that isn't the user's ({v:.2} like theirs): ignored");
                    self.dropped = job.heard;
                    self.other_voice = true;
                    continue;
                }
                if let Some(t) = job.ended.filter(|_| would) {
                    took(Step::HearWait, t.elapsed());
                }
                if let Some(v) = voice.filter(|_| would) {
                    eprintln!("fsc: the wake phrase was in the user's voice ({v:.2} like theirs)");
                }
                // The command as heard again by the main model: after the
                // phrase if whisper kept that, else (the phrase was in
                // another language, so left out) all of it; or, if it kept
                // nothing like the phrase, what the wake model heard.
                let command = |rest: String| match &main {
                    Some(m) => wake::match_wake_after(m, phrase, wake::Lead::Any(usize::MAX), language)
                        .unwrap_or_else(|| if differs { m.clone() } else { rest }),
                    None => rest,
                };
                if let Some(rest) = hit {
                    return Some((heard, command(rest)));
                }
                if job.heard && confirmed {
                    // All of it is the command, as the main model heard it
                    // if it heard it again (after the phrase, if it kept that).
                    eprintln!("fsc: the whole transcript lost the wake phrase; heard again without the prompt, it was said");
                    let spot = std::mem::take(&mut self.spot_heard);
                    let command = match main {
                        Some(m) => wake::match_wake_after(&m, phrase, wake::Lead::Any(usize::MAX), language).unwrap_or(m),
                        None => heard,
                    };
                    return Some((spot, command));
                }
                if job.heard {
                    self.dropped = true;
                    self.drop_heard = heard.clone();
                }
                if job.heard && differs && let Some(m) = main {
                    self.dropped = false;
                    // The early look heard the phrase but the whole segment's
                    // transcript lost it: whisper can leave out a phrase in
                    // another language than it's set to. Only then (`main`
                    // is heard only when the languages differ); otherwise the
                    // finished transcript has the last word, as a late
                    // correction of a loose early match.
                    return Some((heard, m));
                }
                continue;
            }
            if job.generation != self.generation || self.check != Check::Waiting {
                continue; // that segment is over
            }
            let Some(seg) = self.seg.as_mut() else { continue };
            if hit.is_some() {
                // Heard. The finished segment's transcript also has whatever
                // came before (other speech carried over), so it may sit
                // further in by then.
                self.check = Check::Done;
                self.heard_head = (job.len, job.lead);
                self.lead = wake::Lead::Any(usize::MAX);
                self.heard = true;
                // Not in the user's voice: the finished segment decides,
                // with more to go by, and the popup stays shut meanwhile.
                self.spotted = (job.lead == wake::Lead::Fillers || confirmed) && other.is_none();
                self.spot_heard = heard.clone();
                if self.spotted {
                    took(Step::WakeHeard, job.since.elapsed());
                }
            } else if wake::could_start(&heard, phrase) {
                // Maybe mid-phrase ("hey, uh... fishsticks and"): look again later.
                self.check = Check::Due(seg.len() + RECHECK);
            } else {
                // Not the wake phrase (a TV, a conversation). Carry on with
                // the end of what it heard and all since, so the phrase said
                // over continuing background speech is still caught: from
                // the end of what was heard, not of what there is now, or a
                // slow PC (hearing it long after) skips what came between.
                let keep = seg.split_off(job.len.saturating_sub(OVERLAP).min(seg.len()));
                // The quiet at its end is just as quiet: a pause that was
                // ending still ends it.
                let pause = self.pause;
                self.start(keep, OVERLAP + RECHECK, wake::Lead::Any(OVERLAP_LEADING_WORDS));
                self.pause = pause;
            }
        }
        None
    }
}

/// How much of a finished segment of `len` samples is heard again when its
/// transcript lost a phrase an early check heard in its first `head`: that,
/// and `RECHECK` more (unprompted, whisper needs the words after the phrase
/// to hear its start: "Um, fishsticks and custard" cut there was "and custard").
pub(crate) fn recheck_len(head: usize, len: usize) -> usize {
    (head + RECHECK).min(len)
}

/// The first `n` words of `text`, with "…" if there were more.
pub(crate) fn first_words(text: &str, n: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out = words.iter().take(n).copied().collect::<Vec<_>>().join(" ");
    if words.len() > n {
        out.push('…');
    }
    out
}

pub(crate) fn detect_wake(
    det: &mut WakeDetector,
    fresh: &[f32],
    vad: &mut Vad,
    stt: &Arc<Stt>,
    cfg: &VoiceConfig,
    margin: f32,
    known: Option<Arc<speaker::Known>>,
) -> Option<(String, String)> {
    let end_silence = cfg.end_silence_ms as usize * MIC_RATE as usize / 1000;
    let max_len = cfg.max_utterance_secs as usize * MIC_RATE as usize;
    det.feed(fresh, vad, stt, end_silence, max_len, &cfg.wake_phrase, margin, known);
    det.poll(&cfg.wake_phrase, &stt.language())
}

/// Transcribe a long segment's first part this early to reject non-wake
/// speech (a TV, a conversation) without transcribing all of it.
/// Early: the phrase is shown as heard as soon as an early check hears it.
pub(crate) const EARLY_CHECK: usize = MIC_RATE as usize * 3 / 2;

/// After an early check, look again once this much more has been said.
/// (Not less: over continuous speech, shorter windows cut the phrase.)
pub(crate) const RECHECK: usize = MIC_RATE as usize * 2;

/// What's kept of a rejected segment that's still going: room for the wake
/// phrase to have started just before the cut.
pub(crate) const OVERLAP: usize = MIC_RATE as usize * 2;

/// Words of other speech that can come before the phrase in a look at such
/// speech. That's 4 s of it (`OVERLAP` and `RECHECK`), or 6 when the phrase
/// may just have begun, and all but the last of it can be quick talk. With
/// fewer allowed, the phrase was heard there but not counted, and the next
/// look began after it: "and the weather was lovely, custard fish, what time
/// is it?" (2026-12-25).
pub(crate) const OVERLAP_LEADING_WORDS: usize = 20;
