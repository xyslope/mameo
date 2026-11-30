use super::{deliver_transcription, samples_to_wav, save_diagnostic_audio};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use mameo::microphone::DEFAULT_DEVICE;
use mameo::transcription::{self, soniox};
use mameo::{load_transcription_prompt, trim_digital_silence, Config, MicrophoneMode};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

pub enum Command {
    Start,
    Release(Instant),
    Refresh,
    Exit,
}

enum Recording {
    Buffered(Vec<f32>, Config),
    Live(SyncSender<Vec<f32>>, soniox::StreamControl),
}

struct Input {
    _stream: cpal::Stream,
    id: cpal::DeviceId,
    sample_rate: u32,
    failed: Arc<AtomicBool>,
}

impl Input {
    fn open(
        device: &cpal::Device,
        id: cpal::DeviceId,
        recording: Arc<Mutex<Option<Recording>>>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let config = device.default_input_config()?;
        let sample_rate = config.sample_rate();
        let channels = usize::from(config.channels());
        let failed = Arc::new(AtomicBool::new(false));
        let failed_callback = Arc::clone(&failed);

        fn build<T>(
            device: &cpal::Device,
            config: &cpal::StreamConfig,
            channels: usize,
            recording: Arc<Mutex<Option<Recording>>>,
            failed: Arc<AtomicBool>,
        ) -> Result<cpal::Stream, cpal::BuildStreamError>
        where
            T: cpal::SizedSample,
            f32: cpal::FromSample<T>,
        {
            use cpal::Sample;

            device.build_input_stream(
                config,
                move |data: &[T], _: &_| {
                    let mut recording = recording.lock().unwrap();
                    let mono = || {
                        data.chunks_exact(channels).map(|frame| {
                            frame
                                .iter()
                                .map(|&sample| f32::from_sample(sample))
                                .sum::<f32>()
                                / channels as f32
                        })
                    };
                    match recording.as_mut() {
                        Some(Recording::Buffered(samples, _)) => samples.extend(mono()),
                        Some(Recording::Live(sender, control)) => {
                            if let Err(TrySendError::Full(_)) = sender.try_send(mono().collect()) {
                                control.overflowed.store(true, Ordering::Relaxed);
                            }
                        }
                        None => {}
                    }
                },
                move |error| {
                    eprintln!("Audio stream error: {error}");
                    failed.store(true, Ordering::Release);
                },
                None,
            )
        }

        let stream_config = config.config();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => {
                build::<f32>(device, &stream_config, channels, recording, failed_callback)?
            }
            cpal::SampleFormat::I16 => {
                build::<i16>(device, &stream_config, channels, recording, failed_callback)?
            }
            cpal::SampleFormat::I24 => {
                build::<cpal::I24>(device, &stream_config, channels, recording, failed_callback)?
            }
            cpal::SampleFormat::I32 => {
                build::<i32>(device, &stream_config, channels, recording, failed_callback)?
            }
            cpal::SampleFormat::U8 => {
                build::<u8>(device, &stream_config, channels, recording, failed_callback)?
            }
            cpal::SampleFormat::U16 => {
                build::<u16>(device, &stream_config, channels, recording, failed_callback)?
            }
            cpal::SampleFormat::U24 => {
                build::<cpal::U24>(device, &stream_config, channels, recording, failed_callback)?
            }
            cpal::SampleFormat::U32 => {
                build::<u32>(device, &stream_config, channels, recording, failed_callback)?
            }
            format => return Err(format!("未対応のマイク音声形式: {format}").into()),
        };
        stream.play()?;
        Ok(Self {
            _stream: stream,
            id,
            sample_rate,
            failed,
        })
    }

    fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

fn keep_input(
    mode: MicrophoneMode,
    last_release: Option<Instant>,
    minutes: u32,
    now: Instant,
) -> bool {
    match mode {
        MicrophoneMode::OnDemand => false,
        MicrophoneMode::Timeout => last_release.is_some_and(|release| {
            now.saturating_duration_since(release) < Duration::from_secs(u64::from(minutes) * 60)
        }),
        MicrophoneMode::Always => true,
    }
}

struct Capture {
    host: cpal::Host,
    input: Option<Input>,
    recording: Arc<Mutex<Option<Recording>>>,
    last_release: Option<Instant>,
    config: Arc<RwLock<Config>>,
    base: PathBuf,
    status: Sender<Option<String>>,
    issue: Option<String>,
}

pub fn run(
    commands: Receiver<Command>,
    config: Arc<RwLock<Config>>,
    base: PathBuf,
    status: Sender<Option<String>>,
) {
    let mut capture = Capture {
        host: cpal::default_host(),
        input: None,
        recording: Arc::new(Mutex::new(None)),
        last_release: None,
        config,
        base,
        status,
        issue: None,
    };
    capture.refresh();
    loop {
        match commands.recv_timeout(Duration::from_millis(500)) {
            Ok(Command::Start) => capture.start(),
            Ok(Command::Release(at)) => {
                capture.release(at);
                capture.refresh();
            }
            Ok(Command::Refresh) | Err(mpsc::RecvTimeoutError::Timeout) => capture.refresh(),
            Ok(Command::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                capture.cancel();
                break;
            }
        }
    }
}

impl Capture {
    fn report(&mut self, issue: Option<String>) {
        if self.issue != issue {
            self.issue.clone_from(&issue);
            let _ = self.status.send(issue);
        }
    }

    fn cancel(&mut self) {
        if let Some(Recording::Live(_sender, control)) = self.recording.lock().unwrap().take() {
            control.overflowed.store(true, Ordering::Relaxed);
        }
        self.input = None;
    }

    fn refresh(&mut self) {
        if self.input.as_ref().is_some_and(Input::failed) {
            self.cancel();
            self.report(Some("マイクとの接続が切れました。".into()));
        }
        if self.recording.lock().unwrap().is_some() {
            return;
        }
        let config = self.config.read().unwrap();
        if !keep_input(
            config.microphone_mode,
            self.last_release,
            config.microphone_keepalive_minutes,
            Instant::now(),
        ) {
            self.input = None;
            return;
        }

        let selected = config.microphone_device.clone();
        drop(config);
        self.ensure_input(&selected);
    }

    fn ensure_input(&mut self, selected: &str) -> bool {
        let device = if selected == DEFAULT_DEVICE {
            self.host.default_input_device()
        } else {
            selected.parse().ok().and_then(|id| {
                self.host
                    .device_by_id(&id)
                    .filter(DeviceTrait::supports_input)
            })
        };
        let Some((device, id)) = device.and_then(|device| {
            let id = device.id().ok()?;
            Some((device, id))
        }) else {
            self.input = None;
            self.report(Some(if selected == DEFAULT_DEVICE {
                "Windows の既定の入力マイクが見つかりません。".into()
            } else {
                "選択したマイクが見つかりません。接続を確認してください。".into()
            }));
            return false;
        };

        if !self
            .input
            .as_ref()
            .is_some_and(|input| input.id == id && !input.failed())
        {
            self.input = None;
            match Input::open(&device, id, Arc::clone(&self.recording)) {
                Ok(input) => self.input = Some(input),
                Err(error) => {
                    self.report(Some(format!("マイクを開けませんでした。\n{error}")));
                    return false;
                }
            }
        }
        self.report(None);
        true
    }

    fn start(&mut self) {
        if self.recording.lock().unwrap().is_some() {
            return;
        }
        let request = self.config.read().unwrap().clone();
        if !keep_input(
            request.microphone_mode,
            self.last_release.take(),
            request.microphone_keepalive_minutes,
            Instant::now(),
        ) {
            self.input = None;
        }
        if !self.ensure_input(&request.microphone_device) {
            return;
        }
        let sample_rate = self.input.as_ref().unwrap().sample_rate;
        let recording = if request
            .transcription_provider
            .trim()
            .eq_ignore_ascii_case("soniox")
        {
            let (sender, receiver) = mpsc::sync_channel(512);
            let control = soniox::StreamControl::default();
            let worker_control = control.clone();
            let config = Arc::clone(&self.config);
            let base = self.base.clone();
            // Publish the channel before the worker starts so the next audio callback can use it.
            *self.recording.lock().unwrap() = Some(Recording::Live(sender, control));
            thread::spawn(move || {
                transcribe_live(
                    request,
                    sample_rate,
                    receiver,
                    worker_control,
                    &config,
                    &base,
                );
            });
            return;
        } else {
            Recording::Buffered(Vec::new(), request)
        };
        *self.recording.lock().unwrap() = Some(recording);
    }

    fn release(&mut self, at: Instant) {
        let Some(input) = self.input.as_ref() else {
            return;
        };
        if input.failed() {
            self.cancel();
            self.report(Some("マイクとの接続が切れました。".into()));
            return;
        }
        let Some(recording) = self.recording.lock().unwrap().take() else {
            return;
        };
        self.last_release = Some(at);
        match recording {
            Recording::Live(_sender, control) => {
                *control.released_at.lock().unwrap() = Some(at);
            }
            Recording::Buffered(samples, request) => {
                let sample_rate = input.sample_rate;
                if samples.len() < (sample_rate as usize / 5) {
                    return;
                }
                let base = self.base.clone();
                let config = Arc::clone(&self.config);
                thread::spawn(move || {
                    transcribe_buffered(samples, sample_rate, &request, &config, &base)
                });
            }
        }
    }
}

fn transcribe_live(
    request: Config,
    sample_rate: u32,
    receiver: Receiver<Vec<f32>>,
    control: soniox::StreamControl,
    config: &RwLock<Config>,
    base: &Path,
) {
    let prompt = load_transcription_prompt(base, &request.llm_prompt_file);
    match soniox::transcribe_stream(&request, sample_rate, receiver, control, &prompt) {
        Ok(result) => {
            eprintln!("Soniox finalization: {}ms", result.finalize_ms);
            let timing = serde_json::json!({
                "connection_ms": result.connection_ms,
                "release_to_finalize_request_ms": result.release_to_finalize_request_ms,
                "finalize_ms": result.finalize_ms,
                "release_to_result_ms": result.release_to_result_ms,
            });
            let diagnostic = if request.debug_transcription && !result.diagnostic_samples.is_empty()
            {
                samples_to_wav(&result.diagnostic_samples, sample_rate)
                    .ok()
                    .and_then(|wav| save_diagnostic_audio(base, &wav))
            } else {
                None
            };
            deliver_transcription(
                result.text,
                &request,
                config,
                diagnostic.as_deref(),
                Some(&timing),
            );
        }
        Err(error) => eprintln!("Streaming transcription failed: {error}"),
    }
}

fn transcribe_buffered(
    samples: Vec<f32>,
    sample_rate: u32,
    request: &Config,
    config: &RwLock<Config>,
    base: &Path,
) {
    let samples = trim_digital_silence(&samples);
    if samples.is_empty() {
        return;
    }
    if let Ok(wav) = samples_to_wav(samples, sample_rate) {
        let prompt = load_transcription_prompt(base, &request.llm_prompt_file);
        let diagnostic = if request.debug_transcription {
            save_diagnostic_audio(base, &wav)
        } else {
            None
        };
        match transcription::transcribe(request, wav, &prompt) {
            Ok(text) => deliver_transcription(text, request, config, diagnostic.as_deref(), None),
            Err(error) => eprintln!("Transcription failed: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_expires_at_the_deadline_and_resets_after_each_release() {
        let start = Instant::now();
        let later = start + Duration::from_secs(60);
        assert!(!keep_input(MicrophoneMode::OnDemand, Some(start), 5, start));
        assert!(keep_input(MicrophoneMode::Always, None, 0, start));
        assert!(!keep_input(MicrophoneMode::Timeout, None, 1, start));
        assert!(keep_input(
            MicrophoneMode::Timeout,
            Some(start),
            1,
            later - Duration::from_millis(1)
        ));
        assert!(!keep_input(MicrophoneMode::Timeout, Some(start), 1, later));
        assert!(keep_input(MicrophoneMode::Timeout, Some(later), 1, later));
    }

    #[test]
    #[ignore = "requires a Windows input device; opens the stream and discards all samples"]
    fn wasapi_idle_stream_lifecycle() {
        let host = cpal::default_host();
        let id = host.default_input_device().unwrap().id().unwrap();
        let (status, _) = mpsc::channel();
        let mut capture = Capture {
            host,
            input: None,
            recording: Arc::new(Mutex::new(None)),
            last_release: None,
            config: Arc::new(RwLock::new(Config {
                microphone_device: id.to_string(),
                microphone_keepalive_minutes: 1,
                ..Config::default()
            })),
            base: PathBuf::new(),
            status,
            issue: None,
        };

        capture.refresh();
        assert!(capture.input.is_none());
        capture.config.write().unwrap().microphone_mode = MicrophoneMode::Always;
        capture.refresh();
        assert_eq!(
            capture.input.as_ref().map(|input| &input.id),
            Some(&id),
            "{:?}",
            capture.issue
        );

        capture.config.write().unwrap().microphone_mode = MicrophoneMode::Timeout;
        capture.last_release = Some(Instant::now());
        capture.refresh();
        assert!(capture.input.is_some());
        assert!(capture.recording.lock().unwrap().is_none());
        capture.last_release = Some(Instant::now() - Duration::from_secs(60));
        capture.refresh();
        assert!(capture.input.is_none());

        capture.config.write().unwrap().microphone_mode = MicrophoneMode::Always;
        capture.refresh();
        assert!(capture.input.is_some(), "{:?}", capture.issue);
        capture.cancel();
        assert!(capture.input.is_none());
    }
}
