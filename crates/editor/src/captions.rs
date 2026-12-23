//! Captions from what is said in a recording. macOS recognizes the speech on this Mac, so nothing
//! is uploaded and there is no model to download or to keep in memory.

use std::fmt::Write;
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use block2::RcBlock;
use media::Reason;
use objc2::AnyThread;
use objc2_foundation::{NSError, NSLocale, NSString, NSURL};
use objc2_speech::*;

use crate::cuts::Cuts;
use crate::scene::{Caption, Word};

/// A pause of this many seconds starts a new caption.
const PAUSE: f64 = 0.7;
/// One line at the usual size.
const MAX_LETTERS: usize = 42;
/// Short captions stay a little longer, if there is time.
const MIN_LENGTH: f64 = 1.0;
/// Speech recognition hangs rather than fails when its service is gone.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Whether the user has allowed speech recognition.
pub fn is_allowed() -> bool {
    // SAFETY: a plain lookup.
    let status = unsafe { SFSpeechRecognizer::authorizationStatus() };
    status == SFSpeechRecognizerAuthorizationStatus::Authorized
}

/// Whether macOS will still ask the user. Afterwards, only System Settings can change it.
pub fn can_ask() -> bool {
    // SAFETY: a plain lookup.
    let status = unsafe { SFSpeechRecognizer::authorizationStatus() };
    status == SFSpeechRecognizerAuthorizationStatus::NotDetermined
}

/// Asks for speech recognition. `done` runs on any thread.
pub fn ask(done: impl Fn(bool) + Send + 'static) {
    let block = RcBlock::new(move |status: SFSpeechRecognizerAuthorizationStatus| {
        done(status == SFSpeechRecognizerAuthorizationStatus::Authorized);
    });
    // SAFETY: the app's Info.plist says what this is for.
    unsafe { SFSpeechRecognizer::requestAuthorization(&block) };
}

/// The languages that macOS can recognize, like `de-DE`.
pub fn languages() -> Vec<String> {
    // SAFETY: plain calls.
    let locales = unsafe { SFSpeechRecognizer::supportedLocales() };
    let locales = locales.iter();
    let mut languages: Vec<_> = locales
        .map(|locale| locale.localeIdentifier().to_string())
        .collect();
    languages.sort();
    languages
}

/// Listens to a recording in this language, or in that of the Mac. This asks for the speech recognition permission, and takes a while, so
/// it must not run on the main thread.
pub fn transcribe(video: &Path, language: Option<&str>) -> Result<Vec<Caption>, Reason> {
    let (sender, answer) = channel();
    ask(move |is_allowed| {
        let _ = sender.send(is_allowed);
    });
    if answer.recv() != Ok(true) {
        return Err("allow speech recognition in System Settings to make captions".into());
    }
    // The microphone alone has no music or other sound behind the voice.
    let voice = video.with_extension("mic.m4a");
    let voice = if voice.exists() { &voice } else { video };
    let url = NSURL::from_file_path(voice).ok_or("the file path is not valid")?;
    // SAFETY: plain calls. The handler only uses a channel, so it can run on any thread.
    unsafe {
        let recognizer = SFSpeechRecognizer::alloc();
        let recognizer = match language {
            Some(language) => {
                let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(language));
                SFSpeechRecognizer::initWithLocale(recognizer, &locale)
                    .ok_or("macOS cannot recognize speech in this language")?
            }
            None => SFSpeechRecognizer::init(recognizer)
                .ok_or("macOS cannot recognize speech in the language of this Mac")?,
        };
        if !recognizer.supportsOnDeviceRecognition() {
            return Err(
                "turn on Dictation in System Settings > Keyboard once, so that macOS \
                        can recognize speech without the internet"
                    .into(),
            );
        }
        let request = SFSpeechURLRecognitionRequest::initWithURL(
            SFSpeechURLRecognitionRequest::alloc(),
            &url,
        );
        request.setRequiresOnDeviceRecognition(true);
        request.setAddsPunctuation(true);
        let (sender, results) = channel();
        let handler = RcBlock::new(
            move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
                handle(&sender, result.as_ref(), error.as_ref());
            },
        );
        let task = recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler);
        let mut said = Said::default();
        loop {
            match results.recv_timeout(TIMEOUT) {
                Ok(Heard::Words(words)) => said.add(words),
                Ok(Heard::Finished) => break,
                Ok(Heard::Failed(reason)) => return Err(reason),
                Err(_) => {
                    task.cancel();
                    return Err("macOS stopped recognizing speech".into());
                }
            }
        }
        Ok(captions(&said.words()))
    }
}

enum Heard {
    /// All words since the last long pause.
    Words(Vec<Word>),
    Finished,
    Failed(Reason),
}

fn handle(
    sender: &Sender<Heard>,
    result: Option<&SFSpeechRecognitionResult>,
    error: Option<&NSError>,
) {
    if let Some(result) = result {
        // SAFETY: plain property reads.
        let (words, is_final) = unsafe {
            let segments = result.bestTranscription().segments();
            let words = segments.iter().map(|segment| Word {
                start: segment.timestamp(),
                end: segment.timestamp() + segment.duration(),
                text: segment.substring().to_string(),
            });
            (words.collect(), result.isFinal())
        };
        let _ = sender.send(Heard::Words(words));
        if is_final {
            let _ = sender.send(Heard::Finished);
        }
    } else if let Some(error) = error {
        let _ = sender.send(match error.code() {
            // Nobody said anything.
            1110 => Heard::Finished,
            _ => Heard::Failed(error.localizedDescription().to_string()),
        });
    }
}

/// What was said so far. macOS starts a new list of words after a long pause.
#[derive(Default)]
struct Said {
    earlier: Vec<Word>,
    current: Vec<Word>,
}

impl Said {
    fn add(&mut self, words: Vec<Word>) {
        let Some(first) = words.first() else {
            return;
        };
        if self
            .current
            .last()
            .is_some_and(|last| first.start >= last.end)
        {
            self.earlier.append(&mut self.current);
        }
        self.current = words;
    }

    fn words(mut self) -> Vec<Word> {
        self.earlier.append(&mut self.current);
        self.earlier
    }
}

/// Puts words together into lines that can be read at once.
fn captions(words: &[Word]) -> Vec<Caption> {
    let mut captions: Vec<Caption> = Vec::new();
    let mut is_open = false;
    for word in words {
        let last = captions.last_mut().filter(|last| {
            let letters = last.text.chars().count() + 1 + word.text.chars().count();
            is_open && word.start - last.end < PAUSE && letters <= MAX_LETTERS
        });
        match last {
            Some(last) => {
                last.text.push(' ');
                last.text.push_str(&word.text);
                last.end = word.end;
                last.words.push(word.clone());
            }
            None => captions.push(Caption {
                start: word.start,
                end: word.end,
                text: word.text.clone(),
                words: vec![word.clone()],
            }),
        }
        is_open = !word.text.ends_with(['.', '?', '!', '。', '？', '！']);
    }
    for i in 0..captions.len() {
        let next = captions.get(i + 1).map_or(f64::MAX, |next| next.start);
        let caption = &mut captions[i];
        caption.end = caption.end.max(caption.start + MIN_LENGTH).min(next);
    }
    captions
}

/// The captions as an SRT file, in the time of the finished video.
pub fn srt(captions: &[Caption], cuts: &Cuts) -> String {
    let stamp = |seconds: f64| {
        let ms = (seconds * 1000.0).round() as u64;
        let (hours, minutes) = (ms / 3_600_000, ms / 60_000 % 60);
        format!(
            "{hours:02}:{minutes:02}:{:02},{:03}",
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let mut lines = Vec::new();
    for caption in captions {
        for (start, end) in cuts.pieces(caption.start, caption.end) {
            // Nearly all of it was cut out.
            if end - start >= 0.05 {
                lines.push((start, end, &caption.text));
            }
        }
    }
    // Clips may be in another order than they were recorded.
    lines.sort_by(|(a, ..), (b, ..)| a.total_cmp(b));
    let mut text = String::new();
    for (i, (start, end, words)) in lines.into_iter().enumerate() {
        let (start, end) = (stamp(start), stamp(end));
        let _ = write!(text, "{}\n{start} --> {end}\n{words}\n\n", i + 1);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &[(f64, f64, &str)]) -> Vec<Word> {
        let words = words.iter().map(|(start, end, text)| Word {
            start: *start,
            end: *end,
            text: (*text).into(),
        });
        words.collect()
    }

    #[test]
    fn captions_break_at_sentences_pauses_and_long_lines() {
        let said = words(&[
            (0.0, 0.3, "Hello"),
            (0.3, 0.6, "there."),
            (0.7, 1.0, "Now"),
            (2.5, 2.8, "click"),
            (2.9, 3.0, "this"),
        ]);
        let found = captions(&said);
        let texts: Vec<_> = found.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["Hello there.", "Now", "click this"]);
        // Long enough to read, but never two at once.
        assert_eq!((found[0].end, found[1].end), (0.7, 1.7));

        let long = words(&[(0.0, 1.0, &"a".repeat(30)), (1.0, 2.0, &"b".repeat(12))]);
        assert_eq!(captions(&long).len(), 2);
        assert!(captions(&[]).is_empty());
    }

    #[test]
    fn an_srt_file_follows_the_cuts() {
        let said = words(&[
            (1.0, 2.5, "One."),
            (5.0, 6.5, "Two."),
            (3700.0, 3701.0, "Three."),
        ]);
        let keep = crate::cuts::Part::new;
        let cuts = Cuts::new(&[keep(0.0, 3.0), keep(3690.0, 3702.0)], &[3702.0]);
        let expected = "1\n00:00:01,000 --> 00:00:02,500\nOne.\n\n\
                        2\n00:00:13,000 --> 00:00:14,000\nThree.\n\n";
        assert_eq!(srt(&captions(&said), &cuts), expected);
        // The other way around, and twice as fast.
        let mut cuts = cuts;
        cuts.shift(1, 0);
        cuts.stretch(0, 6.0);
        assert!(srt(&captions(&said), &cuts).starts_with("1\n00:00:05,000 --> 00:00:05,500"));
        let whole = Cuts::new(&[], &[3702.0]);
        assert!(srt(&captions(&said), &whole).contains("01:01:40,000 --> 01:01:41,000"));
    }

    #[test]
    fn words_before_a_long_pause_are_kept() {
        let mut said = Said::default();
        said.add(words(&[(0.0, 0.5, "One")]));
        said.add(words(&[(0.0, 0.5, "One"), (0.6, 1.0, "two")]));
        said.add(words(&[(5.0, 5.5, "Three")]));
        said.add(Vec::new());
        let texts: Vec<_> = said.words().into_iter().map(|word| word.text).collect();
        assert_eq!(texts, ["One", "two", "Three"]);
    }
}
