//! Speech to text by macOS on this Mac. Every request demands on-device
//! recognition, so what is said never leaves the computer.

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_avf_audio::{AVAudioFormat, AVAudioPCMBuffer};
use objc2_foundation::{NSArray, NSBundle, NSError, NSLocale, NSOperationQueue, NSString};
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognizer,
    SFSpeechRecognizerAuthorizationStatus as Permission,
};

const USAGE: &str = "NSSpeechRecognitionUsageDescription";
/// Time for the person to answer the question of the system.
const ANSWER: Duration = Duration::from_secs(120);
const FIRST_WORDS: Duration = Duration::from_secs(60);
/// Some versions of macOS never call a result final. The words so far are
/// complete when none follow for this long.
const QUIET: Duration = Duration::from_secs(12);
/// Names the recognizer would otherwise write as other words.
const NAMES: [&str; 10] = [
    "Terax",
    "Claude",
    "Claude Code",
    "Codex",
    "GitHub",
    "pull request",
    "worktree",
    "commit",
    "repo",
    "TypeScript",
];
/// "No speech detected" in kAFAssistantErrorDomain.
const NO_SPEECH: isize = 1110;

/// Can this Mac write the person's language by itself?
pub fn ready(ask: bool) -> Result<(), String> {
    recognizer()?;
    let mut permission = unsafe { SFSpeechRecognizer::authorizationStatus() };
    if ask && permission == Permission::NotDetermined {
        // Without its text in the app the system ends the process.
        let text = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(USAGE));
        if text.is_none() {
            return Err("Voice is missing in this build of Terax.".into());
        }
        let (send, answer) = mpsc::channel();
        let block = RcBlock::new(move |permission| {
            let _ = send.send(permission);
        });
        unsafe { SFSpeechRecognizer::requestAuthorization(&block) };
        permission = answer
            .recv_timeout(ANSWER)
            .map_err(|_| "macOS did not allow speech recognition.")?;
    }
    if permission == Permission::Denied || permission == Permission::Restricted {
        return Err("Speech recognition is off for Terax in System Settings.".into());
    }
    Ok(())
}

pub fn transcribe(rate: u32, samples: &[i16]) -> Result<String, String> {
    if unsafe { SFSpeechRecognizer::authorizationStatus() } != Permission::Authorized {
        return Err("Speech recognition is off for Terax in System Settings.".into());
    }
    let recognizer = recognizer()?;
    let buffer = buffer(rate, samples)?;
    let request = unsafe { SFSpeechAudioBufferRecognitionRequest::new() };
    let (send, events) = mpsc::channel();
    let block = RcBlock::new(
        move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
            // SAFETY: the system passes null or an object that lives through the call.
            let event = match (unsafe { result.as_ref() }, unsafe { error.as_ref() }) {
                (Some(result), _) => Event::from(result),
                (None, Some(error)) => Event::Failed {
                    code: error.code(),
                    text: error.localizedDescription().to_string(),
                },
                (None, None) => return,
            };
            let _ = send.send(event);
        },
    );
    let task = unsafe {
        recognizer.setQueue(&NSOperationQueue::new());
        request.setRequiresOnDeviceRecognition(true);
        request.setAddsPunctuation(true);
        request.setShouldReportPartialResults(true);
        let names = NAMES.map(NSString::from_str);
        request.setContextualStrings(&NSArray::from_retained_slice(&names));
        let task = recognizer.recognitionTaskWithRequest_resultHandler(&request, &block);
        request.appendAudioPCMBuffer(&buffer);
        request.endAudio();
        task
    };
    let text = listen(|wait| events.recv_timeout(wait).ok());
    unsafe { task.cancel() };
    text
}

#[derive(Debug)]
enum Event {
    Words {
        text: String,
        /// The recognizer closed this stretch of speech.
        closed: bool,
        last: bool,
    },
    Failed {
        code: isize,
        text: String,
    },
}

impl From<&SFSpeechRecognitionResult> for Event {
    fn from(result: &SFSpeechRecognitionResult) -> Self {
        unsafe {
            Self::Words {
                text: result.bestTranscription().formattedString().to_string(),
                closed: result.speechRecognitionMetadata().is_some(),
                last: result.isFinal(),
            }
        }
    }
}

fn listen(mut next: impl FnMut(Duration) -> Option<Event>) -> Result<String, String> {
    let mut heard = Heard::default();
    let mut wait = FIRST_WORDS;
    loop {
        match next(wait) {
            Some(Event::Words { text, closed, last }) => {
                heard.words(text, closed || last);
                if last {
                    return Ok(heard.text());
                }
                wait = QUIET;
            }
            Some(Event::Failed {
                code: NO_SPEECH, ..
            }) => return Ok(heard.text()),
            Some(Event::Failed { text, .. }) => return Err(text),
            None if heard.is_empty() => return Err("macOS did not answer.".into()),
            None => return Ok(heard.text()),
        }
    }
}

/// After a pause the on-device recognizer starts its text again from nothing,
/// so what came before the pause has to be kept here.
#[derive(Default)]
struct Heard {
    done: Vec<String>,
    now: String,
}

fn plain(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        })
        .filter(|word: &String| !word.is_empty())
        .collect()
}

impl Heard {
    fn words(&mut self, text: String, closed: bool) {
        let words = plain(&text);
        if words.is_empty() {
            if closed {
                self.close();
            }
            return;
        }
        let before = plain(&self.now);
        // The recognizer corrects its last words, but a new stretch is shorter
        // and starts with another word.
        if words.len() < before.len() && words.first() != before.first() {
            self.close();
        }
        let done = plain(&self.text_of_done());
        if closed && !done.is_empty() {
            if words.starts_with(&done) {
                self.done.clear();
            } else if done.ends_with(&words) {
                self.now.clear();
                return;
            }
        }
        self.now = text;
        if closed {
            self.close();
        }
    }

    fn close(&mut self) {
        if !self.now.is_empty() {
            self.done.push(std::mem::take(&mut self.now));
        }
    }

    fn text_of_done(&self) -> String {
        self.done.join(" ")
    }

    fn is_empty(&self) -> bool {
        self.done.is_empty() && self.now.is_empty()
    }

    fn text(mut self) -> String {
        self.close();
        self.text_of_done()
    }
}

fn buffer(rate: u32, samples: &[i16]) -> Result<Retained<AVAudioPCMBuffer>, String> {
    let failed = || "macOS cannot read the recording.".to_string();
    let frames = u32::try_from(samples.len()).map_err(|_| failed())?;
    unsafe {
        let format = AVAudioFormat::initStandardFormatWithSampleRate_channels(
            AVAudioFormat::alloc(),
            f64::from(rate),
            1,
        )
        .ok_or_else(failed)?;
        let buffer = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
            AVAudioPCMBuffer::alloc(),
            &format,
            frames,
        )
        .ok_or_else(failed)?;
        let channels = buffer.floatChannelData();
        if channels.is_null() || buffer.frameCapacity() < frames {
            return Err(failed());
        }
        // SAFETY: the standard format has one channel of `frameCapacity` floats,
        // which is at least `frames`, and nobody else holds the new buffer.
        let floats = std::slice::from_raw_parts_mut((*channels).as_ptr(), samples.len());
        for (float, sample) in floats.iter_mut().zip(samples) {
            *float = f32::from(*sample) / 32_768.0;
        }
        buffer.setFrameLength(frames);
        Ok(buffer)
    }
}

/// The recognizer for the first language of the person that works on this Mac.
fn recognizer() -> Result<Retained<SFSpeechRecognizer>, String> {
    let language = NSLocale::preferredLanguages()
        .firstObject()
        .map_or_else(|| "en-US".into(), |language| language.to_string());
    let supported: Vec<String> = unsafe { SFSpeechRecognizer::supportedLocales() }
        .iter()
        .map(|locale| locale.localeIdentifier().to_string())
        .collect();
    candidates(&language, supported)
        .iter()
        .find_map(|id| {
            let locale =
                NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &NSString::from_str(id));
            let recognizer = unsafe {
                SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale)
            }?;
            unsafe { recognizer.supportsOnDeviceRecognition() }.then_some(recognizer)
        })
        .ok_or_else(|| {
            let locale = NSLocale::currentLocale();
            let code = NSString::from_str(language.split(['-', '_']).next().unwrap_or("en"));
            let name = locale
                .localizedStringForLanguageCode(&code)
                .map_or(language, |name| name.to_string());
            format!("This Mac has no offline dictation for {name}.")
        })
}

/// The regions of one language, the person's own first, then the one that
/// names the language, like de-DE. Another language is never a substitute.
fn candidates(language: &str, supported: Vec<String>) -> Vec<String> {
    let parts = |id: &str| -> (String, String) {
        let mut parts = id.split(['-', '_']);
        let language = parts.next().unwrap_or_default().to_ascii_lowercase();
        let region = parts.next_back().unwrap_or_default().to_ascii_uppercase();
        (language, region)
    };
    let (own, region) = parts(language);
    let mut found: Vec<String> = supported
        .into_iter()
        .filter(|id| parts(id).0 == own)
        .collect();
    found.sort_by_key(|id| {
        let (_, theirs) = parts(id);
        let rank = if theirs == region {
            0
        } else if theirs == "US" || theirs == own.to_ascii_uppercase() {
            1
        } else {
            2
        };
        (rank, id.clone())
    });
    found
}

#[cfg(test)]
#[path = "tests/apple.rs"]
mod tests;
