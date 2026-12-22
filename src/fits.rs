/// Minimal FITS writer for 1D spectra stored as 3D image HDUs (NAXIS1=N, NAXIS2=1, NAXIS3=1).
/// BITPIX=-32 (IEEE 754 single-precision float, big-endian).
/// Compliant with FITS standard (NOST 100-2.0) and WCS Paper III for spectral axes.
const BLOCK_SIZE: usize = 2880;
const RECORD_SIZE: usize = 80;

pub struct SpectrumMeta<'a> {
    pub frequencies: &'a [f64],
    pub amplitudes: &'a [f64],
    pub telescope_id: &'a str,
    pub coordinate_system: &'a str,
    pub target_x: f64,
    pub target_y: f64,
    pub integration_time_secs: f64,
    /// FITS ISO-8601 time: `YYYY-MM-DDThh:mm:ss`, implicitly UTC. The
    /// standard allows no timezone offset — astropy rejects e.g. `+00:00`.
    pub start_time: &'a str,
    /// When the file is written, in the same form as `start_time`.
    pub written: &'a str,
    pub vlsr_correction_mps: Option<f64>,
    pub azimuth_deg: Option<f64>,
    pub elevation_deg: Option<f64>,
    /// Further keywords, `BUNIT` and the observation's settings among them.
    pub keywords: &'a [Keyword],
    /// Processing applied to the data, one `HISTORY` entry each.
    pub history: &'a [String],
    /// Notes for the reader, one `COMMENT` entry each.
    pub comments: &'a [String],
}

/// The value of a header keyword.
#[derive(Debug, Clone, PartialEq)]
pub enum KeywordValue {
    Text(String),
    Float(f64),
    Logical(bool),
}

/// One `KEY = value / comment` card. The comment has to fit in what is left
/// of the 80-character card after the key and the 20-character value field:
/// 47 characters.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyword {
    pub key: &'static str,
    pub value: KeywordValue,
    pub comment: &'static str,
}

impl Keyword {
    pub fn text(key: &'static str, value: &str, comment: &'static str) -> Self {
        Self {
            key,
            value: KeywordValue::Text(value.to_string()),
            comment,
        }
    }

    pub fn float(key: &'static str, value: f64, comment: &'static str) -> Self {
        Self {
            key,
            value: KeywordValue::Float(value),
            comment,
        }
    }

    pub fn logical(key: &'static str, value: bool, comment: &'static str) -> Self {
        Self {
            key,
            value: KeywordValue::Logical(value),
            comment,
        }
    }

    fn card(&self) -> [u8; 80] {
        match &self.value {
            KeywordValue::Text(v) => card_str(self.key, v, self.comment),
            KeywordValue::Float(v) => card_float(self.key, *v, self.comment),
            KeywordValue::Logical(v) => card_logical(self.key, *v, self.comment),
        }
    }
}

fn card_logical(key: &str, val: bool, comment: &str) -> [u8; 80] {
    card_raw(
        key,
        &format!("{:>20}", if val { "T" } else { "F" }),
        comment,
    )
}

fn card_int(key: &str, val: i64, comment: &str) -> [u8; 80] {
    card_raw(key, &format!("{:>20}", val), comment)
}

fn card_float(key: &str, val: f64, comment: &str) -> [u8; 80] {
    // FITS scientific notation: right-justified, exponent with explicit sign and 2+ digits
    let s = format!("{:.8E}", val);
    let fits_val = if let Some(e) = s.find('E') {
        let mantissa = &s[..e];
        let exp: i32 = s[e + 1..].parse().unwrap_or(0);
        format!("{}E{:+03}", mantissa, exp)
    } else {
        s
    };
    card_raw(key, &format!("{:>20}", fits_val), comment)
}

fn card_str(key: &str, val: &str, comment: &str) -> [u8; 80] {
    // String values: enclosed in single quotes, padded to at least 8 chars
    // inside, with a quote in the value written twice.
    let padded = format!("'{:<8}'", val.replace('\'', "''"));
    card_raw(key, &padded, comment)
}

/// `COMMENT` or `HISTORY` cards: free text in columns 9-80, so a long entry
/// is wrapped over several cards at word boundaries.
fn cards_commentary(key: &str, text: &str) -> Vec<[u8; 80]> {
    const WIDTH: usize = RECORD_SIZE - 8;
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > WIDTH {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        // A word longer than a card is split wherever it has to be.
        while line.len() > WIDTH {
            let rest = line.split_off(WIDTH);
            lines.push(std::mem::replace(&mut line, rest));
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
        .iter()
        .map(|line| {
            let mut record = [b' '; RECORD_SIZE];
            let card = format!("{key:<8}{line}");
            record[..card.len()].copy_from_slice(card.as_bytes());
            record
        })
        .collect()
}

fn card_raw(key: &str, value: &str, comment: &str) -> [u8; 80] {
    let line = if comment.is_empty() {
        format!("{:<8}= {}", key, value)
    } else {
        format!("{:<8}= {} / {}", key, value, comment)
    };
    debug_assert!(line.len() <= RECORD_SIZE, "FITS card too long: {line}");
    let mut record = [b' '; RECORD_SIZE];
    let bytes = line.as_bytes();
    let len = bytes.len().min(RECORD_SIZE);
    record[..len].copy_from_slice(&bytes[..len]);
    record
}

fn card_end() -> [u8; 80] {
    let mut record = [b' '; RECORD_SIZE];
    record[..3].copy_from_slice(b"END");
    record
}

// The FITS standard requires header blocks padded with ASCII spaces and
// data blocks padded with zeros (astropy warns on null-padded headers).
fn pad_to_block(data: &mut Vec<u8>, fill: u8) {
    let rem = data.len() % BLOCK_SIZE;
    if rem != 0 {
        data.resize(data.len() + (BLOCK_SIZE - rem), fill);
    }
}

/// Write a FITS file containing a 1D spectrum as a 3D image HDU (1,1,N).
pub fn write_spectrum_fits(meta: &SpectrumMeta) -> Vec<u8> {
    let nchans = meta.amplitudes.len();

    // Derive frequency axis WCS from the actual frequency array
    let crval1 = meta.frequencies.first().copied().unwrap_or(0.0);
    let cdelt1 = if nchans > 1 {
        (meta.frequencies[nchans - 1] - meta.frequencies[0]) / (nchans as f64 - 1.0)
    } else {
        1.0
    };

    // Map coordinate system to FITS CTYPE axis names
    let (ctype2, ctype3) = match meta.coordinate_system.to_lowercase().as_str() {
        "galactic" => ("GLON", "GLAT"),
        "equatorial" => ("RA", "DEC"),
        _ => ("CLON", "CLAT"),
    };

    let mut header = vec![
        card_logical("SIMPLE", true, "file conforms to FITS standard"),
        card_int("BITPIX", -32, "IEEE 754 single-precision float"),
        card_int("NAXIS", 3, "number of data axes"),
        card_int("NAXIS1", nchans as i64, "number of frequency channels"),
        card_int("NAXIS2", 1, ""),
        card_int("NAXIS3", 1, ""),
        card_logical("EXTEND", true, "FITS dataset may contain extensions"),
        card_str("ORIGIN", "SALSA", "observatory system"),
        card_str("TELESCOP", meta.telescope_id, "telescope name"),
        card_str("DATE", meta.written, "file written (UTC)"),
        card_str("DATE-OBS", meta.start_time, "date of observation"),
        card_float(
            "OBSTIME",
            meta.integration_time_secs,
            "integration time (s)",
        ),
        // The SDFITS name for the same thing; OBSTIME stays for old scripts.
        card_float(
            "EXPOSURE",
            meta.integration_time_secs,
            "integration time (s)",
        ),
        // Spectral axis
        card_str("CTYPE1", "FREQ", "frequency axis"),
        card_float("CRPIX1", 1.0, "reference pixel (1-based)"),
        card_float("CRVAL1", crval1, "reference frequency (Hz)"),
        card_float("CDELT1", cdelt1, "frequency step (Hz)"),
        card_str("CUNIT1", "Hz", "frequency unit"),
        // Spatial axis 2
        card_str("CTYPE2", ctype2, ""),
        card_float("CRPIX2", 1.0, ""),
        card_float("CRVAL2", meta.target_x, "coordinate (deg)"),
        card_float("CDELT2", 1.0, ""),
        card_str("CUNIT2", "deg", ""),
        // Spatial axis 3
        card_str("CTYPE3", ctype3, ""),
        card_float("CRPIX3", 1.0, ""),
        card_float("CRVAL3", meta.target_y, "coordinate (deg)"),
        card_float("CDELT3", 1.0, ""),
        card_str("CUNIT3", "deg", ""),
        // HI rest frequency
        card_float("RESTFRQ", 1_420_405_751.77, "HI rest frequency (Hz)"),
    ];
    header.extend(meta.keywords.iter().map(Keyword::card));

    // Commanded pointing direction at observation start, offsets included
    if let Some(az) = meta.azimuth_deg {
        header.push(card_float(
            "AZIMUTH",
            az,
            "commanded azimuth at start (deg)",
        ));
    }
    if let Some(el) = meta.elevation_deg {
        header.push(card_float(
            "ELEVATIO",
            el,
            "commanded elevation at start (deg)",
        ));
    }

    // VLSR: modern WCS (VELOSYS + SPECSYS) and legacy (VELO-LSR) for compatibility
    if let Some(vlsr_mps) = meta.vlsr_correction_mps {
        header.push(card_float(
            "VELOSYS",
            vlsr_mps,
            "LSR velocity correction (m/s)",
        ));
        header.push(card_str("SPECSYS", "LSRK", "spectral reference frame"));
        header.push(card_float(
            "VELO-LSR",
            vlsr_mps / 1000.0,
            "LSR velocity (km/s, legacy)",
        ));
    }
    for entry in meta.history {
        header.extend(cards_commentary("HISTORY", entry));
    }
    for entry in meta.comments {
        header.extend(cards_commentary("COMMENT", entry));
    }
    header.push(card_end());

    // Serialize header, padded to block boundary
    let mut bytes: Vec<u8> = header.iter().flat_map(|r| r.iter().copied()).collect();
    pad_to_block(&mut bytes, b' ');

    // Data: amplitudes as big-endian IEEE 754 float32
    for &amp in meta.amplitudes {
        bytes.extend_from_slice(&(amp as f32).to_be_bytes());
    }
    pad_to_block(&mut bytes, 0);

    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header's cards up to and including END.
    fn header_cards(bytes: &[u8]) -> Vec<String> {
        let mut cards = Vec::new();
        for record in bytes.chunks(RECORD_SIZE) {
            let card = String::from_utf8(record.to_vec()).expect("header is ASCII");
            let end = card.starts_with("END ");
            cards.push(card);
            if end {
                break;
            }
        }
        cards
    }

    fn meta<'a>(
        keywords: &'a [Keyword],
        history: &'a [String],
        comments: &'a [String],
    ) -> SpectrumMeta<'a> {
        SpectrumMeta {
            frequencies: &[1.42e9, 1.4201e9, 1.4202e9],
            amplitudes: &[1.0, 2.0, 3.0],
            telescope_id: "torre",
            coordinate_system: "galactic",
            target_x: 140.0,
            target_y: 0.0,
            integration_time_secs: 300.0,
            start_time: "2026-12-22T20:00:00",
            written: "2026-12-23T08:00:00",
            vlsr_correction_mps: Some(-12_000.0),
            azimuth_deg: Some(10.0),
            elevation_deg: Some(40.0),
            keywords,
            history,
            comments,
        }
    }

    #[test]
    fn every_card_is_printable_ascii_and_keys_are_valid() {
        let keywords = [
            Keyword::text("OBSMODE", "FreqSwitched", "observation mode"),
            Keyword::logical("RFIFILT", true, "RFI spike filter applied"),
            Keyword::float("BANDWID", 2.5e6, "bandwidth (Hz)"),
        ];
        let history = ["a ".repeat(100)];
        let comments = ["x".repeat(200)];
        let bytes = write_spectrum_fits(&meta(&keywords, &history, &comments));
        assert_eq!(bytes.len() % BLOCK_SIZE, 0);
        let cards = header_cards(&bytes);
        assert!(cards.last().unwrap().starts_with("END"));
        for card in &cards {
            assert_eq!(card.len(), RECORD_SIZE);
            assert!(
                card.bytes().all(|b| (0x20..=0x7e).contains(&b)),
                "non-printable byte in {card:?}"
            );
            let key = card[..8].trim_end();
            assert!(
                key.bytes().all(|b| b.is_ascii_uppercase()
                    || b.is_ascii_digit()
                    || b == b'-'
                    || b == b'_'),
                "bad key {key:?}"
            );
        }
    }

    #[test]
    fn keywords_are_written_with_their_types() {
        let keywords = [
            Keyword::text("OBSMODE", "FreqSwitched", "observation mode"),
            Keyword::logical("RFIFILT", false, "RFI spike filter applied"),
            Keyword::float("BANDWID", 2.5e6, "bandwidth (Hz)"),
        ];
        let cards = header_cards(&write_spectrum_fits(&meta(&keywords, &[], &[])));
        let find = |key: &str| {
            cards
                .iter()
                .find(|c| c[..8].trim_end() == key)
                .unwrap_or_else(|| panic!("{key} missing"))
                .clone()
        };
        assert!(find("OBSMODE").starts_with("OBSMODE = 'FreqSwitched'"));
        assert!(find("RFIFILT").starts_with(&format!("RFIFILT = {:>20}", "F")));
        assert!(find("BANDWID").contains("2.50000000E+06"));
        assert!(find("EXPOSURE").contains("3.00000000E+02"));
        assert!(find("OBSTIME").contains("3.00000000E+02"));
    }

    #[test]
    fn long_commentary_wraps_at_word_boundaries() {
        let text = "word ".repeat(40);
        let cards = cards_commentary("HISTORY", &text);
        assert!(cards.len() > 1);
        let joined: Vec<String> = cards
            .iter()
            .map(|c| {
                String::from_utf8(c[8..].to_vec())
                    .unwrap()
                    .trim_end()
                    .to_string()
            })
            .collect();
        assert_eq!(joined.join(" "), text.trim_end());
        assert!(cards.iter().all(|c| c.starts_with(b"HISTORY ")));
    }

    #[test]
    fn quotes_in_string_values_are_doubled() {
        let card = card_str("OBJECT", "O'Brien", "");
        assert!(
            String::from_utf8(card.to_vec())
                .unwrap()
                .starts_with("OBJECT  = 'O''Brien'")
        );
    }
}
