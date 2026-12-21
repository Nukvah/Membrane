//! One uTP connection's state, with no I/O: packets come in through [`Conn::on_packet`],
//! time passes through [`Conn::tick`], and every packet to send is pushed onto `out`. The
//! socket (`mod.rs`) does the sending and waking.
//!
//! Congestion control is LEDBAT (RFC 6817), as BEP 29 has it: the window grows while the
//! one-way delay stays under a 100 ms target over the lowest delay seen, and shrinks as it
//! goes past, so uTP gives way to other traffic on the line instead of filling its queue.
//! The window starts with slow start (doubling each round trip) until the delay rises, a
//! loss, or the threshold. Lost packets are found by selective acks (3 later packets
//! arrived), by 3 duplicate acks, or by the retransmission timeout.

use std::collections::{HashMap, VecDeque};
use std::io::{self, IoSliceMut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::packet::{self, Header, Kind, Packet, before};

/// Payload bytes in a full packet: 1400 bytes of UDP payload with the header and room for a
/// selective ack, which fits the usual 1500-byte path (and PPPoE's 1492).
pub const MSS: usize = 1380;
const MIN_CWND: usize = 2 * MSS;
const INIT_CWND: usize = 4 * MSS;
const MAX_CWND: usize = 8 * 1024 * 1024;
/// LEDBAT's target for the queueing delay we add, in microseconds.
const TARGET_US: f64 = 100_000.0;
/// Slow start ends once the delay we add reaches this share of the target.
const SLOW_START_EXIT: f64 = 0.5;
const GAIN: f64 = 1.0;
/// What we take before the reader catches up (the window we advertise).
const RECV_BUF: usize = 1024 * 1024;
/// Bytes a writer may hand over beyond what the window lets out: little, so a busy upload
/// doesn't queue the wire's small messages behind it (as `small_send_queue` for TCP).
pub const SEND_BUF: usize = 16 * 1024;
const MIN_RTO: Duration = Duration::from_millis(500);
const MAX_RTO: Duration = Duration::from_secs(30);
/// Timeouts in a row before the connection is given up (about 1.5 minutes of silence).
const MAX_TIMEOUTS: u32 = 7;
/// A dial's SYN schedule: the wait after each SYN before the next, the last one before the
/// dial fails. SYNs at 0, 1 and 3 s, given up at 7 s.
pub const DIAL_SYNS: &[Duration] = &[
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// A hole punching dial's (BEP 55) SYNs: when each goes, after the one before, every one a
/// connection of its own (see `UtpSocket::punch`). A quick burst, then backing off: the
/// peer's router lets our SYN in only once the peer's own SYN went out, and the two sides
/// start at slightly different moments, so the first few are usually lost. At 0, 0.25,
/// 0.5, 1, 2, 4 and 8 s.
pub const PUNCH_SYNS: &[Duration] = &[
    Duration::from_millis(250),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// One SYN, never repeated, answered within 16 s or given up (each step of a punch).
pub const ONE_SYN: &[Duration] = &[Duration::from_secs(16)];
/// An idle connection sends an ack this often, so routers keep its mapping.
const KEEPALIVE: Duration = Duration::from_secs(20);
/// Packets after a gap kept for later.
const MAX_OOO: u16 = 1024;
/// Packets waiting for the reader at most: each costs memory of its own, so a megabyte that
/// came one byte at a time would take many.
const MAX_UNREAD: usize = 4096;
/// A closed connection's last data gets this long to be acked.
const LINGER: Duration = Duration::from_secs(30);
/// Base delays: the lowest one-way delay of each of the last 10 minutes (RFC 6817).
const BASE_BUCKET: Duration = Duration::from_secs(60);
const BASE_BUCKETS: usize = 10;

/// Microseconds on a clock shared by all connections, as uTP timestamps carry them.
pub fn ts(now: Instant) -> u32 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(|| now - Duration::from_secs(1));
    now.saturating_duration_since(epoch).as_micros() as u32
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    SynSent,
    Connected,
    Closed,
}

struct Sent {
    seq: u16,
    kind: Kind,
    data: Vec<u8>,
    sent: Instant,
    resends: u32,
    acked: bool,
    lost: bool,
    fast_resent: bool,
}

#[derive(Default)]
struct BaseDelay {
    buckets: VecDeque<(Instant, u32)>,
}

impl BaseDelay {
    fn add(&mut self, d: u32, now: Instant) {
        match self.buckets.back_mut() {
            Some((start, min)) if now.duration_since(*start) < BASE_BUCKET => *min = (*min).min(d),
            _ => {
                self.buckets.push_back((now, d));
                if self.buckets.len() > BASE_BUCKETS {
                    self.buckets.pop_front();
                }
            }
        }
    }

    fn min(&self) -> Option<u32> {
        self.buckets.iter().map(|b| b.1).min()
    }
}

pub struct Conn {
    pub state: State,
    pub recv_id: u16,
    pub send_id: u16,
    /// The next sequence number to use.
    seq_nr: u16,
    /// The last packet received in order.
    ack_nr: u16,

    send_buf: VecDeque<u8>,
    inflight: VecDeque<Sent>,
    /// Payload bytes not acked yet, `lost` ones included.
    inflight_bytes: usize,
    lost_bytes: usize,
    cwnd: f64,
    ssthresh: usize,
    slow_start: bool,
    peer_wnd: usize,
    srtt: Option<f64>,
    rttvar: f64,
    rto: Duration,
    rto_at: Option<Instant>,
    timeouts: u32,
    /// While a loss is being repaired, packets up to here can't halve the window again.
    recovery: Option<u16>,
    last_ack: u16,
    dup_acks: u32,
    base: BaseDelay,

    /// Delivered packets not read yet, kept as they came (no buffer to grow and copy into).
    recv_buf: VecDeque<Vec<u8>>,
    /// Bytes of the first packet already read.
    recv_off: usize,
    recv_len: usize,
    ooo: HashMap<u16, Vec<u8>>,
    ooo_bytes: usize,
    fin_at: Option<u16>,
    /// The peer sent FIN and we read up to it.
    pub eof: bool,
    /// Our receive time minus the peer's send time, of the last packet: echoed back.
    reply_micro: u32,
    /// The window we last told the peer about.
    adv_wnd: usize,
    pub need_ack: bool,
    /// Our side is done writing: FIN once the data is out.
    want_fin: bool,
    fin_sent: bool,
    /// Nobody reads any more: incoming data is acked and dropped.
    pub discard: bool,
    pub error: Option<io::ErrorKind>,
    last_send: Instant,
    syn_sent: Instant,
    syn_tries: u32,
    syn_plan: &'static [Duration],
    closing_since: Option<Instant>,
}

impl Conn {
    fn new(recv_id: u16, send_id: u16, state: State, now: Instant) -> Self {
        Self {
            state,
            recv_id,
            send_id,
            seq_nr: rand::random(),
            ack_nr: 0,
            send_buf: VecDeque::new(),
            inflight: VecDeque::new(),
            inflight_bytes: 0,
            lost_bytes: 0,
            cwnd: INIT_CWND as f64,
            ssthresh: MAX_CWND,
            slow_start: true,
            peer_wnd: RECV_BUF,
            srtt: None,
            rttvar: 0.0,
            rto: Duration::from_secs(1),
            rto_at: None,
            timeouts: 0,
            recovery: None,
            last_ack: 0,
            dup_acks: 0,
            base: BaseDelay::default(),
            recv_buf: VecDeque::new(),
            recv_off: 0,
            recv_len: 0,
            ooo: HashMap::new(),
            ooo_bytes: 0,
            fin_at: None,
            eof: false,
            reply_micro: 0,
            adv_wnd: RECV_BUF,
            need_ack: false,
            want_fin: false,
            fin_sent: false,
            discard: false,
            error: None,
            last_send: now,
            syn_sent: now,
            syn_tries: 0,
            syn_plan: DIAL_SYNS,
            closing_since: None,
        }
    }

    /// We dial: a SYN goes out, and again on the schedule of `syns` (see [`DIAL_SYNS`]).
    pub fn outgoing(
        recv_id: u16,
        syns: &'static [Duration],
        now: Instant,
        out: &mut Vec<Vec<u8>>,
    ) -> Self {
        let mut c = Self::new(recv_id, recv_id.wrapping_add(1), State::SynSent, now);
        c.syn_plan = syns;
        c.send_syn(now, out);
        c
    }

    /// A peer's SYN: we answer with a state packet and are connected.
    pub fn incoming(syn: &Packet<'_>, now: Instant, out: &mut Vec<Vec<u8>>) -> Self {
        let mut c = Self::new(
            syn.h.conn_id.wrapping_add(1),
            syn.h.conn_id,
            State::Connected,
            now,
        );
        c.ack_nr = syn.h.seq;
        c.last_ack = c.seq_nr.wrapping_sub(1);
        c.peer_wnd = syn.h.wnd as usize;
        c.note_ts(syn, now);
        c.emit(Kind::State, c.seq_nr, &[], now, out);
        c
    }

    fn send_syn(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        if self.syn_tries == 0 {
            self.seq_nr = self.seq_nr.wrapping_add(1);
            self.syn_sent = now;
        }
        let seq = self.seq_nr.wrapping_sub(1);
        self.emit(Kind::Syn, seq, &[], now, out);
        let wait = self.syn_plan[(self.syn_tries as usize).min(self.syn_plan.len() - 1)];
        self.syn_tries += 1;
        self.rto_at = Some(now + wait);
    }

    fn recv_window(&self) -> usize {
        if self.recv_buf.len() >= MAX_UNREAD {
            return 0;
        }
        RECV_BUF.saturating_sub(self.recv_len + self.ooo_bytes)
    }

    fn window(&self) -> usize {
        (self.cwnd as usize).min(self.peer_wnd)
    }

    fn sack(&self) -> Option<Vec<u8>> {
        if self.ooo.is_empty() {
            return None;
        }
        let first = self.ack_nr.wrapping_add(2);
        let last = self
            .ooo
            .keys()
            .map(|&s| s.wrapping_sub(first) as usize)
            .filter(|&d| d < usize::from(MAX_OOO))
            .max()?;
        let mut bits = vec![0u8; (last / 32 + 1) * 4];
        for &s in self.ooo.keys() {
            let d = s.wrapping_sub(first) as usize;
            if d < bits.len() * 8 {
                bits[d / 8] |= 1 << (d % 8);
            }
        }
        Some(bits)
    }

    fn emit(&mut self, kind: Kind, seq: u16, payload: &[u8], now: Instant, out: &mut Vec<Vec<u8>>) {
        self.adv_wnd = self.recv_window();
        let h = Header {
            conn_id: if kind == Kind::Syn {
                self.recv_id
            } else {
                self.send_id
            },
            ts: ts(now),
            ts_diff: self.reply_micro,
            wnd: self.adv_wnd as u32,
            seq,
            ack: self.ack_nr,
        };
        let sack = if kind == Kind::Syn { None } else { self.sack() };
        let mut b = Vec::with_capacity(packet::HEADER + 8 + payload.len());
        packet::write(&mut b, kind, &h, sack.as_deref(), payload);
        out.push(b);
        self.last_send = now;
        if kind != Kind::Syn {
            self.need_ack = false;
        }
    }

    fn note_ts(&mut self, p: &Packet<'_>, now: Instant) {
        if p.h.ts != 0 {
            self.reply_micro = ts(now).wrapping_sub(p.h.ts);
        }
    }

    fn close_with(&mut self, e: io::ErrorKind) {
        self.state = State::Closed;
        self.error.get_or_insert(e);
    }

    pub fn on_packet(&mut self, p: &Packet<'_>, now: Instant, out: &mut Vec<Vec<u8>>) {
        if self.state == State::Closed {
            return;
        }
        self.note_ts(p, now);
        match p.kind {
            Kind::Reset => {
                let e = if self.state == State::SynSent {
                    io::ErrorKind::ConnectionRefused
                } else {
                    io::ErrorKind::ConnectionReset
                };
                self.close_with(e);
                return;
            }
            Kind::Syn => {
                // Our state packet was lost: send it again.
                self.need_ack = true;
                return;
            }
            _ => {}
        }
        if self.state == State::SynSent {
            // State packets carry the next sequence number the peer will use.
            self.state = State::Connected;
            self.ack_nr = p.h.seq.wrapping_sub(1);
            self.last_ack = self.seq_nr.wrapping_sub(1);
            self.rto_at = None;
            self.timeouts = 0;
            if self.syn_tries == 1 {
                self.rtt_sample(now.duration_since(self.syn_sent));
            }
        }
        self.peer_wnd = p.h.wnd as usize;
        self.on_ack(p, now);
        if matches!(p.kind, Kind::Data | Kind::Fin) {
            self.on_data(p);
        }
        self.flush(now, out);
    }

    fn on_data(&mut self, p: &Packet<'_>) {
        self.need_ack = true;
        if self.eof {
            return;
        }
        let next = self.ack_nr.wrapping_add(1);
        let is_fin = p.kind == Kind::Fin;
        if p.h.seq == next {
            // Past the window we gave: drop it unacked, the peer sends it again. Without
            // this a peer that ignores our window could fill memory.
            if p.payload.len() > self.recv_window() && !self.discard {
                return;
            }
            self.deliver(p.h.seq, p.payload.to_vec(), is_fin);
            while let Some(d) = self.ooo.remove(&self.ack_nr.wrapping_add(1)) {
                self.ooo_bytes -= d.len();
                let seq = self.ack_nr.wrapping_add(1);
                let fin = self.fin_at == Some(seq);
                self.deliver(seq, d, fin);
                if self.eof {
                    break;
                }
            }
        } else if before(next, p.h.seq)
            && p.h.seq.wrapping_sub(next) < MAX_OOO
            && !self.ooo.contains_key(&p.h.seq)
            && p.payload.len() <= self.recv_window()
        {
            if is_fin {
                self.fin_at = Some(p.h.seq);
            }
            self.ooo_bytes += p.payload.len();
            self.ooo.insert(p.h.seq, p.payload.to_vec());
        }
    }

    fn deliver(&mut self, seq: u16, data: Vec<u8>, fin: bool) {
        self.ack_nr = seq;
        if fin {
            self.eof = true;
            self.ooo.clear();
            self.ooo_bytes = 0;
        } else if !self.discard && !data.is_empty() {
            self.recv_len += data.len();
            self.recv_buf.push_back(data);
        }
    }

    fn rtt_sample(&mut self, s: Duration) {
        let s = s.as_secs_f64();
        match self.srtt {
            None => {
                self.srtt = Some(s);
                self.rttvar = s / 2.0;
            }
            Some(r) => {
                self.rttvar += ((r - s).abs() - self.rttvar) / 4.0;
                self.srtt = Some(r + (s - r) / 8.0);
            }
        }
        let rto = Duration::from_secs_f64(self.srtt.unwrap_or(1.0) + 4.0 * self.rttvar);
        self.rto = rto.clamp(MIN_RTO, MAX_RTO);
    }

    fn mark_lost(&mut self, i: usize) {
        let f = &mut self.inflight[i];
        if !f.lost && !f.acked {
            f.lost = true;
            self.lost_bytes += f.data.len();
        }
    }

    fn acked(&mut self, i: usize, now: Instant, rtt: &mut Option<Duration>) -> usize {
        let f = &mut self.inflight[i];
        if f.acked {
            return 0;
        }
        f.acked = true;
        let len = f.data.len();
        self.inflight_bytes -= len;
        if f.lost {
            f.lost = false;
            self.lost_bytes -= len;
        }
        if f.resends == 0 {
            *rtt = Some(now.duration_since(f.sent));
        }
        // A FIN counts as a byte, so acking only it still makes progress.
        len.max(1)
    }

    fn on_ack(&mut self, p: &Packet<'_>, now: Instant) {
        let ack = p.h.ack;
        // An ack for something we never sent.
        if before(self.seq_nr.wrapping_sub(1), ack) {
            return;
        }
        let window_full = self.inflight_bytes - self.lost_bytes + MSS > self.window();
        let mut acked = 0;
        let mut rtt = None;
        for i in 0..self.inflight.len() {
            if before(ack, self.inflight[i].seq) {
                break;
            }
            acked += self.acked(i, now, &mut rtt);
        }
        if let Some(bits) = p.sack {
            let first = ack.wrapping_add(2);
            for i in 0..self.inflight.len() {
                let d = self.inflight[i].seq.wrapping_sub(first) as usize;
                if d < bits.len() * 8 && bits[d / 8] & (1 << (d % 8)) != 0 {
                    acked += self.acked(i, now, &mut rtt);
                }
            }
            // A packet that 3 later ones overtook is lost.
            let mut later = 0;
            let mut lost = false;
            for i in (0..self.inflight.len()).rev() {
                let f = &self.inflight[i];
                if f.acked {
                    later += 1;
                } else if later >= 3 && !f.fast_resent {
                    self.inflight[i].fast_resent = true;
                    self.mark_lost(i);
                    lost = true;
                }
            }
            if lost {
                self.on_loss();
            }
        }
        while self.inflight.front().is_some_and(|f| f.acked) {
            self.inflight.pop_front();
        }

        let progress = before(self.last_ack, ack);
        if acked == 0
            && !progress
            && p.kind == Kind::State
            && p.sack.is_none()
            && !self.inflight.is_empty()
        {
            self.dup_acks += 1;
            if self.dup_acks == 3 && !self.inflight[0].fast_resent {
                self.inflight[0].fast_resent = true;
                self.mark_lost(0);
                self.on_loss();
            }
        } else if progress {
            self.dup_acks = 0;
        }
        if progress {
            self.last_ack = ack;
        }
        if let Some(r) = rtt {
            self.rtt_sample(r);
        }
        if acked > 0 {
            self.timeouts = 0;
            self.rto_at = (!self.inflight.is_empty()).then(|| now + self.rto);
            if self.recovery.is_some_and(|r| !before(ack, r)) {
                self.recovery = None;
            }
            self.ledbat(p.h.ts_diff, acked, window_full, now);
        }
    }

    fn on_loss(&mut self) {
        if self.recovery.is_none() {
            self.cwnd = (self.cwnd / 2.0).max(MIN_CWND as f64);
            self.ssthresh = self.cwnd as usize;
            self.slow_start = false;
            self.recovery = Some(self.seq_nr.wrapping_sub(1));
        }
    }

    fn ledbat(&mut self, ts_diff: u32, acked: usize, window_full: bool, now: Instant) {
        let mut our_delay = 0.0;
        if ts_diff != 0 {
            self.base.add(ts_diff, now);
            if let Some(base) = self.base.min() {
                let d = ts_diff.wrapping_sub(base);
                // A clock step makes it look huge: ignore that sample.
                if d < 10_000_000 {
                    our_delay = f64::from(d);
                }
            }
        }
        // A window we don't fill says nothing about the path.
        if !window_full {
            return;
        }
        let acked = acked as f64;
        if self.slow_start {
            if our_delay >= TARGET_US * SLOW_START_EXIT {
                self.slow_start = false;
            } else {
                self.cwnd += acked;
                if self.cwnd >= self.ssthresh as f64 {
                    self.slow_start = false;
                }
                self.cwnd = self.cwnd.min(MAX_CWND as f64);
                return;
            }
        }
        let off_target = ((TARGET_US - our_delay) / TARGET_US).clamp(-1.0, 1.0);
        self.cwnd += GAIN * off_target * acked * MSS as f64 / self.cwnd;
        self.cwnd = self.cwnd.clamp(MIN_CWND as f64, MAX_CWND as f64);
    }

    /// Sends what the window lets out: lost packets first, then new data, then our FIN.
    pub fn flush(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        if self.state != State::Connected {
            return;
        }
        let wnd = self.window();
        for i in 0..self.inflight.len() {
            let in_network = self.inflight_bytes - self.lost_bytes;
            if !self.inflight[i].lost {
                continue;
            }
            if in_network > 0 && in_network + self.inflight[i].data.len() > wnd {
                break;
            }
            let f = &mut self.inflight[i];
            f.lost = false;
            f.resends += 1;
            f.sent = now;
            let (kind, seq, data) = (f.kind, f.seq, f.data.clone());
            self.lost_bytes -= data.len();
            self.emit(kind, seq, &data, now, out);
        }
        while !self.send_buf.is_empty() {
            let len = MSS.min(self.send_buf.len());
            let in_network = self.inflight_bytes - self.lost_bytes;
            if in_network > 0 && in_network + len > wnd {
                break;
            }
            let data: Vec<u8> = self.send_buf.drain(..len).collect();
            let seq = self.seq_nr;
            self.seq_nr = seq.wrapping_add(1);
            self.emit(Kind::Data, seq, &data, now, out);
            self.inflight_bytes += len;
            self.inflight.push_back(Sent {
                seq,
                kind: Kind::Data,
                data,
                sent: now,
                resends: 0,
                acked: false,
                lost: false,
                fast_resent: false,
            });
        }
        if self.want_fin && !self.fin_sent && self.send_buf.is_empty() {
            let seq = self.seq_nr;
            self.seq_nr = seq.wrapping_add(1);
            self.emit(Kind::Fin, seq, &[], now, out);
            self.fin_sent = true;
            self.inflight.push_back(Sent {
                seq,
                kind: Kind::Fin,
                data: Vec::new(),
                sent: now,
                resends: 0,
                acked: false,
                lost: false,
                fast_resent: false,
            });
        }
        if self.rto_at.is_none() && !self.inflight.is_empty() {
            self.rto_at = Some(now + self.rto);
        }
    }

    pub fn send_ack(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        if self.need_ack && self.state == State::Connected {
            self.emit(Kind::State, self.seq_nr, &[], now, out);
        }
    }

    pub fn tick(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        match self.state {
            State::Closed => {}
            State::SynSent => {
                if self.rto_at.is_some_and(|t| now >= t) {
                    if self.syn_tries as usize >= self.syn_plan.len() {
                        self.close_with(io::ErrorKind::TimedOut);
                    } else {
                        self.send_syn(now, out);
                    }
                }
            }
            State::Connected => {
                if self.rto_at.is_some_and(|t| now >= t) && !self.inflight.is_empty() {
                    self.timeouts += 1;
                    if self.timeouts > MAX_TIMEOUTS {
                        self.close_with(io::ErrorKind::TimedOut);
                        return;
                    }
                    // Everything out may be gone: start again from one packet.
                    self.ssthresh = ((self.cwnd / 2.0) as usize).max(MIN_CWND);
                    self.cwnd = MSS as f64;
                    self.slow_start = true;
                    self.recovery = Some(self.seq_nr.wrapping_sub(1));
                    for i in 0..self.inflight.len() {
                        self.mark_lost(i);
                    }
                    self.rto = (self.rto * 2).min(MAX_RTO);
                    self.rto_at = Some(now + self.rto);
                    self.flush(now, out);
                }
                if self.fin_sent && self.inflight.is_empty() {
                    self.state = State::Closed;
                    return;
                }
                if self
                    .closing_since
                    .is_some_and(|t| now.duration_since(t) >= LINGER)
                {
                    self.close_with(io::ErrorKind::TimedOut);
                    return;
                }
                if now.duration_since(self.last_send) >= KEEPALIVE {
                    self.need_ack = true;
                }
                self.send_ack(now, out);
            }
        }
    }

    /// Takes what fits of `data` (up to [`SEND_BUF`] waiting), and sends what it can.
    pub fn write(&mut self, data: &[u8], now: Instant, out: &mut Vec<Vec<u8>>) -> usize {
        let n = SEND_BUF.saturating_sub(self.send_buf.len()).min(data.len());
        self.send_buf.extend(&data[..n]);
        self.flush(now, out);
        n
    }

    pub fn can_write(&self) -> bool {
        self.send_buf.len() < SEND_BUF
    }

    /// Our side is done writing (shutdown or the writer dropped).
    pub fn finish(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        if !self.want_fin {
            self.want_fin = true;
            self.closing_since = Some(now);
            if self.state == State::SynSent {
                self.state = State::Closed;
            }
            self.flush(now, out);
        }
    }

    pub fn readable(&self) -> bool {
        !self.recv_buf.is_empty() || self.eof || self.error.is_some()
    }

    pub fn read(&mut self, bufs: &mut [IoSliceMut<'_>]) -> usize {
        let mut n = 0;
        for b in bufs.iter_mut() {
            let mut at = 0;
            while at < b.len() {
                let Some(front) = self.recv_buf.front() else {
                    break;
                };
                let src = &front[self.recv_off..];
                let take = src.len().min(b.len() - at);
                b[at..at + take].copy_from_slice(&src[..take]);
                at += take;
                self.recv_off += take;
                if self.recv_off == front.len() {
                    self.recv_buf.pop_front();
                    self.recv_off = 0;
                }
            }
            n += at;
            if self.recv_buf.is_empty() {
                break;
            }
        }
        self.recv_len -= n;
        // The peer may be waiting on the small window we last gave it: once a good part of
        // the buffer has been read since, say so. Reads come in small steps, so this is
        // measured against what we advertised, not against the window before this read.
        if self.recv_window() >= self.adv_wnd + RECV_BUF / 8 {
            self.need_ack = true;
        }
        n
    }

    /// Nobody reads any more: drop what's buffered, ack the rest as it comes.
    pub fn stop_reading(&mut self) {
        self.discard = true;
        self.recv_buf = VecDeque::new();
        self.recv_off = 0;
        self.recv_len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_of_one_byte_do_not_pile_up() {
        let mut n = Net::new(Duration::from_millis(1), 0);
        let first = n.b.ack_nr;
        for i in 1..=20_000u16 {
            let p = packet::Packet {
                kind: Kind::Data,
                h: packet::Header {
                    seq: first.wrapping_add(i),
                    ..Default::default()
                },
                payload: &[7],
                sack: None,
            };
            n.b.on_data(&p);
        }
        assert_eq!(n.b.recv_buf.len(), MAX_UNREAD);
        assert_eq!(n.b.recv_window(), 0);
        // Once read, more is taken.
        let mut buf = vec![0; 8192];
        assert_eq!(n.b.read(&mut [IoSliceMut::new(&mut buf)]), MAX_UNREAD);
        assert_eq!(n.b.recv_window(), RECV_BUF);
    }

    /// Two connections and a network between them that loses chosen packets and delays all
    /// by `delay`.
    struct Net {
        a: Conn,
        b: Conn,
        now: Instant,
        delay: Duration,
        /// Packets on the way: (arrival, to b?, bytes).
        wire: Vec<(Instant, bool, Vec<u8>)>,
        sent: usize,
        drop_every: usize,
        got: Vec<u8>,
        /// Bytes the reader takes each step, and nothing before this time.
        read_chunk: usize,
        read_from: Instant,
    }

    impl Net {
        fn new(delay: Duration, drop_every: usize) -> Self {
            let now = Instant::now();
            let mut out = Vec::new();
            let a = Conn::outgoing(100, DIAL_SYNS, now, &mut out);
            let syn = packet::parse(&out[0]).unwrap();
            let mut back = Vec::new();
            let b = Conn::incoming(&syn, now, &mut back);
            let mut n = Self {
                a,
                b,
                now,
                delay,
                wire: Vec::new(),
                sent: 0,
                drop_every,
                got: Vec::new(),
                read_chunk: 64 * 1024,
                read_from: now,
            };
            n.put(false, back);
            n
        }

        fn put(&mut self, to_b: bool, pkts: Vec<Vec<u8>>) {
            for p in pkts {
                self.sent += 1;
                if self.drop_every > 0 && self.sent.is_multiple_of(self.drop_every) {
                    continue;
                }
                self.wire.push((self.now + self.delay, to_b, p));
            }
        }

        fn step(&mut self, dt: Duration) {
            self.now += dt;
            let now = self.now;
            let (due, rest): (Vec<_>, Vec<_>) = self.wire.drain(..).partition(|(t, ..)| *t <= now);
            self.wire = rest;
            for (_, to_b, p) in due {
                let pkt = packet::parse(&p).unwrap();
                let mut out = Vec::new();
                if to_b {
                    self.b.on_packet(&pkt, now, &mut out);
                    self.b.send_ack(now, &mut out);
                    self.put(false, out);
                } else {
                    self.a.on_packet(&pkt, now, &mut out);
                    self.a.send_ack(now, &mut out);
                    self.put(true, out);
                }
            }
            let mut out = Vec::new();
            self.a.tick(now, &mut out);
            self.put(true, out);
            let mut out = Vec::new();
            self.b.tick(now, &mut out);
            self.put(false, out);
            if now >= self.read_from {
                let mut buf = vec![0u8; self.read_chunk];
                let n = self.b.read(&mut [IoSliceMut::new(&mut buf)]);
                self.got.extend_from_slice(&buf[..n]);
                let mut out = Vec::new();
                self.b.send_ack(now, &mut out);
                self.put(false, out);
            }
        }

        /// Sends `data` from a to b; returns the simulated time it took.
        fn transfer(&mut self, data: &[u8]) -> Duration {
            let start = self.now;
            let mut at = 0;
            while self.got.len() < data.len() {
                if at < data.len() {
                    let mut out = Vec::new();
                    at += self.a.write(&data[at..], self.now, &mut out);
                    self.put(true, out);
                }
                self.step(Duration::from_millis(1));
                assert!(
                    self.now.duration_since(start) < Duration::from_secs(600),
                    "stuck at {} of {}",
                    self.got.len(),
                    data.len()
                );
            }
            self.now.duration_since(start)
        }
    }

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    #[test]
    fn connects() {
        let mut n = Net::new(Duration::from_millis(20), 0);
        n.step(Duration::from_millis(25));
        assert_eq!(n.a.state, State::Connected);
        assert_eq!(n.b.state, State::Connected);
    }

    #[test]
    fn a_megabyte_arrives_whole() {
        let mut n = Net::new(Duration::from_millis(20), 0);
        let d = data(1024 * 1024);
        let took = n.transfer(&d);
        assert!(n.got == d);
        // No loss and no queue: slow start should get there in well under a second.
        assert!(took < Duration::from_secs(1), "{took:?}");
    }

    #[test]
    fn arrives_whole_with_one_packet_in_ten_lost() {
        let mut n = Net::new(Duration::from_millis(30), 10);
        let d = data(512 * 1024);
        n.transfer(&d);
        assert!(n.got == d);
    }

    #[test]
    fn a_full_window_reopens_with_small_reads() {
        // libutp sends nothing while our window is under a packet: once the reader frees
        // room, in however small steps, we must say so ourselves.
        let mut n = Net::new(Duration::from_millis(10), 0);
        n.read_from = n.now + Duration::from_secs(3600);
        let d = data(2 * RECV_BUF);
        let mut at = 0;
        for _ in 0..3000 {
            let mut out = Vec::new();
            at += n.a.write(&d[at..], n.now, &mut out);
            n.put(true, out);
            n.step(Duration::from_millis(1));
        }
        assert!(n.b.recv_window() < MSS, "window {}", n.b.recv_window());
        let mut out = Vec::new();
        n.b.need_ack = true;
        n.b.send_ack(n.now, &mut out);
        assert!(!n.b.need_ack);
        let mut buf = vec![0u8; 16 * 1024];
        let mut read = 0;
        while !n.b.need_ack {
            read += n.b.read(&mut [IoSliceMut::new(&mut buf)]);
            assert!(
                read <= RECV_BUF / 4,
                "no window update after {read} bytes read: wnd {} adv {} len {} ooo {}",
                n.b.recv_window(),
                n.b.adv_wnd,
                n.b.recv_len,
                n.b.ooo_bytes
            );
        }
        n.b.send_ack(n.now, &mut out);
        let p = packet::parse(&out[1]).unwrap();
        assert!(p.h.wnd as usize >= RECV_BUF / 8, "wnd {}", p.h.wnd);
    }

    #[test]
    fn fin_ends_the_reader() {
        let mut n = Net::new(Duration::from_millis(10), 0);
        let d = data(5000);
        n.transfer(&d);
        let mut out = Vec::new();
        let now = n.now;
        n.a.finish(now, &mut out);
        n.put(true, out);
        for _ in 0..100 {
            n.step(Duration::from_millis(1));
        }
        assert!(n.b.eof);
        assert_eq!(n.a.state, State::Closed);
    }

    #[test]
    fn a_dial_nobody_answers_times_out() {
        let mut now = Instant::now();
        let mut out = Vec::new();
        let mut a = Conn::outgoing(1, DIAL_SYNS, now, &mut out);
        for _ in 0..100 {
            now += Duration::from_millis(100);
            a.tick(now, &mut out);
        }
        assert_eq!(a.state, State::Closed);
        assert_eq!(a.error, Some(io::ErrorKind::TimedOut));
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn sack_names_the_packets_after_a_gap() {
        let now = Instant::now();
        let mut out = Vec::new();
        let a = Conn::outgoing(1, DIAL_SYNS, now, &mut out);
        let syn_bytes = out.remove(0);
        let syn = packet::parse(&syn_bytes).unwrap();
        let mut b = Conn::incoming(&syn, now, &mut out);
        let first = a.seq_nr;
        // b gets first+1 and first+3, not first.
        for s in [first.wrapping_add(1), first.wrapping_add(3)] {
            let mut p = Vec::new();
            let h = Header {
                conn_id: b.recv_id,
                seq: s,
                ..Default::default()
            };
            packet::write(&mut p, Kind::Data, &h, None, b"x");
            b.on_packet(&packet::parse(&p).unwrap(), now, &mut out);
        }
        let bits = b.sack().unwrap();
        assert_eq!(bits, vec![0b101, 0, 0, 0]);
    }
}
