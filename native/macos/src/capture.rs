//! Records the main display through `ScreenCaptureKit` into an H.264 movie stamped with wall-clock time, and
//! asks `VideoToolbox` whether this Mac encodes H.264 in hardware.
//!
//! A [`Session`] runs inside the calling process. Frames arrive on a capture queue, a heartbeat shows a still
//! screen again every tenth of a second, and the caller finishes or aborts. The writer's state sits behind one
//! lock, so frames, heartbeats and the finish each see it whole.

use std::path::Path;
use std::ptr::NonNull;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use dispatch2::{DispatchObject, DispatchQueue, DispatchRetained, DispatchSource, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{available, define_class, msg_send, AnyThread, DefinedClass, Message};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterStatus, AVFileTypeQuickTimeMovie,
    AVMediaTypeVideo, AVMetadataItem, AVMetadataKeySpaceQuickTimeMetadata, AVMutableMetadataItem,
    AVVideoAllowFrameReorderingKey, AVVideoAverageBitRateKey, AVVideoCodecKey,
    AVVideoCodecTypeH264, AVVideoCompressionPropertiesKey, AVVideoExpectedSourceFrameRateKey,
    AVVideoHeightKey, AVVideoMaxKeyFrameIntervalKey, AVVideoWidthKey,
};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, kCGDisplayStreamYCbCrMatrix_ITU_R_709_2, CGMainDisplayID,
};
use objc2_core_media::{
    kCMTimeInvalid, kCMVideoCodecType_H264, CMClock, CMSampleBuffer, CMSampleTimingInfo, CMTime,
};
use objc2_core_video::kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
};
use objc2_video_toolbox::{
    kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder, VTCompressionSession,
    VTSessionCopyProperty,
};

/// The metadata key holding the wall-clock time of the first frame, taperec's `recorder::START_TAG`.
const START_TAG: &str = "com.taperec.start";
/// Frames per second, taperec's `recorder::FPS`.
const FPS: i32 = 30;
/// The average bit rate of the movie, in bits per second.
const BIT_RATE: i32 = 12_000_000;
/// How often a still screen is shown again.
const STILL_INTERVAL: Duration = Duration::from_millis(100);
/// How long a screen stays unchanged before it is shown again.
const STILL_AFTER: f64 = 0.25;
/// How long one step of starting or stopping the capture may take.
const STEP_LIMIT: Duration = Duration::from_secs(10);

/// Why recording failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureError(pub String);

/// The writer's state: the movie, the frame held back, and the clock the frames carry.
struct State {
    writer: Retained<AVAssetWriter>,
    input: Retained<AVAssetWriterInput>,
    /// Wall-clock time minus host time, fixed at the first frame.
    offset: Option<CMTime>,
    last: Option<CFRetained<CMSampleBuffer>>,
    pending: Option<CFRetained<CMSampleBuffer>>,
    /// When a frame last went into the movie.
    appended: CMTime,
    /// The first failure, which ends the recording.
    failure: Option<String>,
    /// Told once the first frame is in the movie.
    started: Option<Sender<()>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class implements no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "TaperecScreenWriter"]
    #[ivars = Mutex<State>]
    struct ScreenWriter;

    unsafe impl NSObjectProtocol for ScreenWriter {}

    unsafe impl SCStreamOutput for ScreenWriter {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn stream_did_output(&self, _stream: &SCStream, buffer: &CMSampleBuffer, kind: SCStreamOutputType) {
            self.frame(buffer, kind);
        }
    }

    unsafe impl SCStreamDelegate for ScreenWriter {
        #[unsafe(method(stream:didStopWithError:))]
        fn stream_did_stop(&self, _stream: &SCStream, error: &NSError) {
            self.fail(format!("screen capture stopped: {}", error.localizedDescription()));
        }
    }
);

impl ScreenWriter {
    fn new(state: State) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Mutex::new(state));
        // SAFETY: NSObject's plain initializer suits a subclass that adds only Rust state.
        unsafe { msg_send![super(this), init] }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.ivars()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn fail(&self, reason: String) {
        let mut state = self.state();
        state.failure.get_or_insert(reason);
    }

    /// Takes a complete frame, which carries a changed screen, and passes over idle callbacks.
    fn frame(&self, buffer: &CMSampleBuffer, kind: SCStreamOutputType) {
        // SAFETY: the buffer comes from the stream for the length of the callback.
        let valid = unsafe { buffer.is_valid() };
        // Handle valid screen buffers
        if kind != SCStreamOutputType::Screen || !valid {
            return;
        }
        let mut state = self.state();
        flush(&mut state);
        // Take complete frames only
        if !complete(buffer) {
            return;
        }
        let Some(frame) = retimed_to_wall(&mut state, buffer) else {
            return;
        };
        state.last = Some(frame.clone());
        // SAFETY: the input belongs to the writer the state holds.
        let ready = unsafe { state.input.isReadyForMoreMediaData() };
        // Append right away when the writer is ready, or hold the frame for the next callback
        if ready {
            append(&mut state, &frame);
        } else {
            state.pending = Some(frame);
        }
    }

    /// Shows a still screen again, so frames keep reaching the disk. Intel's software encoder holds back nine
    /// frames, a second at this rate. Each copy trails the clock by a quarter second, so frames captured
    /// meanwhile still come later.
    fn heartbeat(&self) {
        let mut state = self.state();
        flush(&mut state);
        // SAFETY: the input belongs to the writer the state holds.
        let ready = unsafe { state.input.isReadyForMoreMediaData() };
        let (Some(last), Some(now)) = (state.last.clone(), now(&state)) else {
            return;
        };
        let still = seconds(subtract(now, state.appended)) >= STILL_AFTER;
        // Repeat the last frame once the screen has been still long enough
        if state.pending.is_none() && ready && still {
            let at = add(state.appended, time(STILL_INTERVAL.as_secs_f64()));
            // Append the copy the writer can take
            if let Some(again) = retimed(&last, at) {
                append(&mut state, &again);
            }
        }
    }
}

/// Whether the frame carries a changed screen, by the status `ScreenCaptureKit` attaches to it.
fn complete(buffer: &CMSampleBuffer) -> bool {
    // SAFETY: the buffer is valid for the call, and reading its attachments creates nothing.
    let Some(attachments) = (unsafe { buffer.sample_attachments_array(false) }) else {
        return false;
    };
    // SAFETY: a sample attachments array holds one dictionary per sample.
    let attachments = unsafe { attachments.cast_unchecked::<CFDictionary>() };
    let Some(first) = attachments.get(0) else {
        return false;
    };
    // SAFETY: the status key is a constant `ScreenCaptureKit` defines, an `NSString` bridged to `CFString`.
    let key: &CFString =
        unsafe { &*std::ptr::from_ref(SCStreamFrameInfoStatus).cast::<CFString>() };
    // SAFETY: frame info dictionaries map string keys to Core Foundation values, each checked below.
    let info = unsafe { first.cast_unchecked::<CFString, CFType>() };
    info.get(key)
        .and_then(|value| value.downcast::<CFNumber>().ok())
        .and_then(|number| number.as_i64())
        .is_some_and(|status| status == i64::try_from(SCFrameStatus::Complete.0).unwrap_or(-1))
}

/// Appends the frame the writer was too busy for, once it is ready.
fn flush(state: &mut State) {
    // SAFETY: the input belongs to the writer the state holds.
    let ready = unsafe { state.input.isReadyForMoreMediaData() };
    // Wait for a held frame and a ready writer
    if let (true, Some(waiting)) = (ready, state.pending.take()) {
        append(state, &waiting);
    }
}

/// Appends `frame` if it comes after the last one, as the writer fails for good on a time going backwards.
fn append(state: &mut State, frame: &CMSampleBuffer) {
    // SAFETY: the frame is valid for the call.
    let at = unsafe { frame.presentation_time_stamp() };
    // Keep frame times strictly increasing
    if compare(at, state.appended) <= 0 {
        return;
    }
    state.appended = at;
    // SAFETY: the frame matches the input's media type, and appends run one at a time under the lock.
    let taken = unsafe { state.input.appendSampleBuffer(frame) };
    // Record the writer's refusal as the recording's failure
    if !taken && state.failure.is_none() {
        // SAFETY: the writer reports its own error.
        let error = unsafe { state.writer.error() };
        state.failure = Some(format!(
            "writing a frame failed: {}",
            error.map_or_else(
                || "no detail".to_owned(),
                |e| e.localizedDescription().to_string()
            )
        ));
    }
}

/// `buffer` moved from host time to wall-clock time. The first frame starts the movie, stamped with its
/// wall-clock start.
fn retimed_to_wall(
    state: &mut State,
    buffer: &CMSampleBuffer,
) -> Option<CFRetained<CMSampleBuffer>> {
    // Fix the wall-clock offset at the first frame
    let offset = *state.offset.get_or_insert_with(|| {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        subtract(time(wall.as_secs_f64()), host_time())
    });
    // SAFETY: the buffer is valid for the call.
    let frame = retimed(
        buffer,
        add(unsafe { buffer.presentation_time_stamp() }, offset),
    )?;
    // SAFETY: the writer is only read here, under the lock.
    let unknown = unsafe { state.writer.status() } == AVAssetWriterStatus::Unknown;
    // Start the movie at the first frame
    if unknown {
        // SAFETY: the frame is valid for the call.
        let start = unsafe { frame.presentation_time_stamp() };
        start_movie(state, start);
    }
    Some(frame)
}

/// Stamps the movie with its wall-clock start and starts writing at `start`.
fn start_movie(state: &mut State, start: CMTime) {
    // SAFETY: a fresh metadata item starts empty.
    let tag = unsafe { AVMutableMetadataItem::new() };
    let key = NSString::from_str(START_TAG);
    let value = NSString::from_str(&format!("{:.6}", seconds(start)));
    // SAFETY: the key space is a constant AVFoundation defines, and key and value are strings.
    unsafe {
        tag.setKeySpace(AVMetadataKeySpaceQuickTimeMetadata);
    }
    // SAFETY: a string is a valid metadata key.
    unsafe {
        tag.setKey(Some(&key));
    }
    // SAFETY: a string is a valid metadata value.
    unsafe {
        tag.setValue(Some(&value));
    }
    let item: Retained<AVMetadataItem> = Retained::into_super(tag);
    // SAFETY: the writer has not started, so it takes its metadata now.
    unsafe {
        state
            .writer
            .setMetadata(&NSArray::from_retained_slice(&[item]));
    }
    // SAFETY: the writer has its input and starts once.
    let started = unsafe { state.writer.startWriting() };
    // Start the session at the first frame, or record why the writer refused
    if started {
        // SAFETY: the writer is writing, and its session starts once.
        unsafe { state.writer.startSessionAtSourceTime(start) };
        // Tell the waiting caller that recording runs
        if let Some(started) = state.started.take() {
            let _ = started.send(());
        }
    } else {
        // SAFETY: the writer reports its own error.
        let error = unsafe { state.writer.error() };
        state.failure.get_or_insert(format!(
            "starting the movie failed: {}",
            error.map_or_else(
                || "no detail".to_owned(),
                |e| e.localizedDescription().to_string()
            )
        ));
    }
}

/// Now on the frames' clock, once the first frame has fixed it.
fn now(state: &State) -> Option<CMTime> {
    state.offset.map(|offset| add(host_time(), offset))
}

/// A copy of `buffer` presented at `at`.
fn retimed(buffer: &CMSampleBuffer, at: CMTime) -> Option<CFRetained<CMSampleBuffer>> {
    // SAFETY: the invalid time is a constant CoreMedia defines.
    let invalid = unsafe { kCMTimeInvalid };
    let timing = CMSampleTimingInfo {
        duration: invalid,
        presentationTimeStamp: at,
        decodeTimeStamp: invalid,
    };
    let mut copy: *mut CMSampleBuffer = std::ptr::null_mut();
    // SAFETY: one timing entry is passed, and `copy` is a valid place for the retained copy.
    let status = unsafe {
        CMSampleBuffer::create_copy_with_new_timing(
            None,
            buffer,
            1,
            &raw const timing,
            NonNull::from(&mut copy),
        )
    };
    let copy = NonNull::new(copy).filter(|_| status == 0)?;
    // SAFETY: a successful copy hands over a retained, non-null sample buffer.
    Some(unsafe { CFRetained::from_raw(copy) })
}

fn host_time() -> CMTime {
    // SAFETY: the host time clock is a singleton CoreMedia always provides.
    let clock = unsafe { CMClock::host_time_clock() };
    // SAFETY: reading a clock's time has no preconditions.
    unsafe { clock.time() }
}

fn time(seconds: f64) -> CMTime {
    // SAFETY: making a time from seconds has no preconditions.
    unsafe { CMTime::with_seconds(seconds, 1_000_000) }
}

fn seconds(time: CMTime) -> f64 {
    // SAFETY: reading a time's seconds has no preconditions.
    unsafe { time.seconds() }
}

fn add(a: CMTime, b: CMTime) -> CMTime {
    // SAFETY: adding times has no preconditions.
    unsafe { a.add(b) }
}

fn subtract(a: CMTime, b: CMTime) -> CMTime {
    // SAFETY: subtracting times has no preconditions.
    unsafe { a.subtract(b) }
}

fn compare(a: CMTime, b: CMTime) -> i32 {
    // SAFETY: comparing times has no preconditions.
    unsafe { a.compare(b) }
}

/// A recording of the main display into a movie, running until it is finished or aborted.
pub struct Session {
    stream: Retained<SCStream>,
    writer: Retained<ScreenWriter>,
    heartbeat: DispatchRetained<DispatchSource>,
    _queue: DispatchRetained<DispatchQueue>,
}

/// Starts recording the main display into the `QuickTime` movie at `path`, returning once the first frame is in
/// it or `limit` has passed.
///
/// # Errors
///
/// [`CaptureError`] when the display, the writer or the capture fails to start, or no frame arrives in time.
pub fn start(path: &Path, limit: Duration) -> Result<Session, CaptureError> {
    let display = main_display()?;
    // SAFETY: a shareable display reports its width in points.
    let width = unsafe { display.width() };
    // SAFETY: a shareable display reports its height in points.
    let height = unsafe { display.height() };
    let (started, first) = mpsc::channel();
    let writer = ScreenWriter::new(movie(path, width, height, started)?);
    let queue = DispatchQueue::new("taperec.capture", None);
    let stream = stream(&display, width, height, &writer, &queue)?;
    wait_for(
        |done| {
            let block = RcBlock::new(move |error: *mut NSError| {
                let _ = done.send(described(error));
            });
            // SAFETY: the stream has its output, and the block reports how starting went.
            unsafe { stream.startCaptureWithCompletionHandler(Some(&block)) };
        },
        "starting the capture",
    )??;
    let heartbeat = heartbeat(&writer, &queue);
    let session = Session {
        stream,
        writer,
        heartbeat,
        _queue: queue,
    };
    // Wait for the first frame in the movie, or the failure that kept it out
    if first.recv_timeout(limit).is_ok() {
        Ok(session)
    } else {
        let failure = session.writer.state().failure.clone();
        session.abort();
        Err(CaptureError(
            failure.unwrap_or_else(|| "no frame arrived to record".to_owned()),
        ))
    }
}

impl Session {
    /// Fails once capture or writing has failed on its own.
    ///
    /// # Errors
    ///
    /// [`CaptureError`] with the first failure.
    pub fn check(&self) -> Result<(), CaptureError> {
        self.writer
            .state()
            .failure
            .clone()
            .map_or(Ok(()), |reason| Err(CaptureError(reason)))
    }

    /// Stops capture, shows the last frame again at the stop so a still screen lasts to the end, and closes the
    /// movie.
    ///
    /// # Errors
    ///
    /// [`CaptureError`] when capture had failed, no frame was captured, or the movie fails to close.
    pub fn finish(self) -> Result<(), CaptureError> {
        self.heartbeat.cancel();
        self.stop_stream()?;
        self.check()?;
        let writer = {
            let mut state = self.writer.state();
            let (Some(last), Some(end)) = (state.last.clone(), now(&state)) else {
                return Err(CaptureError("no frame was captured".into()));
            };
            flush(&mut state);
            // Show the last frame again at the stop
            if let Some(again) = retimed(&last, end) {
                append(&mut state, &again);
            }
            // SAFETY: the input takes no more frames after this.
            unsafe { state.input.markAsFinished() };
            // SAFETY: the session started at the first frame and ends after the last one.
            unsafe { state.writer.endSessionAtSourceTime(end) };
            state.writer.clone()
        };
        let closing = writer.clone();
        wait_for(
            move |done| {
                let block = RcBlock::new(move || {
                    let _ = done.send(());
                });
                // SAFETY: the writer has ended its session, and the block reports the close.
                unsafe { closing.finishWritingWithCompletionHandler(&block) };
            },
            "closing the movie",
        )?;
        // SAFETY: the writer has finished, so its status is final.
        let completed = unsafe { writer.status() } == AVAssetWriterStatus::Completed;
        // Report a movie that failed to close
        if completed {
            Ok(())
        } else {
            // SAFETY: the writer reports its own error.
            let error = unsafe { writer.error() };
            Err(CaptureError(format!(
                "closing the movie failed: {}",
                error.map_or_else(
                    || "no detail".to_owned(),
                    |e| e.localizedDescription().to_string()
                )
            )))
        }
    }

    /// Stops capture at once, leaving the movie as far as its last flushed fragment.
    pub fn abort(self) {
        self.heartbeat.cancel();
        let _ = self.stop_stream();
    }

    fn stop_stream(&self) -> Result<(), CaptureError> {
        let stream = self.stream.clone();
        wait_for(
            move |done| {
                let block = RcBlock::new(move |error: *mut NSError| {
                    let _ = done.send(described(error));
                });
                // SAFETY: the stream is capturing, and the block reports how stopping went.
                unsafe { stream.stopCaptureWithCompletionHandler(Some(&block)) };
            },
            "stopping the capture",
        )?
    }
}

/// Runs `call`, handing it a sender for its completion, and waits up to [`STEP_LIMIT`] for the answer.
fn wait_for<T: Send + 'static>(
    call: impl FnOnce(Sender<T>),
    what: &str,
) -> Result<T, CaptureError> {
    let (done, answer): (Sender<T>, Receiver<T>) = mpsc::channel();
    call(done);
    answer.recv_timeout(STEP_LIMIT).map_err(|_| {
        CaptureError(format!(
            "{what} took longer than {} s",
            STEP_LIMIT.as_secs()
        ))
    })
}

/// An optional error from a completion handler, as a result.
fn described(error: *mut NSError) -> Result<(), CaptureError> {
    // SAFETY: a completion handler's error is either null or a valid error for the call.
    match unsafe { error.as_ref() } {
        None => Ok(()),
        Some(error) => Err(CaptureError(error.localizedDescription().to_string())),
    }
}

/// A value handed from a completion handler's thread to the caller waiting for it, once.
struct Handover<T>(T);

// SAFETY: shareable content is an immutable snapshot, handed over exactly once to the waiting caller, which
// alone uses it afterwards.
unsafe impl Send for Handover<Retained<SCShareableContent>> {}

/// The main display, or the first display when the main one is missing from the shareable content.
fn main_display() -> Result<Retained<SCDisplay>, CaptureError> {
    let content = wait_for(
        |done| {
            let block = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
                // SAFETY: the content is either null or valid for the call, and is retained for the caller.
                let content = unsafe { Retained::retain(content) };
                let _ = done.send(content.map(Handover).ok_or_else(|| {
                    described(error)
                        .err()
                        .unwrap_or_else(|| CaptureError("no shareable content".into()))
                }));
            });
            // SAFETY: the block reports the shareable content or why it is missing.
            unsafe {
                SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
                    false, true, &block,
                );
            }
        },
        "listing the displays",
    )??
    .0;
    // SAFETY: the shareable content lists its displays.
    let displays = unsafe { content.displays() };
    let main = CGMainDisplayID();
    displays
        .iter()
        // SAFETY: a shareable display reports its identifier.
        .find(|display| unsafe { display.displayID() } == main)
        .or_else(|| displays.firstObject())
        .ok_or_else(|| CaptureError("no display to record".into()))
}

/// The writer of an H.264 `QuickTime` movie at `path`, flushing a fragment each second so an abort leaves a
/// readable file.
fn movie(
    path: &Path,
    width: isize,
    height: isize,
    started: Sender<()>,
) -> Result<State, CaptureError> {
    let _ = std::fs::remove_file(path);
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let failed = |e: Retained<NSError>| {
        CaptureError(format!(
            "creating the movie failed: {}",
            e.localizedDescription()
        ))
    };
    let file_type = constant(
        // SAFETY: the file type is a constant AVFoundation defines.
        unsafe { AVFileTypeQuickTimeMovie },
        "the QuickTime file type",
    )?;
    // SAFETY: the URL is a file URL and the file type one AVFoundation writes.
    let writer = unsafe { AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type) }
        .map_err(failed)?;
    // SAFETY: the writer has not started, so it takes its fragment interval now.
    unsafe { writer.setMovieFragmentInterval(time(1.0)) };
    let settings = settings(width, height)?;
    let media = constant(
        // SAFETY: the media type is a constant AVFoundation defines.
        unsafe { AVMediaTypeVideo },
        "the video media type",
    )?;
    // SAFETY: the settings hold the keys and value types AVFoundation documents for video.
    let input = unsafe {
        AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(media, Some(&settings))
    };
    // SAFETY: the input takes its real-time setting before the writer adds it.
    unsafe { input.setExpectsMediaDataInRealTime(true) };
    // SAFETY: the writer has not started, so it takes its input now.
    unsafe { writer.addInput(&input) };
    Ok(State {
        writer,
        input,
        offset: None,
        last: None,
        pending: None,
        // SAFETY: the zero time is a constant CoreMedia defines.
        appended: time(0.0),
        failure: None,
        started: Some(started),
    })
}

/// The video settings: H.264 at the display's size, a frame rate and keyframe each second, no reordering.
fn settings(
    width: isize,
    height: isize,
) -> Result<Retained<NSDictionary<NSString, AnyObject>>, CaptureError> {
    // SAFETY: each key is a constant AVFoundation defines.
    let (codec, wide, high, compression, bit_rate, rate, keyframes, reorder) = unsafe {
        (
            AVVideoCodecKey,
            AVVideoWidthKey,
            AVVideoHeightKey,
            AVVideoCompressionPropertiesKey,
            AVVideoAverageBitRateKey,
            AVVideoExpectedSourceFrameRateKey,
            AVVideoMaxKeyFrameIntervalKey,
            AVVideoAllowFrameReorderingKey,
        )
    };
    let key = |k: Option<&'static NSString>| constant(k, "a video setting");
    let compression_properties = NSDictionary::<NSString, AnyObject>::from_retained_objects(
        &[key(bit_rate)?, key(rate)?, key(keyframes)?, key(reorder)?],
        &[
            object(NSNumber::new_i32(BIT_RATE)),
            object(NSNumber::new_i32(FPS)),
            object(NSNumber::new_i32(FPS)),
            object(NSNumber::new_bool(false)),
        ],
    );
    let h264 = constant(
        // SAFETY: the codec type is a constant AVFoundation defines.
        unsafe { AVVideoCodecTypeH264 },
        "the H.264 codec",
    )?;
    Ok(NSDictionary::from_retained_objects(
        &[key(codec)?, key(wide)?, key(high)?, key(compression)?],
        &[
            object(h264.retain()),
            object(NSNumber::new_isize(width)),
            object(NSNumber::new_isize(height)),
            object(compression_properties),
        ],
    ))
}

/// A constant a framework may leave undefined, or the error naming it.
fn constant<T: ?Sized>(value: Option<&'static T>, what: &str) -> Result<&'static T, CaptureError> {
    value.ok_or_else(|| CaptureError(format!("this macOS lacks {what}")))
}

/// Any Objective-C object as a plain object, for a dictionary's values.
fn object<T: Message>(value: Retained<T>) -> Retained<AnyObject> {
    // SAFETY: every Objective-C object is an object.
    unsafe { Retained::cast_unchecked(value) }
}

/// The stream of the whole display at its own size and the video's frame rate, in the encoder's own 4:2:0 input
/// with the pointer and its clicks shown, delivering frames to `writer` on `queue`.
fn stream(
    display: &SCDisplay,
    width: isize,
    height: isize,
    writer: &Retained<ScreenWriter>,
    queue: &DispatchQueue,
) -> Result<Retained<SCStream>, CaptureError> {
    // SAFETY: a fresh configuration starts from ScreenCaptureKit's defaults.
    let config = unsafe { SCStreamConfiguration::new() };
    let size = |v: isize| usize::try_from(v).unwrap_or_default();
    // SAFETY: one frame per thirtieth of a second is a valid time.
    let interval = unsafe { CMTime::new(1, FPS) };
    // SAFETY: the width is the display's own, set before the stream starts.
    unsafe { config.setWidth(size(width)) };
    // SAFETY: the height is the display's own, set before the stream starts.
    unsafe { config.setHeight(size(height)) };
    // SAFETY: the interval is a valid time, set before the stream starts.
    unsafe { config.setMinimumFrameInterval(interval) };
    // SAFETY: 4:2:0 video range is a pixel format the stream delivers, the encoder's own input.
    unsafe { config.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange) };
    // SAFETY: the color matrix is a constant Core Graphics defines.
    unsafe { config.setColorMatrix(kCGDisplayStreamYCbCrMatrix_ITU_R_709_2) };
    // SAFETY: the color space name is a constant Core Graphics defines.
    unsafe { config.setColorSpaceName(kCGColorSpaceSRGB) };
    // SAFETY: eight frames is within the queue depth the stream allows.
    unsafe { config.setQueueDepth(8) };
    // SAFETY: showing the pointer takes a plain boolean.
    unsafe { config.setShowsCursor(true) };
    // Show clicks where the system offers it
    if available!(macos = 15.0) {
        // SAFETY: showing clicks takes a plain boolean, on a macOS that has the setting.
        unsafe { config.setShowMouseClicks(true) };
    }
    let windows = NSArray::new();
    // SAFETY: the filter captures the whole display with no window left out.
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            display,
            &windows,
        )
    };
    let delegate: &ProtocolObject<dyn SCStreamDelegate> = ProtocolObject::from_ref(&**writer);
    // SAFETY: the filter and configuration are complete, and the writer outlives the stream it observes.
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &config,
            Some(delegate),
        )
    };
    let output: &ProtocolObject<dyn SCStreamOutput> = ProtocolObject::from_ref(&**writer);
    // SAFETY: the writer handles frames on the serial capture queue, which outlives the stream.
    unsafe {
        stream.addStreamOutput_type_sampleHandlerQueue_error(
            output,
            SCStreamOutputType::Screen,
            Some(queue),
        )
    }
    .map_err(|e| {
        CaptureError(format!(
            "adding the screen output failed: {}",
            e.localizedDescription()
        ))
    })?;
    Ok(stream)
}

/// A timer on the capture queue that shows a still screen again every [`STILL_INTERVAL`].
fn heartbeat(
    writer: &Retained<ScreenWriter>,
    queue: &DispatchQueue,
) -> DispatchRetained<DispatchSource> {
    let kind = (&raw const dispatch2::_dispatch_source_type_timer).cast_mut();
    // SAFETY: a timer source takes no handle or mask, and fires on the capture queue.
    let timer = unsafe { DispatchSource::new(kind, 0, 0, Some(queue)) };
    let interval = u64::try_from(STILL_INTERVAL.as_nanos()).unwrap_or(u64::MAX);
    let first = i64::try_from(interval).unwrap_or(i64::MAX);
    timer.set_timer(DispatchTime::NOW.time(first), interval, interval / 10);
    let beating = writer.clone();
    let handler = RcBlock::new(move || beating.heartbeat());
    // SAFETY: the block lives as long as the source, which copies it.
    unsafe { timer.set_event_handler_with_block(RcBlock::as_ptr(&handler).cast()) };
    timer.resume();
    timer
}

/// Whether `VideoToolbox` encodes 1080p H.264 in hardware on this Mac.
#[must_use]
pub fn hardware_encoder() -> bool {
    let mut session: *mut VTCompressionSession = std::ptr::null_mut();
    // SAFETY: the session out-pointer is valid, and the callback is unset as no frame is encoded.
    let status = unsafe {
        VTCompressionSession::create(
            None,
            1920,
            1080,
            kCMVideoCodecType_H264,
            None,
            None,
            None,
            None,
            std::ptr::null_mut(),
            NonNull::from(&mut session),
        )
    };
    let Some(session) = NonNull::new(session).filter(|_| status == 0) else {
        return false;
    };
    // SAFETY: a successful create hands over a retained, non-null session.
    let session = unsafe { CFRetained::from_raw(session) };
    let mut used: *const CFBoolean = std::ptr::null();
    // SAFETY: the key is a constant VideoToolbox defines, and `used` takes the copied boolean.
    let found = unsafe {
        VTSessionCopyProperty(
            &session,
            kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
            None,
            (&raw mut used).cast(),
        )
    };
    // SAFETY: the session is valid and ends here.
    unsafe { session.invalidate() };
    let used = NonNull::new(used.cast_mut()).filter(|_| found == 0);
    // SAFETY: a successful copy hands over a retained boolean.
    used.is_some_and(|value| unsafe { CFRetained::from_raw(value) }.as_bool())
}
