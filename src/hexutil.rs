/// Parse a user-supplied hex string into bytes.
///
/// Accepts bytes separated by spaces, commas, colons or dashes, with an
/// optional `0x` prefix per token. A single hex digit token is treated as
/// one byte (so `0x1` works), and an even-length run without a prefix is
/// split into byte pairs.
pub fn parse_hex(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for raw in input.split(|c: char| c.is_whitespace() || c == ',' || c == ':' || c == '-') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let digits = token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
            .unwrap_or(token);
        if digits.is_empty() {
            return Err(format!("“{token}” is not a valid hex byte"));
        }
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("“{token}” contains characters that are not hex digits"));
        }
        if digits.len() == 1 {
            let b = u8::from_str_radix(digits, 16).map_err(|e| e.to_string())?;
            out.push(b);
        } else if digits.len() % 2 == 0 {
            for pair in digits.as_bytes().chunks(2) {
                let s = std::str::from_utf8(pair).map_err(|e| e.to_string())?;
                let b = u8::from_str_radix(s, 16).map_err(|e| e.to_string())?;
                out.push(b);
            }
        } else {
            return Err(format!(
                "“{token}” has an odd number of hex digits (use pairs like “0A” or single digits like “0xA”)"
            ));
        }
    }
    Ok(out)
}

/// Format bytes as compact uppercase hex, e.g. `0A1BFF`.
pub fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02X}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_hex_shapes() {
        assert_eq!(parse_hex("01 02 AB").unwrap(), vec![1, 2, 0xab]);
        assert_eq!(parse_hex("0x01, 0x02, 0xab").unwrap(), vec![1, 2, 0xab]);
        assert_eq!(parse_hex("0102AB").unwrap(), vec![1, 2, 0xab]);
        assert_eq!(parse_hex("0x1 0x2").unwrap(), vec![1, 2]);
        assert_eq!(parse_hex("").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn parses_every_separator_and_hex_prefix() {
        assert_eq!(
            parse_hex("01 02\nAB\tCD,EF:12-34").unwrap(),
            vec![1, 2, 0xab, 0xcd, 0xef, 0x12, 0x34]
        );
        assert_eq!(parse_hex("01,02:AB-CD").unwrap(), vec![1, 2, 0xab, 0xcd]);
        assert_eq!(parse_hex("  01  ").unwrap(), vec![1]);
        assert_eq!(parse_hex("0X0a").unwrap(), vec![10]);
        assert_eq!(parse_hex("ff").unwrap(), vec![255]);
        assert_eq!(parse_hex("0xF").unwrap(), vec![15]);
        assert_eq!(parse_hex("0x1234").unwrap(), vec![0x12, 0x34]);
        assert_eq!(parse_hex("0x1 2 0x03").unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn parses_empty_input_and_only_separators_as_no_bytes() {
        assert_eq!(parse_hex("").unwrap(), Vec::<u8>::new());
        assert_eq!(parse_hex("   ").unwrap(), Vec::<u8>::new());
        assert_eq!(parse_hex(" , : - ").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn rejects_bad_hex() {
        assert!(parse_hex("0G").is_err());
        assert!(parse_hex("0x").is_err());
        assert!(parse_hex("ABC").is_err());
        assert!(parse_hex("hello").is_err());
        assert!(parse_hex("123").is_err());
        assert!(parse_hex("0x123").is_err());
        assert!(parse_hex("0x 01").is_err());
        assert!(parse_hex("0x12 0xGG").is_err());
        assert!(parse_hex("01 0x-02").is_err());
    }

    #[test]
    fn error_messages_name_the_offending_token() {
        let err = parse_hex("01 ZZ").unwrap_err();
        assert!(err.contains("ZZ"), "{err}");
        let err = parse_hex("ABC").unwrap_err();
        assert!(err.contains("ABC"), "{err}");
        assert!(err.contains("odd"), "{err}");
    }

    #[test]
    fn formats_hex() {
        assert_eq!(to_hex(&[0, 10, 255]), "000AFF");
        assert_eq!(to_hex(&[]), "");
        assert_eq!(to_hex(&[0xde, 0xad, 0xbe, 0xef]), "DEADBEEF");
    }

    #[test]
    fn every_byte_round_trips_through_to_hex() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(parse_hex(&to_hex(&bytes)).unwrap(), bytes);
    }
}
