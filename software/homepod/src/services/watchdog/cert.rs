//! Reading the expiry date out of a DER certificate (no dependencies, bounds-checked).

/// One DER element: (tag, content, rest).
fn der_next(buf: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *buf.first()?;
    let first = *buf.get(1)?;
    let (len, hdr) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 || buf.len() < 2 + n {
            return None;
        }
        (
            buf[2..2 + n]
                .iter()
                .fold(0usize, |a, b| (a << 8) | *b as usize),
            2 + n,
        )
    };
    let end = hdr.checked_add(len)?;
    Some((tag, buf.get(hdr..end)?, buf.get(end..)?))
}

fn parse_asn1_time(tag: u8, bytes: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(bytes).ok()?;
    let digits = s.strip_suffix('Z')?;
    let (year, rest) = match tag {
        0x17 if digits.len() == 12 => {
            let yy: i32 = digits[..2].parse().ok()?;
            (if yy < 50 { 2000 + yy } else { 1900 + yy }, &digits[2..])
        }
        0x18 if digits.len() == 14 => (digits[..4].parse().ok()?, &digits[4..]),
        _ => return None,
    };
    let part = |i: usize| rest.get(i..i + 2)?.parse::<u32>().ok();
    let date = chrono::NaiveDate::from_ymd_opt(year, part(0)?, part(2)?)?;
    Some(
        date.and_hms_opt(part(4)?, part(6)?, part(8)?)?
            .and_utc()
            .timestamp(),
    )
}

/// The `notAfter` time (unix seconds) of a DER certificate.
pub fn cert_not_after(der: &[u8]) -> Option<i64> {
    let (_, cert, _) = der_next(der)?;
    let (_, tbs, _) = der_next(cert)?;
    // [0] version (optional), serial, signature algorithm, issuer, validity
    let (tag, _, after_version) = der_next(tbs)?;
    let rest = if tag == 0xA0 { after_version } else { tbs };
    let (_, _, rest) = der_next(rest)?; // serial
    let (_, _, rest) = der_next(rest)?; // signature algorithm
    let (_, _, rest) = der_next(rest)?; // issuer
    let (_, validity, _) = der_next(rest)?;
    let (_, _, after_start) = der_next(validity)?; // notBefore
    let (tag, end, _) = der_next(after_start)?; // notAfter
    parse_asn1_time(tag, end)
}
