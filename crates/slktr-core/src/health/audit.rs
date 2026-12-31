use crate::audio::packets::read_packets;
use crate::db::LibraryDb;
use crate::track_meta::path_cache_key;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use symphonia::core::dsp::{complex::Complex, fft::Fft};

const AUDIT_VERSION: i64 = 1;
const WINDOW: usize = 4096;
const BAND_HZ: usize = 500;
const MIN_CUTOFF_BAND: usize = 8_000 / BAND_HZ;
const MAX_CUTOFF_BAND: usize = 20_000 / BAND_HZ;
const MIN_WINDOWS: u64 = 3;
const SILENCE_AMPLITUDE: f32 = 0.0001;
const CANCELLED: &str = "Audio audit cancelled";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeepAuditOutcome {
    /// A consistent spectral drop. This may reflect the recording, mastering or encoding.
    PossibleBandwidthLimit {
        cutoff_hz: u32,
    },
    NoClearCutoff,
    Silent,
    InsufficientAudio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeepAuditResult {
    pub outcome: DeepAuditOutcome,
    pub cached: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Fingerprint {
    size: u64,
    modified_unix_ns: i128,
}

impl Fingerprint {
    fn read(path: &Path) -> std::io::Result<Option<Self>> {
        let metadata = fs::metadata(path)?;
        if !metadata.is_file() {
            return Err(std::io::Error::other("Audio path is not a file"));
        }
        Ok(metadata.modified().ok().map(|time| Self {
            size: metadata.len(),
            modified_unix_ns: match time.duration_since(UNIX_EPOCH) {
                Ok(elapsed) => elapsed.as_nanos() as i128,
                Err(error) => -(error.duration().as_nanos() as i128),
            },
        }))
    }
}

#[derive(Serialize, Deserialize)]
struct CachedAudit {
    path: String,
    fingerprint: Fingerprint,
    outcome: DeepAuditOutcome,
}

struct AuditRow {
    path: String,
    version: Option<i64>,
    json: Option<String>,
}

/// Audits a persisted audio track using source-rate PCM. Call this on a worker thread.
/// Cache entries are keyed by algorithm version, path, file size and modification time.
/// Cancellation and decode errors are returned separately from spectral outcomes.
pub fn audit_track(
    db: &LibraryDb,
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<DeepAuditResult, String> {
    if cancelled() {
        return Err(CANCELLED.into());
    }
    let key = path_cache_key(path);
    let mut row = db
        .conn
        .query_row(
            "SELECT path, deep_audit_version, deep_audit_json FROM tracks
             WHERE path_key = ?1 AND media_kind = 'audio'",
            [&key],
            |row| {
                Ok(AuditRow {
                    path: row.get(0)?,
                    version: row.get(1)?,
                    json: row.get(2)?,
                })
            },
        )
        .optional()
        .map_err(|error| error.to_string())?
        .ok_or("Audio track is not in the library")?;
    let path = Path::new(&row.path);
    let initial = Fingerprint::read(path);
    if cancelled() {
        return Err(CANCELLED.into());
    }
    if let Ok(Some(fingerprint)) = &initial
        && row.version == Some(AUDIT_VERSION)
        && let Some(json) = &row.json
        && let Ok(cached) = serde_json::from_str::<CachedAudit>(json)
        && cached.path == row.path
        && cached.fingerprint == *fingerprint
    {
        return Ok(DeepAuditResult {
            outcome: cached.outcome,
            cached: true,
        });
    }
    if row.version.is_some() || row.json.is_some() {
        write_cache(db, &key, &row, None)?;
        row.version = None;
        row.json = None;
    }
    let initial = initial.map_err(|error| error.to_string())?;
    let outcome = decode_audit(path, cancelled)?;
    if Fingerprint::read(path).map_err(|error| error.to_string())? != initial {
        return Err("Audio file changed during the audit".into());
    }
    if cancelled() {
        return Err(CANCELLED.into());
    }
    if let Some(fingerprint) = initial {
        let json = serde_json::to_string(&CachedAudit {
            path: row.path.clone(),
            fingerprint,
            outcome,
        })
        .map_err(|error| error.to_string())?;
        write_cache(db, &key, &row, Some(&json))?;
    }
    Ok(DeepAuditResult {
        outcome,
        cached: false,
    })
}

fn write_cache(
    db: &LibraryDb,
    key: &str,
    row: &AuditRow,
    json: Option<&str>,
) -> Result<(), String> {
    let changed = db
        .conn
        .execute(
            "UPDATE tracks SET deep_audit_version = ?1, deep_audit_json = ?2
             WHERE path_key = ?3 AND path = ?4 AND media_kind = 'audio'
               AND deep_audit_version IS ?5 AND deep_audit_json IS ?6",
            params![
                json.map(|_| AUDIT_VERSION),
                json,
                key,
                row.path,
                row.version,
                row.json
            ],
        )
        .map_err(|error| error.to_string())?;
    if changed == 0 {
        return Err("Library track changed during the audit".into());
    }
    Ok(())
}

fn decode_audit(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<DeepAuditOutcome, String> {
    let mut spectrum = None;
    let decoded = read_packets(path, cancelled, |rate, channels, samples, _| {
        if channels == 0 || rate == 0 || rate > 768_000 {
            return Err("Unsupported audio stream format".into());
        }
        let channels = usize::from(channels);
        let analysis = spectrum.get_or_insert_with(|| Spectrum::new(rate, channels));
        if analysis.rate != rate || analysis.channels != channels {
            return Err("Audio stream format changed during the audit".into());
        }
        analysis.push(samples, cancelled)
    });
    if cancelled() {
        return Err(CANCELLED.into());
    }
    decoded?;
    spectrum
        .map(|analysis| analysis.finish())
        .ok_or_else(|| "The track contains no decodable audio".into())
}

struct Spectrum {
    rate: u32,
    channels: usize,
    fft: Fft,
    pcm: Vec<f32>,
    window: Vec<f32>,
    bins: Vec<Complex>,
    bands: Vec<f64>,
    band_bins: Vec<usize>,
    sample_bands: Vec<usize>,
    votes: [u64; MAX_CUTOFF_BAND + 1],
    audible_windows: u64,
    has_signal: bool,
}

impl Spectrum {
    fn new(rate: u32, channels: usize) -> Self {
        // Each window contributes the power of each channel separately, so stereo content
        // that cancels when summed to mono still contributes evidence.
        let band_count = (rate as usize).div_ceil(2 * BAND_HZ);
        let mut band_bins = vec![0; band_count];
        let sample_bands = (1..WINDOW / 2)
            .map(|bin| {
                let index = bin * rate as usize / (WINDOW * BAND_HZ);
                band_bins[index] += 1;
                index
            })
            .collect();
        Self {
            rate,
            channels,
            fft: Fft::new(WINDOW),
            pcm: Vec::with_capacity(WINDOW * channels),
            window: (0..WINDOW)
                .map(|index| {
                    0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / WINDOW as f32).cos()
                })
                .collect(),
            bins: vec![Complex::default(); WINDOW],
            bands: vec![0.0; band_count],
            band_bins,
            sample_bands,
            votes: [0; MAX_CUTOFF_BAND + 1],
            audible_windows: 0,
            has_signal: false,
        }
    }

    fn push(&mut self, mut samples: &[f32], cancelled: &dyn Fn() -> bool) -> Result<(), String> {
        let window_samples = WINDOW * self.channels;
        while !samples.is_empty() {
            let take = samples.len().min(window_samples - self.pcm.len());
            let (part, rest) = samples.split_at(take);
            if part.iter().any(|sample| !sample.is_finite()) {
                return Err("Audio stream contains non-finite samples".into());
            }
            self.has_signal |= part.iter().any(|sample| sample.abs() >= SILENCE_AMPLITUDE);
            self.pcm.extend_from_slice(part);
            samples = rest;
            if self.pcm.len() == window_samples {
                if cancelled() {
                    return Err(CANCELLED.into());
                }
                self.measure();
                self.pcm.clear();
            }
        }
        Ok(())
    }

    fn measure(&mut self) {
        let energy: f64 = self
            .pcm
            .iter()
            .map(|sample| f64::from(*sample).powi(2))
            .sum();
        if energy < self.pcm.len() as f64 * f64::from(SILENCE_AMPLITUDE).powi(2) {
            return;
        }
        self.audible_windows += 1;
        if self.bands.len() < MIN_CUTOFF_BAND + 2 {
            return;
        }
        self.bands.fill(0.0);
        for channel in 0..self.channels {
            let samples = self.pcm[channel..].iter().step_by(self.channels);
            for ((bin, sample), gain) in self.bins.iter_mut().zip(samples).zip(&self.window) {
                *bin = Complex::new(sample.clamp(-16.0, 16.0) * gain, 0.0);
            }
            self.fft.fft_inplace(&mut self.bins);
            for (bin, &band) in self.bins[1..WINDOW / 2].iter().zip(&self.sample_bands) {
                self.bands[band] += f64::from(bin.re).powi(2) + f64::from(bin.im).powi(2);
            }
        }
        for (power, &count) in self.bands.iter_mut().zip(&self.band_bins) {
            *power /= count.max(1) as f64;
        }
        let peak = self.bands.iter().copied().fold(0.0, f64::max);
        let mut upper_peak: f64 = 0.0;
        for band in (MIN_CUTOFF_BAND..self.bands.len()).rev() {
            upper_peak = upper_peak.max(self.bands[band]);
            if band > MAX_CUTOFF_BAND || (band + 2) * BAND_HZ > self.rate as usize / 2 {
                continue;
            }
            let below = self.bands[band - 1].min(self.bands[band - 2]);
            // Require energy in two adjacent bands below the drop, then at least 30 dB
            // less power throughout the upper bands. This avoids treating a lone tone
            // or a gradual decline as evidence of a sharp cutoff.
            if below > peak * 1.0e-5 && upper_peak < below * 1.0e-3 {
                self.votes[band] += 1;
                break;
            }
        }
    }

    fn finish(self) -> DeepAuditOutcome {
        if !self.has_signal {
            return DeepAuditOutcome::Silent;
        }
        if self.audible_windows < MIN_WINDOWS || self.bands.len() < MIN_CUTOFF_BAND + 2 {
            return DeepAuditOutcome::InsufficientAudio;
        }
        let best = (MIN_CUTOFF_BAND..=MAX_CUTOFF_BAND).max_by_key(|&band| self.votes[band]);
        if let Some(band) = best {
            let near = self.votes[band - 1]
                + self.votes[band]
                + self.votes.get(band + 1).copied().unwrap_or(0);
            if near >= self.audible_windows - self.audible_windows / 4 {
                return DeepAuditOutcome::PossibleBandwidthLimit {
                    cutoff_hz: (band * BAND_HZ) as u32,
                };
            }
        }
        DeepAuditOutcome::NoClearCutoff
    }
}
