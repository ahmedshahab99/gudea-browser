//! Connection preface, SETTINGS negotiation and flow-control bookkeeping.
//!
//! **Status: Implemented and tested.**
//!
//! All functions here are pure data transformations: they never touch a
//! socket. [`client_preface`] returns the fixed 24-byte RFC 9113 §3.4 byte
//! string; [`encode_settings`], [`settings_ack`] and
//! [`crate::h2::frame::ping_ack`] build frames; [`PeerSettings`] applies the
//! peer's values with protocol caps; [`WindowState`] tracks a 31-bit
//! flow-control window.

use super::frame::{Frame, FrameType};
use super::{
    H2Error, CLIENT_PREFACE, DEFAULT_INITIAL_WINDOW_SIZE, DEFAULT_MAX_FRAME_SIZE,
    MAX_INITIAL_WINDOW_SIZE, MAX_MAX_FRAME_SIZE, MIN_MAX_FRAME_SIZE,
};

/// SETTINGS parameter identifiers (RFC 9113 §6.5.2).
pub mod setting_id {
    pub const HEADER_TABLE_SIZE: u16 = 0x1;
    pub const ENABLE_PUSH: u16 = 0x2;
    pub const MAX_CONCURRENT_STREAMS: u16 = 0x3;
    pub const INITIAL_WINDOW_SIZE: u16 = 0x4;
    pub const MAX_FRAME_SIZE: u16 = 0x5;
    pub const MAX_HEADER_LIST_SIZE: u16 = 0x6;
}

/// Error codes used by RST_STREAM and GOAWAY (RFC 9113 §7).
pub mod error_code {
    pub const NO_ERROR: u32 = 0;
    pub const PROTOCOL_ERROR: u32 = 1;
    pub const INTERNAL_ERROR: u32 = 2;
    pub const FLOW_CONTROL_ERROR: u32 = 3;
    pub const SETTINGS_TIMEOUT: u32 = 4;
    pub const STREAM_CLOSED: u32 = 5;
    pub const FRAME_SIZE_ERROR: u32 = 6;
    pub const REFUSED_STREAM: u32 = 7;
    pub const CANCEL: u32 = 8;
    pub const COMPRESSION_ERROR: u32 = 9;
    pub const CONNECT_ERROR: u32 = 10;
    pub const ENHANCE_YOUR_CALM: u32 = 11;
    pub const INADEQUATE_SECURITY: u32 = 12;
    pub const HTTP_1_1_REQUIRED: u32 = 13;
}

/// One SETTINGS parameter, as a typed name/value pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// `SETTINGS_HEADER_TABLE_SIZE` (0x1). Recorded but not used: the HPACK
    /// dynamic table is a non-goal.
    HeaderTableSize(u32),
    /// `SETTINGS_ENABLE_PUSH` (0x2). Any non-zero value decodes as `true`;
    /// this implementation never opens pushed streams.
    EnablePush(bool),
    /// `SETTINGS_MAX_CONCURRENT_STREAMS` (0x3).
    MaxConcurrentStreams(u32),
    /// `SETTINGS_INITIAL_WINDOW_SIZE` (0x4), capped at 2^31-1.
    InitialWindowSize(u32),
    /// `SETTINGS_MAX_FRAME_SIZE` (0x5), capped to 16_384..=16_777_215.
    MaxFrameSize(u32),
    /// `SETTINGS_MAX_HEADER_LIST_SIZE` (0x6).
    MaxHeaderListSize(u32),
    /// An unknown identifier. RFC 9113 §6.5.2 requires these to be ignored.
    Unknown { id: u16, value: u32 },
}

impl Setting {
    /// The 2-byte identifier.
    pub fn id(&self) -> u16 {
        match self {
            Setting::HeaderTableSize(_) => setting_id::HEADER_TABLE_SIZE,
            Setting::EnablePush(_) => setting_id::ENABLE_PUSH,
            Setting::MaxConcurrentStreams(_) => setting_id::MAX_CONCURRENT_STREAMS,
            Setting::InitialWindowSize(_) => setting_id::INITIAL_WINDOW_SIZE,
            Setting::MaxFrameSize(_) => setting_id::MAX_FRAME_SIZE,
            Setting::MaxHeaderListSize(_) => setting_id::MAX_HEADER_LIST_SIZE,
            Setting::Unknown { id, .. } => *id,
        }
    }

    /// The 4-byte value.
    pub fn value(&self) -> u32 {
        match self {
            Setting::HeaderTableSize(v)
            | Setting::MaxConcurrentStreams(v)
            | Setting::InitialWindowSize(v)
            | Setting::MaxFrameSize(v)
            | Setting::MaxHeaderListSize(v) => *v,
            Setting::EnablePush(on) => u32::from(*on),
            Setting::Unknown { value, .. } => *value,
        }
    }

    /// Encode as the 6-byte `Identifier (16) + Value (32)` entry.
    pub fn encode(&self) -> [u8; 6] {
        let mut out = [0u8; 6];
        out[..2].copy_from_slice(&self.id().to_be_bytes());
        out[2..].copy_from_slice(&self.value().to_be_bytes());
        out
    }

    /// Decode exactly one 6-byte entry.
    pub fn decode(bytes: &[u8]) -> Result<Self, H2Error> {
        if bytes.len() != 6 {
            return Err(H2Error::InvalidSettingsLength(bytes.len()));
        }
        let id = u16::from_be_bytes([bytes[0], bytes[1]]);
        let value = u32::from_be_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
        Ok(match id {
            setting_id::HEADER_TABLE_SIZE => Setting::HeaderTableSize(value),
            setting_id::ENABLE_PUSH => Setting::EnablePush(value != 0),
            setting_id::MAX_CONCURRENT_STREAMS => Setting::MaxConcurrentStreams(value),
            setting_id::INITIAL_WINDOW_SIZE => Setting::InitialWindowSize(value),
            setting_id::MAX_FRAME_SIZE => Setting::MaxFrameSize(value),
            setting_id::MAX_HEADER_LIST_SIZE => Setting::MaxHeaderListSize(value),
            _ => Setting::Unknown { id, value },
        })
    }
}

/// The fixed client connection preface (a `&'static [u8; 24]`).
pub fn client_preface() -> &'static [u8; 24] {
    CLIENT_PREFACE
}

/// The preface followed by an initial SETTINGS frame, ready to write.
pub fn client_preface_with_settings(entries: &[Setting]) -> Result<Vec<u8>, H2Error> {
    let mut out = Vec::with_capacity(CLIENT_PREFACE.len() + 9 + entries.len() * 6);
    out.extend_from_slice(CLIENT_PREFACE);
    out.extend_from_slice(&encode_settings(entries).encode()?);
    Ok(out)
}

/// Build a non-ACK SETTINGS frame from typed entries.
pub fn encode_settings(entries: &[Setting]) -> Frame {
    Frame::Settings {
        entries: entries.to_vec(),
    }
}

/// Build a SETTINGS acknowledgement (flag `ACK`, empty payload).
pub fn settings_ack() -> Frame {
    Frame::SettingsAck
}

/// The peer's advertised limits after applying a SETTINGS frame.
///
/// Defaults match RFC 9113 §6.5.2. Values that are out of protocol range
/// (frame size outside 16_384..=16_777_215, window above 2^31-1) are
/// rejected with [`H2Error::InvalidSettingValue`] rather than silently
/// trusted; legal values are therefore already capped at these ceilings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSettings {
    header_table_size: u32,
    enable_push: bool,
    max_concurrent_streams: Option<u32>,
    initial_window_size: u32,
    max_frame_size: u32,
    max_header_list_size: u32,
}

impl Default for PeerSettings {
    fn default() -> Self {
        PeerSettings {
            header_table_size: 0,
            enable_push: true,
            max_concurrent_streams: None,
            initial_window_size: DEFAULT_INITIAL_WINDOW_SIZE,
            max_frame_size: DEFAULT_MAX_FRAME_SIZE,
            max_header_list_size: u32::MAX,
        }
    }
}

impl PeerSettings {
    /// Create settings with RFC defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply a list of decoded SETTINGS entries in order. Later duplicates
    /// win, exactly as RFC 9113 §6.5.2 prescribes. Unknown identifiers are
    /// ignored (but are still visible in the decoded frame).
    pub fn apply(&mut self, entries: &[Setting]) -> Result<(), H2Error> {
        for entry in entries {
            match *entry {
                Setting::HeaderTableSize(v) => self.header_table_size = v,
                Setting::EnablePush(on) => self.enable_push = on,
                Setting::MaxConcurrentStreams(v) => self.max_concurrent_streams = Some(v),
                Setting::InitialWindowSize(v) => {
                    if v > MAX_INITIAL_WINDOW_SIZE {
                        return Err(H2Error::InvalidSettingValue {
                            id: setting_id::INITIAL_WINDOW_SIZE,
                            value: v,
                        });
                    }
                    self.initial_window_size = v;
                }
                Setting::MaxFrameSize(v) => {
                    if !(MIN_MAX_FRAME_SIZE..=MAX_MAX_FRAME_SIZE).contains(&v) {
                        return Err(H2Error::InvalidSettingValue {
                            id: setting_id::MAX_FRAME_SIZE,
                            value: v,
                        });
                    }
                    self.max_frame_size = v;
                }
                Setting::MaxHeaderListSize(v) => self.max_header_list_size = v,
                Setting::Unknown { .. } => {}
            }
        }
        Ok(())
    }

    /// Apply entries if `frame` is a non-ACK SETTINGS frame; otherwise no-op.
    pub fn apply_frame(&mut self, frame: &Frame) -> Result<(), H2Error> {
        if let Frame::Settings { entries } = frame {
            self.apply(entries)
        } else {
            Ok(())
        }
    }

    pub fn header_table_size(&self) -> u32 {
        self.header_table_size
    }

    pub fn enable_push(&self) -> bool {
        self.enable_push
    }

    pub fn max_concurrent_streams(&self) -> Option<u32> {
        self.max_concurrent_streams
    }

    pub fn initial_window_size(&self) -> u32 {
        self.initial_window_size
    }

    pub fn max_frame_size(&self) -> u32 {
        self.max_frame_size
    }

    pub fn max_header_list_size(&self) -> u32 {
        self.max_header_list_size
    }

    /// The frame-size limit actually used when encoding outbound frames.
    /// It can never exceed the protocol ceiling.
    pub fn effective_send_frame_size(&self) -> u32 {
        self.max_frame_size.min(MAX_MAX_FRAME_SIZE)
    }
}

/// A 31-bit flow-control window, tracked as pure data.
///
/// `available` is signed so an overrun can be detected exactly instead of
/// wrapping. `initial` is the size we restore to when a WINDOW_UPDATE is
/// emitted (or the value learned from `SETTINGS_INITIAL_WINDOW_SIZE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowState {
    initial: u32,
    available: i64,
}

impl WindowState {
    /// Create a window with the given maximum size, capped at 2^31-1.
    pub fn new(initial: u32) -> Self {
        let initial = initial.min(MAX_INITIAL_WINDOW_SIZE);
        WindowState {
            initial,
            available: i64::from(initial),
        }
    }

    /// The configured maximum window size.
    pub fn initial(&self) -> u32 {
        self.initial
    }

    /// Currently unused bytes, possibly negative after a violation.
    pub fn available(&self) -> i64 {
        self.available
    }

    /// Account for `n` bytes we send. Fails without mutating if the window
    /// would be overrun.
    pub fn consume(&mut self, n: u32) -> Result<(), H2Error> {
        self.can_consume(n)?;
        self.available -= i64::from(n);
        Ok(())
    }

    /// Check whether `n` bytes may be sent, without mutating.
    pub fn can_consume(&self, n: u32) -> Result<(), H2Error> {
        if i64::from(n) > self.available {
            Err(H2Error::FlowControlViolation {
                available: self.available,
                requested: n,
            })
        } else {
            Ok(())
        }
    }

    /// Account for `n` bytes of incoming DATA (the peer consumed *our*
    /// advertised receive window).
    pub fn on_data_received(&mut self, n: u32) -> Result<(), H2Error> {
        self.consume(n)
    }

    /// Apply a WINDOW_UPDATE increment. A zero increment or one that pushes
    /// the window past 2^31-1 is a typed error.
    pub fn on_window_update(&mut self, increment: u32) -> Result<(), H2Error> {
        if increment == 0 {
            return Err(H2Error::ZeroWindowUpdateIncrement);
        }
        if increment > MAX_INITIAL_WINDOW_SIZE {
            return Err(H2Error::WindowUpdateOverflow);
        }
        let next = self.available + i64::from(increment);
        if next > i64::from(MAX_INITIAL_WINDOW_SIZE) {
            return Err(H2Error::WindowUpdateOverflow);
        }
        self.available = next;
        Ok(())
    }

    /// Handle a peer's `SETTINGS_INITIAL_WINDOW_SIZE` change: only the
    /// difference is applied to the currently available window
    /// (RFC 9113 §6.9.2).
    pub fn apply_initial_window_change(&mut self, new_initial: u32) -> Result<(), H2Error> {
        if new_initial > MAX_INITIAL_WINDOW_SIZE {
            return Err(H2Error::InvalidSettingValue {
                id: setting_id::INITIAL_WINDOW_SIZE,
                value: new_initial,
            });
        }
        let delta = i64::from(new_initial) - i64::from(self.initial);
        let next = self.available + delta;
        if next < 0 || next > i64::from(MAX_INITIAL_WINDOW_SIZE) {
            return Err(H2Error::FlowControlViolation {
                available: self.available,
                requested: new_initial,
            });
        }
        self.initial = new_initial;
        self.available = next;
        Ok(())
    }

    /// If the window has fallen to at most half of its maximum, return the
    /// increment that restores it and reset the local accounting. This is
    /// the value to put in an outbound WINDOW_UPDATE frame.
    pub fn maybe_send_update(&mut self) -> Option<u32> {
        if self.initial == 0 || self.available >= i64::from(self.initial) {
            return None;
        }
        if self.available > i64::from(self.initial) / 2 {
            return None;
        }
        let increment = i64::from(self.initial) - self.available;
        self.available = i64::from(self.initial);
        Some(increment as u32)
    }
}

// Keep the frame-type module referenced: SETTINGS frames are the only ones
// whose ACK bit is part of the settings negotiation state.
const _: u8 = FrameType::Settings.as_u8();
