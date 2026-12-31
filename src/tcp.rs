//! TCP connections (RFC 9293). Only incoming ones are supported for now.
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

/// Received data that can be waiting to be read.
pub const WINDOW: usize = 8 * 1024;
const MAX_CONNECTIONS: usize = 16;

/// Wait before repeating what has not been acknowledged (RFC 6298).
const MIN_WAIT_MS: u64 = 1_000;
const MAX_WAIT_MS: u64 = 60_000;
/// Repetitions without any progress before giving up: about one minute.
const MAX_REPEATS: u32 = 5;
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
    /// Largest content that the other end accepts, if it says so.
    max_content: Option<u16>,
    content: &'a [u8],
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
            max_content: max_content(segment.get(HEADER..content)?),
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
        let options = match self.max_content {
            Some(size) => &[&[2, 4], &size.to_be_bytes()[..]].concat()[..],
            None => &[],
        };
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
                max_content: None,
                content: &[],
            }
            .build(),
        )
    }
}

fn max_content(mut options: &[u8]) -> Option<u16> {
    const END: u8 = 0;
    const PADDING: u8 = 1;
    const MAX_CONTENT: u8 = 2;
    loop {
        match *options {
            [] | [END, ..] => return None,
            [PADDING, ..] => options = &options[1..],
            [MAX_CONTENT, 4, high, low, ..] => return Some(u16::from_be_bytes([high, low])),
            [_, size, ..] if size >= 2 => options = options.get(size.into()..)?,
            _ => return None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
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
    opened_at: u64,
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
    max_content: usize,
    /// Data that the network is thought to stand, and up to where it grows fast (RFC 5681).
    congestion: usize,
    threshold: usize,
    duplicates: u32,
    must_repeat: bool,
    must_probe: bool,

    /// When to repeat what has not been acknowledged.
    timer: Option<u64>,
    repeats: u32,
    wait: u64,
    /// Average time that an acknowledgment takes, and how much it varies.
    delay: Option<(u64, u64)>,
    /// Sequence number whose acknowledgment is being timed, and when it was sent.
    timed: Option<(u32, u64)>,

    /// Data received and not read yet.
    incoming: Vec<u8>,
    is_finished: bool,
    /// Sequence number of the next byte to receive, and up to where the other end has been
    /// told that it can send.
    expected: u32,
    promised: u32,
    must_answer: bool,
    next_answer: u64,
}

impl Connection {
    fn new(source: Ipv4Addr, request: &Segment, first: u32, now: u64) -> Self {
        let limit = request.max_content.map_or(DEFAULT_CONTENT, usize::from);
        let max_content = limit.clamp(MIN_CONTENT, MAX_CONTENT);
        let expected = request.sequence.wrapping_add(1);
        Self {
            remote: (source, request.source),
            port: request.destination,
            state: State::Opening,
            opened_at: now,
            ends_at: None,
            outgoing: VecDeque::new(),
            is_closing: false,
            is_close_acknowledged: false,
            is_aborted: false,
            acknowledged: first,
            next: first,
            end: first,
            window: request.window.into(),
            window_source: (request.sequence, first),
            max_content,
            congestion: 3 * max_content,
            threshold: usize::MAX,
            duplicates: 0,
            must_repeat: false,
            must_probe: false,
            timer: None,
            repeats: 0,
            wait: MIN_WAIT_MS,
            delay: None,
            timed: None,
            incoming: Vec::new(),
            is_finished: false,
            expected,
            promised: expected.wrapping_add(WINDOW as u32),
            must_answer: false,
            next_answer: 0,
        }
    }

    /// Address and port of the other end. No other active connection has the same ones.
    pub fn remote(&self) -> (Ipv4Addr, u16) {
        self.remote
    }

    pub fn opened_at(&self) -> u64 {
        self.opened_at
    }

    /// Whether data can still be sent.
    pub fn is_open(&self) -> bool {
        self.state == State::Open && !self.is_closing
    }

    /// Whether everything has been sent and received, or the connection has been lost.
    pub fn is_over(&self) -> bool {
        matches!(self.state, State::Finished | State::Closed)
    }

    /// Data received and not read yet: at most `WINDOW` bytes.
    pub fn received(&self) -> &[u8] {
        &self.incoming
    }

    /// Takes the first `size` bytes received, which must be there, and makes room for more.
    pub fn read(&mut self, size: usize) -> Vec<u8> {
        self.incoming.drain(..size).collect()
    }

    /// Whether the other end will not send anything else.
    pub fn is_finished(&self) -> bool {
        self.is_finished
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
        self.incoming = Vec::new();
    }

    /// Ends the connection right away, even if there was something left to send.
    pub fn abort(&mut self) {
        self.is_aborted = true;
    }

    /// Forgets the connection. Returns the segment that tells the other end.
    fn reset(&mut self) -> Vec<u8> {
        self.state = State::Closed;
        self.segment(self.next, RESET | ACKNOWLEDGE, None, &[])
    }

    fn deadline(&self) -> u64 {
        let timer = self.timer.unwrap_or(u64::MAX);
        timer.min(self.ends_at.unwrap_or(u64::MAX))
    }

    fn receive(&mut self, segment: &Segment, now: u64) -> Option<Vec<u8>> {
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
        let oldest = self.acknowledged.wrapping_sub(MAX_WINDOW);
        if is_before(self.end, number) || is_before(number, oldest) {
            self.answer_slowly(now);
            return false;
        }
        if is_before(self.acknowledged, number) {
            self.advance(number, now);
        } else if number == self.acknowledged
            && segment.size() == 0
            && usize::from(segment.window) == self.window
            && self.window > 0
            && self.next != self.acknowledged
        {
            self.duplicates += 1;
            if self.duplicates == DUPLICATES {
                self.must_repeat = true;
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
            self.window = segment.window.into();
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
        self.congestion += if self.congestion < self.threshold {
            count.min(self.max_content)
        } else {
            (self.max_content * self.max_content / self.congestion).max(1)
        };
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
        // If something is missing before it, it is discarded: it will be sent again.
        if self.is_finished || is_before(self.expected, segment.sequence) {
            return;
        }
        let repeated = self.expected.wrapping_sub(segment.sequence) as usize;
        let content = segment.content.get(repeated..).unwrap_or_default();
        let room = self.promised.wrapping_sub(self.expected) as usize;
        let accepted = &content[..content.len().min(room)];
        if !self.is_closing {
            self.incoming.extend(accepted);
        }
        self.expected = self.expected.wrapping_add(accepted.len() as u32);
        if segment.has(FINISH) && accepted.len() == content.len() {
            self.expected = self.expected.wrapping_add(1);
            self.is_finished = true;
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
            return Some(self.reset());
        }
        if self.timer.is_some_and(|time| time <= now) {
            if self.repeats == MAX_REPEATS {
                return Some(self.reset());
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
        }
        if self.state == State::Opening {
            if self.next != self.acknowledged {
                return None;
            }
            let limit = Some(MAX_CONTENT as u16);
            return Some(self.send(0, SYNCHRONIZE, limit, 0, now));
        }

        self.promise();
        if self.must_repeat {
            self.must_repeat = false;
            let size = self.outgoing.len().min(self.max_content);
            return Some(self.send(0, 0, None, size, now));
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
                return Some(self.send(pending, 0, None, size, now));
            }
            if left > 0 && pending == 0 && self.timer.is_none() {
                self.timer = Some(now + self.wait);
            }
        }
        self.must_answer
            .then(|| self.segment(self.next, ACKNOWLEDGE, None, &[]))
    }

    /// Raises the limit told to the other end, unless it is by too little.
    fn promise(&mut self) {
        let room = (WINDOW - self.incoming.len()) as u32;
        let limit = self.expected.wrapping_add(room);
        let is_worth = limit.wrapping_sub(self.promised) as usize >= MAX_CONTENT;
        if is_before(self.promised, limit) && is_worth {
            let was_small = self.promised.wrapping_sub(self.expected) < MAX_CONTENT as u32;
            self.promised = limit;
            // It may be waiting for this.
            self.must_answer |= was_small;
        }
    }

    /// Sends `size` bytes of `outgoing`, starting at `offset`.
    fn send(
        &mut self,
        offset: usize,
        flags: u8,
        max_content: Option<u16>,
        size: usize,
        now: u64,
    ) -> Vec<u8> {
        let start = self.acknowledged.wrapping_add(offset as u32);
        let content: Vec<u8> = self
            .outgoing
            .range(offset..offset + size)
            .copied()
            .collect();
        let mut flags = flags | ACKNOWLEDGE;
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
        self.segment(start, flags, max_content, &content)
    }

    fn segment(
        &mut self,
        sequence: u32,
        flags: u8,
        max_content: Option<u16>,
        content: &[u8],
    ) -> Vec<u8> {
        self.must_answer = false;
        Segment {
            source: self.port,
            destination: self.remote.1,
            sequence,
            acknowledged: self.expected,
            flags,
            window: self.promised.wrapping_sub(self.expected) as u16,
            max_content,
            content,
        }
        .build()
    }
}

/// Connections to a port.
pub struct Listener {
    port: u16,
    random: fn() -> u64,
    connections: Vec<Connection>,
}

impl Listener {
    pub fn new(port: u16, random: fn() -> u64) -> Self {
        Self {
            port,
            random,
            connections: Vec::new(),
        }
    }

    pub fn connections(&mut self) -> &mut [Connection] {
        &mut self.connections
    }

    /// Forgets all the connections, without telling the other ends.
    pub fn clear(&mut self) {
        self.connections.clear();
    }

    /// When `poll` must be called again.
    pub fn deadline(&self) -> u64 {
        let deadlines = self.connections.iter().map(Connection::deadline);
        deadlines.min().unwrap_or(u64::MAX)
    }

    /// Handles a segment, whose checksum must be correct. Returns the answer to those that
    /// do not belong to any connection.
    pub fn receive(&mut self, source: Ipv4Addr, segment: &[u8], now: u64) -> Option<Vec<u8>> {
        let segment = Segment::parse(segment)?;
        let is_request =
            segment.flags & (SYNCHRONIZE | ACKNOWLEDGE | RESET | FINISH) == SYNCHRONIZE;
        let known = self.connections.iter().position(|connection| {
            connection.remote == (source, segment.source) && connection.port == segment.destination
        });
        if let Some(index) = known {
            let connection = &mut self.connections[index];
            // The other end may use the same port again for a new connection.
            let is_new = is_request
                && connection.state == State::Finished
                && is_before(connection.expected, segment.sequence);
            if !is_new {
                return connection.receive(&segment, now);
            }
            self.connections.swap_remove(index);
        }
        if !is_request || segment.destination != self.port {
            return segment.refuse();
        }
        if self.connections.len() == MAX_CONNECTIONS {
            // Without room it is not answered: the other end will try again.
            let finished = self.connections.iter().enumerate();
            let (oldest, _) = finished
                .filter(|(_, connection)| connection.state == State::Finished)
                .min_by_key(|(_, connection)| connection.ends_at)?;
            self.connections.swap_remove(oldest);
        }
        let first = (self.random)() as u32;
        self.connections
            .push(Connection::new(source, &segment, first, now));
        None
    }

    /// Next segment due at time `now`, and who it is for.
    pub fn poll(&mut self, now: u64) -> Option<(Ipv4Addr, Vec<u8>)> {
        let next = self.connections.iter_mut().find_map(|connection| {
            let segment = connection.poll(now)?;
            Some((connection.remote.0, segment))
        });
        self.connections
            .retain(|connection| connection.state != State::Closed);
        next
    }
}
