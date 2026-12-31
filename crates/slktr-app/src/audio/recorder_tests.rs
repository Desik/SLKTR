use super::*;
use slktr_core::recording::find_unfinished;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;

const RATE: u32 = 48_000;
const LIMIT: Duration = Duration::from_secs(10);

/// A folder of its own under the temporary folder, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "slktr-recorder-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn sub(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn files(folder: &Path) -> usize {
    std::fs::read_dir(folder).unwrap().count()
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Frames `first..first + count`, each with its own number, so that a move shows.
fn numbered(first: usize, count: usize) -> Vec<[f32; 2]> {
    (first..first + count)
        .map(|n| [(n + 1) as f32, -((n + 1) as f32)])
        .collect()
}

fn push(tap: &mut CaptureTap, frames: &[[f32; 2]]) {
    for &frame in frames {
        tap.push(frame, [0.0; 2], [0.0; 2]);
    }
    tap.end_block();
}

/// A stereo disk in memory.
#[derive(Default)]
struct FakeSink {
    samples: Vec<f32>,
    /// Frames that `write` took, for the test thread.
    written: Arc<AtomicUsize>,
    /// The first write reports that it started and waits, as a stalled drive does.
    stall: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
    fail: bool,
    free: Option<u64>,
}

impl TakeSink for FakeSink {
    fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        if let Some((started, resume)) = self.stall.take() {
            started.send(()).unwrap();
            resume.recv_timeout(LIMIT).unwrap();
        }
        if self.fail {
            return Err("broken".into());
        }
        self.samples.extend_from_slice(samples);
        self.written.fetch_add(samples.len() / 2, Ordering::Release);
        Ok(())
    }

    fn write_gap(&mut self, frames: u64) -> Result<(), String> {
        let length = self.samples.len() + frames as usize * 2;
        self.samples.resize(length, 0.0);
        Ok(())
    }

    fn checkpoint(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn free_space(&self) -> Option<u64> {
        self.free
    }
}

/// Runs the writer loop on its own thread.
fn run_reader(
    mut reader: TapReader,
    mut sink: FakeSink,
) -> JoinHandle<(FakeSink, Result<(), String>, Option<u64>)> {
    std::thread::spawn(move || {
        let space = Space::new();
        let result = reader.run(&mut sink, &space);
        (sink, result, space.get())
    })
}

#[test]
fn stalled_disk_gets_silence_where_frames_were_lost() {
    let (mut tap, reader) = capture_pair(RATE, 1_000, None);
    let status = reader.status.clone();
    let (started_sender, started) = mpsc::channel();
    let (resume, resume_receiver) = mpsc::channel();
    push(&mut tap, &numbered(0, 100));
    let writer = run_reader(
        reader,
        FakeSink {
            stall: Some((started_sender, resume_receiver)),
            ..FakeSink::default()
        },
    );
    started.recv_timeout(LIMIT).unwrap();
    // The ring takes 1,000 of these, and 500 are lost.
    push(&mut tap, &numbered(100, 1_500));
    resume.send(()).unwrap();
    wait_until(|| tap.frames.slots() == 1_000);
    push(&mut tap, &numbered(1_600, 200));
    status.request_stop(StopReason::User);
    assert!(!tap.begin_block());

    let (sink, result, _) = writer.join().unwrap();
    assert_eq!(result, Ok(()));
    let mut expected = numbered(0, 1_800);
    expected[1_100..1_600].fill([0.0; 2]);
    assert!(sink.samples == expected.as_flattened());
    assert_eq!(status.timeline.load(Ordering::Relaxed), 1_800);
    assert_eq!(status.lost.load(Ordering::Relaxed), 500);

    // Too much lost time ends the take, and the file still has the full length. At 100 frames
    // per second, the limit is 3,000 frames.
    let (mut tap, mut reader) = capture_pair(100, 200, None);
    push(&mut tap, &numbered(0, 3_200));
    assert!(tap.begin_block(), "the limit itself is allowed");
    push(&mut tap, &numbered(3_200, 1));
    assert!(!tap.begin_block());
    assert_eq!(reader.status.reason(), StopReason::TooSlow);
    let mut sink = FakeSink::default();
    assert_eq!(reader.run(&mut sink, &Space::new()), Ok(()));
    assert_eq!(sink.samples.len(), 3_201 * 2);
    assert!(sink.samples[400..].iter().all(|&sample| sample == 0.0));
}

#[test]
fn broken_or_full_disk_stops_the_take_and_unknown_space_does_not() {
    let (mut tap, mut reader) = capture_pair(RATE, 1_000, None);
    push(&mut tap, &numbered(0, 10));
    let mut sink = FakeSink {
        fail: true,
        ..FakeSink::default()
    };
    assert_eq!(reader.run(&mut sink, &Space::new()), Err("broken".into()));
    assert_eq!(reader.status.reason(), StopReason::WriteFailed);
    assert!(!tap.begin_block());

    let (mut tap, reader) = capture_pair(RATE, 1_000, None);
    let status = reader.status.clone();
    push(&mut tap, &numbered(0, 10));
    let sink = FakeSink {
        free: Some(MIN_FREE_BYTES - 1),
        ..FakeSink::default()
    };
    let (sink, result, space) = run_reader(reader, sink).join().unwrap();
    assert_eq!((result, space), (Ok(()), Some(MIN_FREE_BYTES - 1)));
    assert_eq!(status.reason(), StopReason::DiskFull);
    assert!(status.stopping());
    assert_eq!(sink.samples.len(), 20);

    let (mut tap, reader) = capture_pair(RATE, 1_000, None);
    let status = reader.status.clone();
    let sink = FakeSink::default();
    let written = sink.written.clone();
    let writer = run_reader(reader, sink);
    // The second batch is written after the first look at the free space.
    for batch in 1..=2 {
        push(&mut tap, &numbered(0, 10));
        wait_until(|| written.load(Ordering::Acquire) == batch * 10);
    }
    assert!(!status.stopping());
    status.request_stop(StopReason::User);
    assert!(!tap.begin_block());
    let (_, result, space) = writer.join().unwrap();
    assert_eq!((result, space), (Ok(()), None));
}

/// The audio thread's side of a [`Recorder`], driven by hand.
struct Audio {
    port: TapPort,
    tap: Option<Box<CaptureTap>>,
}

impl Audio {
    fn new(recorder: &Recorder) -> Self {
        Self {
            port: recorder.take_port().unwrap(),
            tap: None,
        }
    }

    fn block(&mut self, frames: &[[f32; 2]]) {
        self.port.begin_block(&mut self.tap);
        if let Some(tap) = &mut self.tap {
            push(tap, frames);
        }
    }
}

fn start(recorder: &Recorder, manifest_dir: &Path, folder: Option<PathBuf>) -> Result<(), String> {
    let options = RecordingOptions {
        folder,
        multitrack: false,
    };
    recorder.start(manifest_dir, options, &ParamStore::new(), || RATE)
}

fn wait_event(recorder: &Recorder) -> RecorderEvent {
    let mut event = None;
    wait_until(|| {
        event = recorder.poll();
        event.is_some()
    });
    event.unwrap()
}

fn wait_stopped(recorder: &Recorder) -> StoppedTake {
    match wait_event(recorder) {
        RecorderEvent::Stopped(stopped) => stopped,
        other => panic!("expected a stopped take, got {other:?}"),
    }
}

fn wait_saved(recorder: &Recorder) -> Result<PathBuf, String> {
    match wait_event(recorder) {
        RecorderEvent::Saved(result) => result,
        other => panic!("expected a save, got {other:?}"),
    }
}

fn read_wav(path: &Path) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).unwrap();
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, RATE);
    reader.samples::<f32>().map(Result::unwrap).collect()
}

#[test]
fn take_is_recorded_kept_until_it_is_saved_and_leaves_no_files() {
    let folder = Folder::new();
    let (own, user, out) = (folder.sub("own"), folder.sub("user"), folder.sub("out"));
    let recorder = Recorder::new();
    let mut audio = Audio::new(&recorder);
    start(&recorder, &own, Some(user.clone())).unwrap();
    // Above 0 dBFS too.
    let frames = [[0.5, -0.5], [1.5, -2.25], [4.0, -8.0]];
    audio.block(&frames);
    assert!(recorder.is_capturing());
    recorder.stop();
    audio.block(&frames);
    assert!(audio.tap.is_none());
    let stopped = wait_stopped(&recorder);
    assert_eq!(stopped.reason, StopReason::User);
    assert_eq!(stopped.error, None);
    assert_eq!(stopped.bytes, 3 * 8);
    assert_eq!(stopped.seconds, 3.0 / f64::from(RATE));
    let id = stopped.id.unwrap();

    // A waiting take cannot be lost.
    assert!(start(&recorder, &own, None).is_err());
    assert!(!recorder.discard(id + 1));
    assert!(recorder.save(id + 1, out.join("wrong.wav")).is_err());
    // An impossible destination gives the take back.
    recorder
        .save(id, out.join("missing").join("set.wav"))
        .unwrap();
    assert!(wait_saved(&recorder).is_err());
    assert!(start(&recorder, &own, None).is_err());
    let saved = out.join("set.wav");
    recorder.save(id, saved.clone()).unwrap();
    assert_eq!(wait_saved(&recorder), Ok(saved.clone()));
    assert_eq!(read_wav(&saved), frames.as_flattened());
    assert_eq!((files(&own), files(&user), files(&out)), (0, 0, 1));
}

#[test]
fn take_ends_without_audio_on_a_new_rate_and_in_a_fallback_folder() {
    let folder = Folder::new();
    let own = folder.sub("own");
    let recorder = Recorder::new();
    let mut audio = Audio::new(&recorder);

    // No audio ever runs: there is nothing to keep.
    start(&recorder, &own, None).unwrap();
    recorder.stop();
    let stopped = wait_stopped(&recorder);
    assert_eq!((stopped.id, stopped.error), (None, None));
    assert_eq!(files(&own), 0);

    // The audio stops during a take: what is there stays.
    start(&recorder, &own, None).unwrap();
    audio.block(&numbered(0, 50));
    recorder.stop();
    let stopped = wait_stopped(&recorder);
    assert_eq!(stopped.bytes, 50 * 8);
    assert!(recorder.discard(stopped.id.unwrap()));
    assert_eq!(files(&own), 0);

    start(&recorder, &own, None).unwrap();
    audio.block(&numbered(0, 30));
    recorder.rate_changed();
    let stopped = wait_stopped(&recorder);
    assert_eq!(stopped.reason, StopReason::RateChanged);
    assert_eq!(stopped.bytes, 30 * 8);
    assert!(recorder.discard(stopped.id.unwrap()));

    let missing = folder.0.join("unplugged");
    start(&recorder, &own, Some(missing.clone())).unwrap();
    wait_until(|| {
        recorder
            .progress()
            .is_some_and(|progress| progress.own_folder)
    });
    audio.block(&numbered(0, 20));
    recorder.stop();
    audio.block(&[]);
    let stopped = wait_stopped(&recorder);
    assert_eq!((stopped.bytes, stopped.error), (20 * 8, None));
    assert!(!missing.exists());
    assert!(recorder.discard(stopped.id.unwrap()));
    assert_eq!(files(&own), 0);
}

/// Leaves a take behind as an earlier run would.
fn leftover(folder: &Path, frames: usize) {
    let mut take = ActiveTake::create(NewTake {
        manifest_dir: folder.to_path_buf(),
        audio_dir: folder.to_path_buf(),
        format: TakeFormat {
            sample_rate: RATE,
            channels: 2,
        },
    })
    .unwrap();
    take.write(&vec![0.25; frames * 2]).unwrap();
    take.checkpoint().unwrap();
}

#[test]
fn recovered_takes_come_one_at_a_time_and_stay_until_handled() {
    let folder = Folder::new();
    let (own, out) = (folder.sub("own"), folder.sub("out"));
    for frames in [100, 200, 300, 400] {
        leftover(&own, frames);
    }
    let recorder = Recorder::new();
    recorder.add_recovered(find_unfinished(&own));

    let first = recorder.next_recovered().unwrap();
    assert_eq!((first.bytes, first.waiting), (100 * 8, 3));
    assert!(recorder.next_recovered().is_none(), "one at a time");
    assert!(start(&recorder, &own, None).is_err());
    assert!(recorder.discard(first.id));

    let second = recorder.next_recovered().unwrap();
    assert_eq!((second.bytes, second.waiting), (200 * 8, 2));
    // A late answer about the first take.
    assert!(!recorder.discard(first.id));
    assert!(recorder.save(first.id, out.join("late.wav")).is_err());
    let saved = out.join("second.wav");
    recorder.save(second.id, saved.clone()).unwrap();
    assert_eq!(wait_saved(&recorder), Ok(saved.clone()));
    assert_eq!(read_wav(&saved).len(), 200 * 2);

    let third = recorder.next_recovered().unwrap();
    assert_eq!((third.bytes, third.waiting), (300 * 8, 1));
    drop(recorder);
    let left: Vec<u64> = find_unfinished(&own)
        .iter()
        .map(StoredTake::frames)
        .collect();
    assert_eq!(left, [300, 400]);
}

#[test]
fn closing_during_a_take_finishes_the_file() {
    let folder = Folder::new();
    let own = folder.sub("own");
    let recorder = Recorder::new();
    let mut audio = Audio::new(&recorder);
    start(&recorder, &own, None).unwrap();
    audio.block(&numbered(0, 40));
    recorder.close();
    assert!(!recorder.is_capturing());
    drop(recorder);
    let found = find_unfinished(&own);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].frames(), 40);
    assert_eq!(
        read_wav(found[0].audio_path()),
        numbered(0, 40).as_flattened()
    );
}
