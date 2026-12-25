//! Timecode record formats: carrier frequency and bit sequence for each supported control record.
//!
//! Every bit sequence comes from a maximal-length linear feedback shift register (LFSR), so any
//! `bits` consecutive bits identify one position on the record. The published Serato, Traktor Mk1
//! and MixVibes parameters are written here with tap bit 0 set, which [`step_forward`] needs.

/// Identifies a control record or CD. This is the value that settings and IPC store.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TimecodeId {
    #[default]
    SeratoVinylA,
    SeratoVinylB,
    SeratoCd,
    TraktorVinylA,
    TraktorVinylB,
    /// Carrier frequency of the Mk2 record with a stand-in 23-bit sequence.
    ///
    /// Real Mk2 pressings use a longer, offset-modulated code that this model cannot describe, so
    /// absolute positions work only with signals generated from this format.
    TraktorMk2,
    MixvibesVinyl,
}

impl TimecodeId {
    pub const ALL: &'static [TimecodeId] = &[
        Self::SeratoVinylA,
        Self::SeratoVinylB,
        Self::SeratoCd,
        Self::TraktorVinylA,
        Self::TraktorVinylB,
        Self::TraktorMk2,
        Self::MixvibesVinyl,
    ];

    pub const fn format(self) -> TimecodeFormat {
        let (name, carrier_hz, bits, seed, taps, length) = match self {
            Self::SeratoVinylA => (
                "Serato Vinyl Side A",
                1_000.0,
                20,
                0x59017,
                0x361e5,
                712_000,
            ),
            Self::SeratoVinylB => (
                "Serato Vinyl Side B",
                1_000.0,
                20,
                0x8f3c6,
                0x4f0d9,
                922_000,
            ),
            Self::SeratoCd => ("Serato CD", 1_000.0, 20, 0xd8b40, 0x34d55, 950_000),
            // Both Mk1 sides use one polynomial. Side B starts 6,223,274 steps after side A, so
            // the two sides never share a position code.
            Self::TraktorVinylA => (
                "Traktor Vinyl Side A",
                2_000.0,
                23,
                0x13_4503,
                0x04_1041,
                1_500_000,
            ),
            Self::TraktorVinylB => (
                "Traktor Vinyl Side B",
                2_000.0,
                23,
                0x32_066c,
                0x04_1041,
                2_110_000,
            ),
            Self::TraktorMk2 => (
                "Traktor Vinyl Mk2",
                2_500.0,
                23,
                0x05_a3c1,
                0x67_8c11,
                1_800_000,
            ),
            Self::MixvibesVinyl => ("MixVibes Vinyl", 1_300.0, 20, 0x22c90, 0x00009, 950_000),
        };
        TimecodeFormat {
            id: self,
            name,
            carrier_hz,
            bits,
            seed,
            taps,
            length,
        }
    }
}

/// Everything the decoder needs to know about one timecode sequence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimecodeFormat {
    pub id: TimecodeId,
    pub name: &'static str,
    /// Carrier frequency at nominal speed. One carrier cycle holds one bit.
    pub carrier_hz: f32,
    /// Width of the shift register.
    pub bits: u8,
    /// Register contents at position 0.
    pub seed: u32,
    /// Feedback mask. Bit 0 is always set, which makes every step reversible.
    pub taps: u32,
    /// Number of positions on the record.
    pub length: u32,
}

impl TimecodeFormat {
    /// Playing time at nominal speed.
    pub const fn duration_seconds(&self) -> f64 {
        self.length as f64 / self.carrier_hz as f64
    }
}

/// Feedback bit for `word`: the parity of the tapped bits.
#[inline]
pub const fn lfsr_bit(word: u32, taps: u32) -> u32 {
    (word & taps).count_ones() & 1
}

/// Moves the register one bit towards the end of the record. `bits` must be in `1..=31`.
#[inline]
pub const fn step_forward(word: u32, bits: u8, taps: u32) -> u32 {
    let mask = (1u32 << bits) - 1;
    let b = lfsr_bit(word, taps);
    ((word >> 1) | (b << (bits - 1))) & mask
}
