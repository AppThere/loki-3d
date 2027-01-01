//! Pointer input as the front ends send it: packed samples, many per call, so a 240 Hz pen costs one call a frame.
//!
//! Each sample is [`SAMPLE_BYTES`] bytes, little-endian, in this order:
//!
//! | offset | type | field |
//! |---|---|---|
//! | 0 | u32 | pointer id |
//! | 4 | u8 | device: 0 mouse, 1 touch, 2 pen, 3 eraser |
//! | 5 | u8 | phase: 0 hover, 1 down, 2 move, 3 up, 4 cancel, 5 scroll |
//! | 6 | u16 | flags: shift 1, ctrl 2, alt 4, meta 8, predicted 16, coalesced 32 |
//! | 8 | f32 | x, in the view's pixels from its left edge |
//! | 12 | f32 | y, in the view's pixels from its top edge |
//! | 16 | f32 | pressure, 0 to 1 (1 for a mouse button) |
//! | 20 | f32 | tilt x, degrees the pen leans right (−90 to 90) |
//! | 24 | f32 | tilt y, degrees the pen leans toward the bottom of the view |
//! | 28 | f32 | roll, degrees around the pen's own axis |
//! | 32 | f32 | hover distance, 0 to 1, or −1 when unknown |
//! | 36 | u32 | buttons: primary 1, secondary 2, middle 4, pen barrel 8 |
//! | 40 | u64 | time in nanoseconds, from any clock that only goes forward |
//! | 48 | f32 | scroll x, in notches |
//! | 52 | f32 | scroll y, in notches; positive scrolls down |

/// The size of one packed sample.
pub const SAMPLE_BYTES: usize = 56;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Mouse,
    Touch,
    Pen,
    Eraser,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Hover,
    Down,
    Move,
    Up,
    Cancel,
    Scroll,
}

pub const SHIFT: u16 = 1;
pub const CTRL: u16 = 2;
pub const ALT: u16 = 4;
pub const META: u16 = 8;
pub const PREDICTED: u16 = 16;
pub const COALESCED: u16 = 32;

pub const PRIMARY: u32 = 1;
pub const SECONDARY: u32 = 2;
pub const MIDDLE: u32 = 4;
pub const BARREL: u32 = 8;

/// One pointer reading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputSample {
    pub pointer: u32,
    pub device: Device,
    pub phase: Phase,
    pub flags: u16,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub roll: f32,
    pub hover: f32,
    pub buttons: u32,
    pub time_ns: u64,
    pub scroll_x: f32,
    pub scroll_y: f32,
}

impl InputSample {
    /// A sample with every reading at rest, for building one field by field.
    pub fn new(pointer: u32, device: Device, phase: Phase, x: f32, y: f32) -> Self {
        Self {
            pointer,
            device,
            phase,
            flags: 0,
            x,
            y,
            pressure: 0.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            roll: 0.0,
            hover: -1.0,
            buttons: 0,
            time_ns: 0,
            scroll_x: 0.0,
            scroll_y: 0.0,
        }
    }

    /// The sample packed as the front ends send it.
    pub fn to_bytes(&self) -> [u8; SAMPLE_BYTES] {
        let mut b = [0u8; SAMPLE_BYTES];
        b[0..4].copy_from_slice(&self.pointer.to_le_bytes());
        b[4] = match self.device {
            Device::Mouse => 0,
            Device::Touch => 1,
            Device::Pen => 2,
            Device::Eraser => 3,
        };
        b[5] = match self.phase {
            Phase::Hover => 0,
            Phase::Down => 1,
            Phase::Move => 2,
            Phase::Up => 3,
            Phase::Cancel => 4,
            Phase::Scroll => 5,
        };
        b[6..8].copy_from_slice(&self.flags.to_le_bytes());
        for (at, v) in [(8, self.x), (12, self.y), (16, self.pressure), (20, self.tilt_x), (24, self.tilt_y), (28, self.roll), (32, self.hover)] {
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        b[36..40].copy_from_slice(&self.buttons.to_le_bytes());
        b[40..48].copy_from_slice(&self.time_ns.to_le_bytes());
        b[48..52].copy_from_slice(&self.scroll_x.to_le_bytes());
        b[52..56].copy_from_slice(&self.scroll_y.to_le_bytes());
        b
    }

    /// Reads one packed sample. Unknown devices or phases, and readings that aren't finite numbers, are refused.
    pub fn from_bytes(b: &[u8; SAMPLE_BYTES]) -> Result<Self, String> {
        let u32_at = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let f32_at = |at: usize| f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let device = match b[4] {
            0 => Device::Mouse,
            1 => Device::Touch,
            2 => Device::Pen,
            3 => Device::Eraser,
            n => return Err(format!("input device {n} isn't one the view knows")),
        };
        let phase = match b[5] {
            0 => Phase::Hover,
            1 => Phase::Down,
            2 => Phase::Move,
            3 => Phase::Up,
            4 => Phase::Cancel,
            5 => Phase::Scroll,
            n => return Err(format!("input phase {n} isn't one the view knows")),
        };
        let sample = Self {
            pointer: u32_at(0),
            device,
            phase,
            flags: u16::from_le_bytes([b[6], b[7]]),
            x: f32_at(8),
            y: f32_at(12),
            pressure: f32_at(16),
            tilt_x: f32_at(20),
            tilt_y: f32_at(24),
            roll: f32_at(28),
            hover: f32_at(32),
            buttons: u32_at(36),
            time_ns: u64::from_le_bytes([b[40], b[41], b[42], b[43], b[44], b[45], b[46], b[47]]),
            scroll_x: f32_at(48),
            scroll_y: f32_at(52),
        };
        let readings =
            [sample.x, sample.y, sample.pressure, sample.tilt_x, sample.tilt_y, sample.roll, sample.hover, sample.scroll_x, sample.scroll_y];
        if readings.iter().any(|v| !v.is_finite()) {
            return Err("an input sample held a reading that isn't a number".to_owned());
        }
        Ok(sample)
    }

    /// Reads a run of packed samples.
    pub fn parse_all(bytes: &[u8]) -> Result<Vec<Self>, String> {
        let (samples, rest) = bytes.as_chunks::<SAMPLE_BYTES>();
        if !rest.is_empty() {
            return Err(format!("input must come in whole samples of {SAMPLE_BYTES} bytes; {} bytes were left over", rest.len()));
        }
        samples.iter().map(Self::from_bytes).collect()
    }
}
