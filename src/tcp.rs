//! TCP connections (RFC 9293).
//!
//! It does not send or receive anything: the caller provides the time and the segments,
//! and sends the ones it returns.

use alloc::{collections::VecDeque, vec::Vec};
use core::{net::Ipv4Addr, ops::Range};

/// Place of the checksum in a segment. The segments returned here have it empty, because
/// it also covers the IP addresses.
pub const CHECKSUM: Range<usize> = 16..18;

const HEADER: usize = 20;
const FINISH: u8 = 1 << 0;
const SYNCHRONIZE: u8 = 1 << 1;
const RESET: u8 = 1 << 2;
const PUSH: u8 = 1 << 3;
const ACKNOWLEDGE: u8 = 1 << 4;

/// Content that fits in an Ethernet frame, and what is assumed if the other end does not
/// tell its limit.
const MAX_CONTENT: usize = 1460;
const DEFAULT_CONTENT: usize = 536;
const MIN_CONTENT: usize = 64;

/// Received data that can be waiting to be read, to begin with: the most that fits in a segment
/// without extensions.
const WINDOW: usize = u16::MAX as usize;
/// The same, for a connection whose data is being read fast: whoever sends it can go on while what
/// has arrived is written on the card, for example.
const MAX_WINDOW: usize = 1 << 20;
/// For all the connections that have more than `WINDOW` together.
const MAX_WINDOWS: usize = 16 << 20;
/// It is fast if it reads everything that can be waiting in this time.
const FAST_MS: u64 = 1_000;
/// The windows are told divided by 2 to the power of this (RFC 7323).
const SCALE: u8 = 5;
const MAX_SCALE: u8 = 14;
/// Segments kept while one before them is missing. They are those of a whole window, unless
/// they are small on purpose.
const MAX_EARLY: usize = MAX_WINDOW / MAX_CONTENT + 1;
/// What has been received is kept in pieces of this size, so that it does not have to be moved.
const CHUNK: usize = 16 << 10;
/// Data that a program can leave waiting to be sent. Programs add more once per tick, every 10 ms: with
/// less than this, the Wi-Fi network would have to wait for them. With a lot more, a router with
/// little memory would lose a lot at once.
const MAX_WAITING: usize = 128 << 10;
/// Segments sent at first without knowing what the network stands (RFC 6928).
const FIRST_SEGMENTS: usize = 10;
/// Those of the programs, whoever opened them.
const MAX_OWNED: usize = 128;
/// Those waiting for a program to take them, for each port.
const MAX_PENDING: usize = 32;
/// From here on, ports are for the connections opened from here.
pub const FIRST_FREE_PORT: u16 = 0xC000;

/// Wait before repeating what has not been acknowledged (RFC 6298), until it is known how long the
/// acknowledgments take. Then it can be shorter, but not than what others wait to send them.
const FIRST_WAIT_MS: u64 = 1_000;
const MIN_WAIT_MS: u64 = 300;
const MAX_WAIT_MS: u64 = 60_000;
/// Repetitions without any progress before giving up, and how long the last wait has to be: about one
/// minute in all, however short the first one was.
const MAX_REPEATS: u32 = 5;
const LAST_WAIT_MS: u64 = 30_000;
/// Acknowledgments of the same data which mean that the next segment was lost.
const DUPLICATES: u32 = 3;
/// How long a closed connection is kept, to handle the segments that arrive late.
const LINGER_MS: u64 = 60_000;
/// Minimum time between answers to segments that are out of place, so that two ends that
/// disagree do not answer each other forever.
const ANSWER_WAIT_MS: u64 = 100;

/// Tells whether sequence number `a` comes before `b`. They wrap around.
fn is_before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

struct Segment<'a> {
    source: u16,
    destination: u16,
    sequence: u32,
    acknowledged: u32,
    flags: u8,
    window: u16,
    options: Options,
    content: &'a [u8],
}

/// Only in the first segment of each end.
#[derive(Clone, Copy, Default)]
struct Options {
    /// Largest content that it accepts.
    max_content: Option<u16>,
    /// Its windows are divided by 2 to the power of this, if the other end tells it too.
    scale: Option<u8>,
}

impl<'a> Segment<'a> {
    fn parse(segment: &'a [u8]) -> Option<Self> {
        let header = segment.first_chunk::<HEADER>()?;
        let pair = |i: usize| u16::from_be_bytes([header[i], header[i + 1]]);
        let number = |i: usize| u32::from(pair(i)) << 16 | u32::from(pair(i + 2));
        let content = usize::from(header[12] >> 4) * 4;
        Some(Self {
            source: pair(0),
            destination: pair(2),
            sequence: number(4),
            acknowledged: number(8),
            flags: header[13],
            window: pair(14),
            options: Options::parse(segment.get(HEADER..content)?),
            content: &segment[content..],
        })
    }

    fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    /// Sequence numbers it takes up: the start and the end of the data count as one byte.
    fn size(&self) -> u32 {
        let marks = u32::from(self.has(SYNCHRONIZE)) + u32::from(self.has(FINISH));
        self.content.len() as u32 + marks
    }

    fn build(&self) -> Vec<u8> {
        let options = self.options.build();
        let words = (HEADER + options.len()) / 4;
        let mut segment = Vec::with_capacity(words * 4 + self.content.len());
        segment.extend(self.source.to_be_bytes());
        segment.extend(self.destination.to_be_bytes());
        segment.extend(self.sequence.to_be_bytes());
        segment.extend(self.acknowledged.to_be_bytes());
        segment.extend([(words as u8) << 4, self.flags]);
        segment.extend(self.window.to_be_bytes());
        segment.extend([0; 4]);
        segment.extend(options);
        segment.extend(self.content);
        segment
    }

    /// Answer to a segment that does not belong to any connection.
    fn refuse(&self) -> Option<Vec<u8>> {
        if self.has(RESET) {
            return None;
        }
        let (sequence, acknowledged, flags) = if self.has(ACKNOWLEDGE) {
            (self.acknowledged, 0, RESET)
        } else {
            let end = self.sequence.wrapping_add(self.size());
            (0, end, RESET | ACKNOWLEDGE)
        };
        Some(
            Segment {
                source: self.destination,
                destination: self.source,
                sequence,
                acknowledged,
                flags,
                window: 0,
                options: Options::default(),
                content: &[],
            }
            .build(),
        )
    }
}

impl Options {
    const END: u8 = 0;
    const PADDING: u8 = 1;
    const MAX_CONTENT: u8 = 2;
    const SCALE: u8 = 3;

    fn parse(mut options: &[u8]) -> Self {
        let mut found = Self::default();
        loop {
            match *options {
                [] | [Self::END, ..] => return found,
                [Self::PADDING, ..] => {
                    options = &options[1..];
                    continue;
                }
                [Self::MAX_CONTENT, 4, high, low, ..] => {
                    found.max_content = Some(u16::from_be_bytes([high, low]));
                }
                [Self::SCALE, 3, scale, ..] => found.scale = Some(scale.min(MAX_SCALE)),
                _ => {}
            }
            let size = options.get(1).copied().unwrap_or_default().into();
            match options.get(size..) {
                Some(rest) if size >= 2 => options = rest,
                _ => return found,
            }
        }
    }

    /// The size is a multiple of 4.
    fn build(&self) -> Vec<u8> {
        let mut options = Vec::new();
        if let Some(size) = self.max_content {
            options.extend([Self::MAX_CONTENT, 4]);
            options.extend(size.to_be_bytes());
        }
        if let Some(scale) = self.scale {
            options.extend([Self::PADDING, Self::SCALE, 3, scale]);
        }
        options
    }
}

/// Data received and not read yet.
#[derive(Default)]
struct Incoming {
    /// All of them have something.
    chunks: VecDeque<Vec<u8>>,
    /// What has already been read of the first one.
    start: usize,
    size: usize,
}

impl Incoming {
    fn add(&mut self, mut data: &[u8]) {
        self.size += data.len();
        while !data.is_empty() {
            let has_room = |chunk: &&mut Vec<u8>| chunk.len() < CHUNK;
            let count = match self.chunks.back_mut().filter(has_room) {
                Some(chunk) => {
                    let count = data.len().min(CHUNK - chunk.len());
                    chunk.extend(&data[..count]);
                    count
                }
                None => {
                    let count = data.len().min(CHUNK);
                    self.chunks.push_back(data[..count].to_vec());
                    count
                }
            };
            data = &data[count..];
        }
    }

    /// Takes the first `size` bytes, or all of them if there are not so many.
    fn take(&mut self, size: usize) -> Vec<u8> {
        let size = size.min(self.size);
        let mut data = Vec::with_capacity(size);
        while data.len() < size
            && let Some(chunk) = self.chunks.front()
        {
            let rest = &chunk[self.start..];
            let count = rest.len().min(size - data.len());
            data.extend(&rest[..count]);
            self.start += count;
            if self.start == chunk.len() {
                self.chunks.pop_front();
                self.start = 0;
            }
        }
        self.size -= size;
        data
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// The other end has not answered yet.
    Requesting,
    /// The other end has not confirmed yet that it wants the connection.
    Opening,
    Open,
    /// Both ends have finished.
    Finished,
    /// It can be forgotten.
    Closed,
}

pub struct Connection {
    remote: (Ipv4Addr, u16),
    port: u16,
    state: State,
    was_refused: bool,
    /// When it must be forgotten, if it is closed.
    ends_at: Option<u64>,

    /// Data that has not been acknowledged yet, whether it has been sent or not.
    outgoing: VecDeque<u8>,
    /// There will be no more data to send.
    is_closing: bool,
    is_close_acknowledged: bool,
    is_aborted: bool,
    /// Sequence numbers: the first one not acknowledged, the next one to send, and the end
    /// of what has ever been sent.
    acknowledged: u32,
    next: u32,
    end: u32,
    /// Data that the other end can receive, and the segment that said so.
    window: usize,
    window_source: (u32, u32),
    /// Those of the windows of each end, if both have told it.
    scales: Option<(u8, u8)>,
    max_content: usize,
    /// Data that the network is thought to stand, and up to where it grows fast (RFC 5681).
    congestion: usize,
    threshold: usize,
    duplicates: u32,
    must_repeat: bool,
    /// After a loss, the end of what had been sent: until it arrives, there may be more losses.
    repairing: Option<u32>,
    must_probe: bool,

    /// When to repeat what has not been acknowledged.
    timer: Option<u64>,
    repeats: u32,
    wait: u64,
    /// Average time that an acknowledgment takes, and how much it varies.
    delay: Option<(u64, u64)>,
    /// Sequence number whose acknowledgment is being timed, and when it was sent.
    timed: Option<(u32, u64)>,

    incoming: Incoming,
    /// What can be there at most. It grows if it is read fast: how much has been read since when.
    limit: usize,
    taken: usize,
    taken_since: u64,
    is_finished: bool,
    /// Sequence number of the next byte to receive, and up to where the other end has been
    /// told that it can send.
    expected: u32,
    promised: u32,
    /// `promised`, in the last segment that was sent.
    told: u32,
    must_answer: bool,
    /// Answers to segments that have arrived when something was still missing. There is one for
    /// each, as the other end counts them to find out that it was lost.
    early_answers: usize,
    next_answer: u64,
    /// Content that has arrived when something was still missing before it, with its sequence
    /// number and in order. Without it, everything after a lost segment would have to be sent
    /// again.
    early: VecDeque<(u32, Vec<u8>)>,
}

impl Connection {
    /// Connection that asks the other end to open it. `first` is its first sequence number.
    fn request(remote: (Ipv4Addr, u16), port: u16, first: u32) -> Self {
        Self {
            remote,
            port,
            state: State::Requesting,
            was_refused: false,
            ends_at: None,
            outgoing: VecDeque::new(),
            is_closing: false,
            is_close_acknowledged: false,
            is_aborted: false,
            acknowledged: first,
            next: first,
            end: first,
            window: 0,
            window_source: (0, first),
            scales: None,
            max_content: DEFAULT_CONTENT,
            congestion: DEFAULT_CONTENT,
            threshold: usize::MAX,
            duplicates: 0,
            must_repeat: false,
            repairing: None,
            must_probe: false,
            timer: None,
            repeats: 0,
            wait: FIRST_WAIT_MS,
            delay: None,
            timed: None,
            incoming: Incoming::default(),
            limit: WINDOW,
            taken: 0,
            taken_since: 0,
            is_finished: false,
            expected: 0,
            promised: WINDOW as u32,
            told: WINDOW as u32,
            must_answer: false,
            early_answers: 0,
            next_answer: 0,
            early: VecDeque::new(),
        }
    }

    /// Connection that the other end asks to open.
    fn accept(source: Ipv4Addr, request: &Segment, first: u32) -> Self {
        let remote = (source, request.source);
        let mut connection = Self::request(remote, request.destination, first);
        connection.meet(request);
        connection.state = State::Opening;
        connection
    }

    /// Notes what the first segment of the other end says.
    fn meet(&mut self, segment: &Segment) {
        let limit = segment.options.max_content;
        let limit = limit.map_or(DEFAULT_CONTENT, usize::from);
        self.max_content = limit.clamp(MIN_CONTENT, MAX_CONTENT);
        self.congestion = FIRST_SEGMENTS * self.max_content;
        // This one is always told as it is.
        self.window = segment.window.into();
        self.window_source = (segment.sequence, self.acknowledged);
        self.scales = segment.options.scale.map(|scale| (SCALE, scale));
        self.must_probe = false;
        self.expected = segment.sequence.wrapping_add(1);
        self.promised = self.expected.wrapping_add(WINDOW as u32);
        self.told = self.promised;
    }

    fn is_for(&self, source: Ipv4Addr, segment: &Segment) -> bool {
        self.remote == (source, segment.source) && self.port == segment.destination
    }

    /// Address and port of the other end. No other active connection has the same ones.
    pub fn remote(&self) -> (Ipv4Addr, u16) {
        self.remote
    }

    /// Whether data can still be sent.
    pub fn is_open(&self) -> bool {
        self.state == State::Open && !self.is_closing
    }

    /// Whether it is still waiting for the first answer.
    pub fn is_requesting(&self) -> bool {
        self.state == State::Requesting
    }

    /// Whether the other end did not want the connection.
    pub fn was_refused(&self) -> bool {
        self.was_refused
    }

    /// Whether everything has been sent and received, or the connection has been lost.
    pub fn is_over(&self) -> bool {
        matches!(self.state, State::Finished | State::Closed)
    }

    /// How much has been received and not read yet.
    pub fn received(&self) -> usize {
        self.incoming.size
    }

    /// Whether there is something to read, or there will not be anything else.
    pub fn can_receive(&self) -> bool {
        self.received() > 0 || self.is_finished || self.is_over()
    }

    /// Whether there is room for something, or there is no point in waiting for it. Not until the other end
    /// has accepted the connection.
    pub fn can_send(&self) -> bool {
        !self.is_requesting() && (self.room() > 0 || !self.is_open())
    }

    /// Takes the first bytes received, up to `size`, and makes room for more.
    pub fn read(&mut self, size: usize) -> Vec<u8> {
        let data = self.incoming.take(size);
        self.taken += data.len();
        data
    }

    /// Whether the other end will not send anything else.
    pub fn is_finished(&self) -> bool {
        self.is_finished
    }

    /// Data that a program can still queue.
    pub fn room(&self) -> usize {
        MAX_WAITING.saturating_sub(self.outgoing.len())
    }

    /// Queues data to be sent.
    pub fn write(&mut self, data: &[u8]) {
        if self.is_open() {
            self.outgoing.extend(data);
        }
    }

    /// Ends the connection once everything has been sent. Whatever arrives from now on is
    /// discarded.
    pub fn close(&mut self) {
        self.is_closing = true;
        self.incoming = Incoming::default();
        // It is for the others now.
        self.limit = WINDOW;
    }

    /// Ends the connection right away, even if there was something left to send.
    pub fn abort(&mut self) {
        self.is_aborted = true;
    }

    /// Forgets the connection. Returns the segment that tells the other end, if it had
    /// answered.
    fn reset(&mut self) -> Option<Vec<u8>> {
        let had_answered = self.state != State::Requesting;
        self.state = State::Closed;
        had_answered.then(|| self.segment(self.last(), RESET | ACKNOWLEDGE, &[]))
    }

    fn deadline(&self) -> u64 {
        if self.state == State::Closed {
            return u64::MAX;
        }
        let timer = self.timer.unwrap_or(u64::MAX);
        timer.min(self.ends_at.unwrap_or(u64::MAX))
    }

    /// Handles the answer to the request to open the connection. If both ends ask for it at
    /// the same time, it is not opened.
    fn receive_answer(&mut self, segment: &Segment, now: u64) -> Option<Vec<u8>> {
        if !segment.has(ACKNOWLEDGE) {
            return None;
        }
        if self.end == self.acknowledged || segment.acknowledged != self.end {
            return segment.refuse();
        }
        if segment.has(RESET) {
            self.state = State::Closed;
            self.was_refused = true;
        } else if segment.has(SYNCHRONIZE) {
            self.meet(segment);
            self.advance(segment.acknowledged, now);
            self.state = State::Open;
            // If it brings anything else, it will be sent again.
            self.must_answer = true;
        }
        None
    }

    fn receive(&mut self, segment: &Segment, now: u64) -> Option<Vec<u8>> {
        if self.state == State::Requesting {
            return self.receive_answer(segment, now);
        }
        let (start, size) = (segment.sequence, segment.size());
        if self.state == State::Opening
            && segment.has(SYNCHRONIZE)
            && start == self.expected.wrapping_sub(1)
        {
            // The answer was lost: send it again.
            (self.next, self.timed) = (self.acknowledged, None);
            return None;
        }
        // At least a part must be inside the window.
        let last = start.wrapping_add(size.saturating_sub(1));
        let is_expected = !is_before(last, self.expected)
            && (is_before(start, self.promised) || size == 0 && start == self.promised);
        if segment.has(RESET) {
            // An exact number is required, to make it harder to forge (RFC 5961).
            if start == self.expected {
                self.state = State::Closed;
            } else if is_expected {
                self.answer_slowly(now);
            }
            return None;
        }
        if !is_expected || segment.has(SYNCHRONIZE) {
            self.answer_slowly(now);
            return None;
        }
        if !segment.has(ACKNOWLEDGE) {
            return None;
        }
        if self.state == State::Opening {
            if self.end == self.acknowledged || segment.acknowledged != self.end {
                return segment.refuse();
            }
            self.advance(segment.acknowledged, now);
            self.state = State::Open;
        }
        if !self.receive_acknowledgment(segment, now) {
            return None;
        }
        self.receive_content(segment);

        if self.is_close_acknowledged && self.ends_at.is_none() {
            self.ends_at = Some(now + LINGER_MS);
        }
        if self.is_close_acknowledged && self.is_finished && self.state == State::Open {
            self.state = State::Finished;
            self.ends_at = Some(now + LINGER_MS);
        }
        None
    }

    /// Returns `false` if the segment must be discarded.
    fn receive_acknowledgment(&mut self, segment: &Segment, now: u64) -> bool {
        const MAX_WINDOW: u32 = u16::MAX as u32;
        let number = segment.acknowledged;
        let window = usize::from(segment.window) << self.scales.map_or(0, |(_, scale)| scale);
        let oldest = self.acknowledged.wrapping_sub(MAX_WINDOW);
        if is_before(self.end, number) || is_before(number, oldest) {
            self.answer_slowly(now);
            return false;
        }
        if is_before(self.acknowledged, number) {
            self.advance(number, now);
        } else if number == self.acknowledged
            && segment.size() == 0
            && window == self.window
            && self.window > 0
            && self.next != self.acknowledged
        {
            self.duplicates += 1;
            if self.duplicates == DUPLICATES && self.repairing.is_none() {
                self.must_repeat = true;
                self.repairing = Some(self.next);
                self.timed = None;
                self.threshold = self.reduced();
                self.congestion = self.threshold;
            }
        }

        let (sequence, before) = self.window_source;
        let is_newer = is_before(sequence, segment.sequence)
            || sequence == segment.sequence && !is_before(number, before);
        if is_newer {
            let was_full = self.window == 0;
            self.window = window;
            self.window_source = (segment.sequence, number);
            if was_full && self.window > 0 {
                // What was sent to find out whether there was room was not accepted.
                self.next = self.acknowledged;
                (self.timer, self.timed, self.repeats) = (None, None, 0);
            }
        }
        true
    }

    /// Everything up to `number` has arrived.
    fn advance(&mut self, number: u32, now: u64) {
        let count = number.wrapping_sub(self.acknowledged) as usize;
        let bytes = count.min(self.outgoing.len());
        self.outgoing.drain(..bytes);
        // In a connection that is opening, it is the start that has arrived.
        self.is_close_acknowledged |= self.state == State::Open && count > bytes;
        self.acknowledged = number;
        if is_before(self.next, number) {
            self.next = number;
        }
        if let Some((end, sent_at)) = self.timed
            && !is_before(number, end)
        {
            self.timed = None;
            self.measure(now - sent_at);
        }
        self.repairing = self.repairing.filter(|&end| is_before(number, end));
        if self.repairing.is_some() {
            // Something else was lost. Sending all the rest again is faster than finding out what.
            self.next = number;
        } else if self.congestion < self.threshold {
            // By what has arrived, and not by acknowledgments: computers send one for many segments.
            self.congestion += count;
        } else {
            self.congestion += (self.max_content * count / self.congestion).max(1);
        }
        (self.repeats, self.duplicates, self.must_repeat) = (0, 0, false);
        self.timer = (self.next != number).then_some(now + self.wait);
    }

    fn measure(&mut self, delay: u64) {
        let (average, variation) = match self.delay {
            None => (delay, delay / 2),
            Some((average, variation)) => (
                (7 * average + delay) / 8,
                (3 * variation + average.abs_diff(delay)) / 4,
            ),
        };
        self.delay = Some((average, variation));
        self.wait = (average + 4 * variation).clamp(MIN_WAIT_MS, MAX_WAIT_MS);
    }

    /// Congestion limit after losing a segment.
    fn reduced(&self) -> usize {
        let pending = self.next.wrapping_sub(self.acknowledged) as usize;
        (pending / 2).max(2 * self.max_content)
    }

    fn receive_content(&mut self, segment: &Segment) {
        if segment.size() == 0 {
            return;
        }
        self.must_answer = true;
        if self.is_finished {
            return;
        }
        if is_before(self.expected, segment.sequence) {
            self.early_answers += 1;
            return self.keep_early(segment);
        }
        self.early_answers = 0;
        let is_whole = self.accept_content(segment.sequence, segment.content);
        if segment.has(FINISH) && is_whole {
            self.expected = self.expected.wrapping_add(1);
            self.is_finished = true;
            self.early = VecDeque::new();
        }
        // It may have been what was missing.
        while let Some((start, content)) = self
            .early
            .pop_front_if(|(start, _)| !is_before(self.expected, *start))
        {
            self.accept_content(start, &content);
        }
    }

    /// Takes what is new of some content, which starts at `expected` or before. Returns `false`
    /// if there is no room for all of it.
    fn accept_content(&mut self, start: u32, content: &[u8]) -> bool {
        let repeated = self.expected.wrapping_sub(start) as usize;
        let content = content.get(repeated..).unwrap_or_default();
        let room = self.promised.wrapping_sub(self.expected) as usize;
        let accepted = &content[..content.len().min(room)];
        if !self.is_closing {
            self.incoming.add(accepted);
        }
        self.expected = self.expected.wrapping_add(accepted.len() as u32);
        accepted.len() == content.len()
    }

    /// Keeps a segment until what is missing before it arrives. If it cannot, it will be sent
    /// again, as will its end of the connection.
    fn keep_early(&mut self, segment: &Segment) {
        let start = segment.sequence;
        let room = self.promised.wrapping_sub(start) as usize; // it starts inside the window
        let content = &segment.content[..segment.content.len().min(room)];
        let position = self
            .early
            .partition_point(|(other, _)| is_before(*other, start));
        let is_known = self
            .early
            .get(position)
            .is_some_and(|(other, known)| *other == start && known.len() >= content.len());
        if !is_known && !content.is_empty() && self.early.len() < MAX_EARLY {
            self.early.insert(position, (start, content.to_vec()));
        }
    }

    fn answer_slowly(&mut self, now: u64) {
        if now >= self.next_answer {
            self.next_answer = now + ANSWER_WAIT_MS;
            self.must_answer = true;
        }
    }

    /// Next segment due at time `now`, if there is any.
    fn poll(&mut self, now: u64) -> Option<Vec<u8>> {
        if self.ends_at.is_some_and(|time| time <= now) {
            self.state = State::Closed;
        }
        if self.state == State::Closed {
            return None;
        }
        if self.is_aborted {
            return self.reset();
        }
        if self.timer.is_some_and(|time| time <= now) {
            if self.repeats >= MAX_REPEATS && self.wait >= LAST_WAIT_MS {
                return self.reset();
            }
            self.repeats += 1;
            self.wait = (self.wait * 2).min(MAX_WAIT_MS);
            if self.window > 0 {
                self.threshold = self.reduced();
                self.congestion = self.max_content;
            }
            self.must_probe = self.window == 0;
            self.next = self.acknowledged;
            (self.timer, self.timed, self.duplicates) = (None, None, 0);
            self.repairing = None;
        }
        if matches!(self.state, State::Requesting | State::Opening) {
            if self.next != self.acknowledged {
                return None;
            }
            return Some(self.send(0, SYNCHRONIZE, 0, now));
        }

        self.promise();
        if self.must_repeat {
            self.must_repeat = false;
            let size = self.outgoing.len().min(self.max_content);
            return Some(self.send(0, 0, size, now));
        }
        let pending = self.next.wrapping_sub(self.acknowledged) as usize;
        if let Some(left) = self.outgoing.len().checked_sub(pending) {
            let window = self.window.min(self.congestion);
            let size = if self.must_probe {
                left.min(1)
            } else {
                left.min(self.max_content)
                    .min(window.saturating_sub(pending))
            };
            self.must_probe = false;
            // Small segments are only sent if there is nothing else to wait for.
            let is_worth = size == self.max_content || size == left || pending == 0;
            if size > 0 && is_worth || left == 0 && self.is_closing && !self.is_close_acknowledged {
                return Some(self.send(pending, 0, size, now));
            }
            if left > 0 && pending == 0 && self.timer.is_none() {
                self.timer = Some(now + self.wait);
            }
        }
        (self.must_answer || self.early_answers > 0).then(|| {
            self.early_answers = self.early_answers.saturating_sub(1);
            self.segment(self.last(), ACKNOWLEDGE, &[])
        })
    }

    /// Sequence number of the segments without content: the end of what has ever been sent, even
    /// if it is being sent again. With an older one the other end would discard them if it already
    /// has all that, and would never know what has arrived here. It cannot be outside its window.
    fn last(&self) -> u32 {
        // That window may have been rounded down, and going back would make this one seem old.
        let rounding = self.scales.map_or(0, |(_, scale)| (1 << scale) - 1);
        let limit = self.acknowledged.wrapping_add(self.window as u32);
        if is_before(limit.wrapping_add(rounding), self.end) {
            limit
        } else {
            self.end
        }
    }

    /// Raises the limit told to the other end, unless it is by too little.
    fn promise(&mut self) {
        let room = self.limit.saturating_sub(self.received()) as u32;
        let limit = self.expected.wrapping_add(room);
        let is_worth = limit.wrapping_sub(self.promised) as usize >= MAX_CONTENT;
        if is_before(self.promised, limit) && is_worth {
            let was_small = self.promised.wrapping_sub(self.expected) < MAX_CONTENT as u32;
            self.promised = limit;
            // It may be waiting for this, or not know that it can send a lot more.
            let more = limit.wrapping_sub(self.told) as usize;
            self.must_answer |= was_small || more >= self.limit / 2;
        }
    }

    /// Lets more data wait to be read if it is being read fast. `spare` is what all the connections
    /// can still have beyond `WINDOW`.
    fn grow(&mut self, now: u64, spare: usize) {
        if now - self.taken_since > FAST_MS {
            (self.taken, self.taken_since) = (0, now);
        }
        if self.taken < self.limit || self.scales.is_none() || self.limit == MAX_WINDOW {
            return;
        }
        let limit = (self.limit.next_power_of_two() * 2).min(MAX_WINDOW);
        if limit - self.limit <= spare {
            self.limit = limit;
            (self.taken, self.taken_since) = (0, now);
        }
    }

    /// Sends `size` bytes of `outgoing`, starting at `offset`.
    fn send(&mut self, offset: usize, flags: u8, size: usize, now: u64) -> Vec<u8> {
        let start = self.acknowledged.wrapping_add(offset as u32);
        let content: Vec<u8> = self
            .outgoing
            .range(offset..offset + size)
            .copied()
            .collect();
        let mut flags = flags;
        if self.state != State::Requesting {
            flags |= ACKNOWLEDGE;
        }
        if size > 0 {
            flags |= PUSH;
        }
        if self.is_closing && self.state == State::Open && offset + size == self.outgoing.len() {
            flags |= FINISH;
        }
        let marks = flags & (SYNCHRONIZE | FINISH);
        let end = start.wrapping_add(size as u32 + marks.count_ones());
        if is_before(self.next, end) {
            self.next = end;
        }
        if is_before(self.end, end) {
            self.end = end;
            self.timed.get_or_insert((end, now));
        }
        self.timer.get_or_insert(now + self.wait);
        self.segment(start, flags, &content)
    }

    fn segment(&mut self, sequence: u32, flags: u8, content: &[u8]) -> Vec<u8> {
        self.must_answer = false;
        self.told = self.promised;
        let window = self.promised.wrapping_sub(self.expected);
        let (window, options) = if flags & SYNCHRONIZE != 0 {
            let options = Options {
                max_content: Some(MAX_CONTENT as u16),
                // If the other end has not told it, it does not want to know this one.
                scale: (self.state == State::Requesting || self.scales.is_some()).then_some(SCALE),
            };
            (window, options)
        } else {
            let scale = self.scales.map_or(0, |(scale, _)| scale);
            (window >> scale, Options::default())
        };
        Segment {
            source: self.port,
            destination: self.remote.1,
            sequence,
            acknowledged: self.expected,
            flags,
            window: window.min(u16::MAX.into()) as u16,
            options,
            content,
        }
        .build()
    }
}

/// Connection of a program.
struct Owned {
    /// If it is pending, that of the listener.
    id: u64,
    connection: Connection,
    /// It was opened by the other end, and no program has taken it yet.
    is_pending: bool,
    /// Nobody is going to use it any more.
    is_released: bool,
}

impl Owned {
    /// Whether the listener with this name can take it.
    fn is_for(&self, listener: u64) -> bool {
        self.is_pending && self.id == listener && self.connection.state == State::Open
    }

    fn info(&self) -> Info {
        let connection = &self.connection;
        let state = match connection.state {
            State::Requesting | State::Opening => "opening",
            State::Open if self.is_pending => "pending",
            State::Open if connection.is_closing => "closing",
            State::Open if connection.is_finished => "left",
            State::Open => "open",
            State::Finished => "finished",
            State::Closed => "lost",
        };
        Info {
            id: self.id,
            port: connection.port,
            remote: connection.remote,
            state,
            received: connection.received(),
            outgoing: connection.outgoing.len(),
        }
    }

    fn is_needed(&self) -> bool {
        self.connection.state != State::Closed || !self.is_released && !self.is_pending
    }
}

/// What is known about a connection, for whoever manages the board.
pub struct Info {
    /// The one given to `open` or `take` or, if it is pending, that of the listener.
    pub id: u64,
    /// The one of the board.
    pub port: u16,
    pub remote: (Ipv4Addr, u16),
    pub state: &'static str,
    /// Bytes that the program has not read yet.
    pub received: usize,
    /// Bytes that the other end has not acknowledged yet.
    pub outgoing: usize,
}

/// Port where a program accepts connections.
struct Listener {
    id: u64,
    port: u16,
}

/// All the connections, whoever opened them.
pub struct Connections {
    random: fn() -> u64,
    owned: Vec<Owned>,
    listeners: Vec<Listener>,
}

impl Connections {
    pub fn new(random: fn() -> u64) -> Self {
        Self {
            random,
            owned: Vec::new(),
            listeners: Vec::new(),
        }
    }

    /// One of a program. Returns `None` if it has been forgotten.
    pub fn owned(&mut self, id: u64) -> Option<&mut Connection> {
        let mut owned = self.owned.iter_mut();
        let found = owned.find(|owned| owned.id == id)?;
        Some(&mut found.connection)
    }

    /// All of them, from the oldest one.
    pub fn list(&self) -> impl Iterator<Item = Info> {
        self.owned.iter().map(Owned::info)
    }

    /// Accepts connections to a port, which must be free, until `unlisten` is called. `id` must
    /// not be in use.
    pub fn listen(&mut self, id: u64, port: u16) {
        self.listeners.push(Listener { id, port });
    }

    /// Stops accepting connections to a port, and ends the ones that nobody has taken.
    pub fn unlisten(&mut self, id: u64) {
        self.listeners.retain(|listener| listener.id != id);
        for owned in &mut self.owned {
            if owned.is_pending && owned.id == id {
                owned.connection.abort();
            }
        }
    }

    /// Whether `take` would find something.
    pub fn has_pending(&self, listener: u64) -> bool {
        self.owned.iter().any(|owned| owned.is_for(listener))
    }

    /// Takes the oldest connection opened to the port of a listener, which from then on will be
    /// called `id`, as in `open`. Returns `false` if there is none.
    pub fn take(&mut self, listener: u64, id: u64) -> bool {
        let mut owned = self.owned.iter_mut();
        let Some(owned) = owned.find(|owned| owned.is_for(listener)) else {
            return false;
        };
        (owned.id, owned.is_pending) = (id, false);
        true
    }

    /// Makes room for another connection of a program. Returns `false` if it is not possible.
    fn make_room(&mut self) -> bool {
        if self.owned.len() < MAX_OWNED {
            return true;
        }
        let owned = self.owned.iter().enumerate();
        let finished = owned
            .filter(|(_, owned)| owned.is_released && owned.connection.state == State::Finished);
        let oldest = finished.min_by_key(|(_, owned)| owned.connection.ends_at);
        let Some((oldest, _)) = oldest else {
            return false;
        };
        self.owned.remove(oldest);
        true
    }

    /// Asks `remote` to open a connection, which will be called `id`: it must not be in use.
    /// It is kept until `release` is called. Returns `false` if there are too many.
    pub fn open(&mut self, id: u64, remote: (Ipv4Addr, u16)) -> bool {
        if !self.make_room() {
            return false;
        }
        let number = (self.random)();
        let mut port = FIRST_FREE_PORT | number as u16;
        // With that of the other end, a connection with the board itself would be its own other end.
        while port == remote.1 || self.owned.iter().any(|owned| owned.connection.port == port) {
            port = FIRST_FREE_PORT | port.wrapping_add(1);
        }
        self.owned.push(Owned {
            id,
            connection: Connection::request(remote, port, (number >> 32) as u32),
            is_pending: false,
            is_released: false,
        });
        true
    }

    /// Ends a connection of a program, once everything has been sent.
    pub fn release(&mut self, id: u64) {
        let mut owned = self.owned.iter_mut();
        let Some(owned) = owned.find(|owned| owned.id == id) else {
            return;
        };
        owned.is_released = true;
        match owned.connection.state {
            State::Requesting => owned.connection.abort(),
            _ => owned.connection.close(),
        }
    }

    /// Forgets all the connections, without telling the other ends. The ports go on being
    /// listened to.
    pub fn clear(&mut self) {
        self.owned.clear();
    }

    /// When `poll` must be called again.
    pub fn deadline(&self) -> u64 {
        let owned = self.owned.iter();
        let owned = owned.map(|owned| owned.connection.deadline());
        owned.min().unwrap_or(u64::MAX)
    }

    /// Handles a segment, whose checksum must be correct. Returns the answer to those that
    /// do not belong to any connection.
    pub fn receive(&mut self, source: Ipv4Addr, segment: &[u8], now: u64) -> Option<Vec<u8>> {
        let segment = Segment::parse(segment)?;
        let is_request =
            segment.flags & (SYNCHRONIZE | ACKNOWLEDGE | RESET | FINISH) == SYNCHRONIZE;
        let mut listeners = self.listeners.iter();
        let listener = listeners.find(|listener| listener.port == segment.destination);
        let listener = listener.map(|listener| listener.id);
        // The other end may use the same port again for a new connection.
        let is_new = |connection: &Connection| {
            is_request
                && connection.state == State::Finished
                && is_before(connection.expected, segment.sequence)
        };

        let mut owned = self.owned.iter();
        let known = owned.position(|owned| {
            let connection = &owned.connection;
            connection.is_for(source, &segment) && connection.state != State::Closed
        });
        if let Some(index) = known {
            let connection = &mut self.owned[index].connection;
            if listener.is_none() || !is_new(connection) {
                return connection.receive(&segment, now);
            }
            // If it is finished, the program has already released it.
            self.owned.remove(index);
        }
        if let Some(listener) = listener.filter(|_| is_request) {
            self.accept_for(listener, source, &segment);
            return None;
        }

        segment.refuse()
    }

    /// Leaves a new connection for the program that listens. Without room it is not answered:
    /// the other end will try again.
    fn accept_for(&mut self, listener: u64, source: Ipv4Addr, request: &Segment) {
        let pending = self.owned.iter();
        let pending = pending.filter(|owned| owned.is_pending && owned.id == listener);
        if pending.count() >= MAX_PENDING || !self.make_room() {
            return;
        }
        let first = (self.random)() as u32;
        self.owned.push(Owned {
            id: listener,
            connection: Connection::accept(source, request, first),
            is_pending: true,
            is_released: false,
        });
    }

    /// Next segment due at time `now`, and who it is for.
    pub fn poll(&mut self, now: u64) -> Option<(Ipv4Addr, Vec<u8>)> {
        let extra = |owned: &Owned| owned.connection.limit - WINDOW;
        let mut spare = MAX_WINDOWS.saturating_sub(self.owned.iter().map(extra).sum());
        let owned = self.owned.iter_mut();
        let mut connections = owned.map(|owned| &mut owned.connection);
        let next = connections.find_map(|connection| {
            let before = connection.limit;
            connection.grow(now, spare);
            spare -= connection.limit - before;
            let segment = connection.poll(now)?;
            Some((connection.remote.0, segment))
        });
        self.owned.retain(Owned::is_needed);
        next
    }
}
